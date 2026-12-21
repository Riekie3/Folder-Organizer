//! Layered top-level windows drawn with Direct2D into a DIB section.
//!
//! Each [`LayeredWindow`] owns a 32-bit premultiplied BGRA DIB section, a
//! memory DC and an `ID2D1DCRenderTarget`. Painting is done on demand
//! (`WM_PAINT` or [`LayeredWindow::redraw_now`]) and pushed to the desktop
//! with `UpdateLayeredWindow(ULW_ALPHA)`, so every pixel keeps its own alpha
//! and the window manager passes clicks on fully transparent pixels through
//! to whatever is behind.
//!
//! All methods must be called on the thread that created the window.
//!
//! Re-entrancy: handler callbacks run while the window's state is borrowed.
//! If a callback makes a Win32 call that sends a message back to the same
//! window synchronously (`SetWindowPos`, `ShowWindow`, `DestroyWindow`, a
//! modal menu loop, ...), that nested message cannot reach the handler and
//! gets default handling instead; a paint requested meanwhile is replayed
//! when the callback returns, and a window destroyed from inside its own
//! callback frees its state only after the callback has returned. Window
//! procedure rules that must also apply to such nested messages belong in a
//! [`MessageFilter`], which runs before the state is borrowed.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{
    COLORREF, E_FAIL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BeginPaint,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint,
    HBITMAP, HBRUSH, HDC, HGDIOBJ, InvalidateRect, PAINTSTRUCT, RGBQUAD, ScreenToClient,
    SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
    GetClientRect, GetCursorPos, GetWindowLongPtrW, GetWindowRect, HICON, HTCLIENT, HTTRANSPARENT,
    IDC_ARROW, IDC_HAND, IDC_IBEAM, KillTimer, LoadCursorW, RegisterClassExW, SW_HIDE, SW_SHOW,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, ULW_ALPHA,
    UnregisterClassW, UpdateLayeredWindow, WA_INACTIVE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE,
    WM_CAPTURECHANGED, WM_CHAR, WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_SETCURSOR, WM_SETFOCUS, WM_SETTINGCHANGE, WM_SIZE, WM_TIMER, WM_XBUTTONDOWN,
    WM_XBUTTONUP, WNDCLASSEXW, WS_EX_LAYERED, WS_POPUP, XBUTTON1, XBUTTON2,
};
use windows::core::{Error, PCWSTR, Result};

use crate::graphics::{Canvas, begin_draw, bind_render_target, create_dc_render_target, end_draw};

/// `WM_MOUSELEAVE` (documented as 0x02A3; the `windows` crate metadata does
/// not expose this constant).
const WM_MOUSELEAVE: u32 = 0x02A3;
/// `WM_APP + 1` used by tests to exercise the raw-message hook.
#[cfg(test)]
const WM_APP_PROBE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

/// A mouse button reported by [`WindowHandler`] events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    X1,
    X2,
}

/// Standard system pointer shapes used by controls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorKind {
    #[default]
    Arrow,
    Hand,
    IBeam,
}

/// Keyboard modifier state captured at the time of an input event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Modifiers {
    /// Reads the current Shift / Ctrl / Alt key state on this thread.
    pub fn current() -> Self {
        // SAFETY: GetKeyState reads this thread's input state with no side effects.
        unsafe {
            Self {
                shift: GetKeyState(VK_SHIFT.0 as i32) < 0,
                ctrl: GetKeyState(VK_CONTROL.0 as i32) < 0,
                alt: GetKeyState(VK_MENU.0 as i32) < 0,
            }
        }
    }
}

/// A stateless window-procedure rule that runs before the window's state is
/// borrowed, so it also sees messages sent re-entrantly from inside handler
/// callbacks or from inside the filter itself. `Some(result)` ends the
/// message; `None` continues with the handler hook and default handling (a
/// filter may still edit structures pointed to by `lparam`, like `WINDOWPOS`).
pub type MessageFilter = fn(HWND, u32, WPARAM, LPARAM) -> Option<LRESULT>;

/// Options for creating a layered window. The size is in DIPs; the created
/// window starts hidden and must be shown with [`LayeredWindow::show`] or
/// [`LayeredWindow::show_no_activate`].
#[derive(Clone, Copy, Debug)]
pub struct WindowOptions<'a> {
    pub title: &'a str,
    /// Screen position of the window's top-left corner in physical pixels.
    pub x: i32,
    pub y: i32,
    /// Window width in DIPs (scaled by the window's DPI).
    pub width_dips: f32,
    /// Window height in DIPs (scaled by the window's DPI).
    pub height_dips: f32,
    /// Window style; `WS_POPUP` by default.
    pub style: WINDOW_STYLE,
    /// Extended style; `WS_EX_LAYERED` is always added.
    pub ex_style: WINDOW_EX_STYLE,
    /// Owner window passed to `CreateWindowExW` (also written by
    /// `SetWindowLongPtrW(GWLP_HWNDPARENT)` when changed later).
    pub owner: Option<HWND>,
    /// Optional stateless window-procedure rule (see [`MessageFilter`]).
    pub message_filter: Option<MessageFilter>,
}

impl<'a> WindowOptions<'a> {
    /// Popup options with no extended style and no owner.
    pub fn new(title: &'a str, x: i32, y: i32, width_dips: f32, height_dips: f32) -> Self {
        Self {
            title,
            x,
            y,
            width_dips,
            height_dips,
            style: WS_POPUP,
            ex_style: WINDOW_EX_STYLE::default(),
            owner: None,
            message_filter: None,
        }
    }
}

/// A light-weight handle passed to handler callbacks. It carries the window
/// handle and the DPI of the current event, and offers non-reentrant actions
/// such as [`WindowContext::invalidate`].
#[derive(Clone, Copy, Debug)]
pub struct WindowContext {
    hwnd: HWND,
    dpi: u32,
}

impl WindowContext {
    fn new(hwnd: HWND, dpi: u32) -> Self {
        Self { hwnd, dpi }
    }

    /// The native window handle.
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// The window's current DPI (96 = 100%).
    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    /// The window's client size in DIPs.
    pub fn size_dips(&self) -> (f32, f32) {
        let mut rect = RECT::default();
        // SAFETY: `rect` is a valid out pointer and the window is live while a
        // callback is running on its thread.
        if unsafe { GetClientRect(self.hwnd, &mut rect) }.is_err() {
            return (0.0, 0.0);
        }
        let scale = 96.0 / self.dpi.max(1) as f32;
        (
            (rect.right - rect.left) as f32 * scale,
            (rect.bottom - rect.top) as f32 * scale,
        )
    }

    /// Marks the whole window for repaint at the next `WM_PAINT`.
    pub fn invalidate(&self) {
        // SAFETY: InvalidateRect only marks the update region and never
        // re-enters the window procedure synchronously.
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// Reads the current keyboard modifiers (Shift, Ctrl, Alt).
    pub fn modifiers(&self) -> Modifiers {
        Modifiers::current()
    }

    /// Sets the system pointer cursor immediately.
    pub fn set_cursor(&self, kind: CursorKind) {
        let id = match kind {
            CursorKind::Arrow => IDC_ARROW,
            CursorKind::Hand => IDC_HAND,
            CursorKind::IBeam => IDC_IBEAM,
        };
        // SAFETY: `id` is a predefined Windows cursor integer atom.
        if let Ok(cursor) = unsafe { LoadCursorW(None, id) } {
            // SAFETY: `cursor` is a shared system cursor handle.
            let _ = unsafe { SetCursor(Some(cursor)) };
        }
    }

    /// Captures mouse input to this window (e.g. while dragging a slider or scrollbar).
    pub fn set_capture(&self) {
        // SAFETY: `self.hwnd` is live on this thread.
        let _ = unsafe { SetCapture(self.hwnd) };
    }

    /// Releases mouse capture previously acquired by [`Self::set_capture`].
    pub fn release_capture(&self) {
        // SAFETY: releases mouse capture on this thread if held.
        let _ = unsafe { ReleaseCapture() };
    }

    /// Reads the current cursor position in physical screen pixels (`GetCursorPos`).
    pub fn cursor_pos_screen(&self) -> (i32, i32) {
        let mut pt = POINT::default();
        // SAFETY: `pt` is a valid out pointer.
        let _ = unsafe { GetCursorPos(&mut pt) };
        (pt.x, pt.y)
    }

    /// Reads the window's bounding rectangle in physical screen pixels (`GetWindowRect`).
    pub fn window_rect_screen(&self) -> (i32, i32, i32, i32) {
        let mut rc = RECT::default();
        // SAFETY: `rc` is a valid out pointer for this live window.
        let _ = unsafe { GetWindowRect(self.hwnd, &mut rc) };
        (rc.left, rc.top, rc.right, rc.bottom)
    }

    /// Starts or resets a periodic Win32 timer on this window.
    pub fn set_timer(&self, id: usize, interval_ms: u32) {
        // SAFETY: `self.hwnd` is live; NULL timer proc posts `WM_TIMER`.
        let _ = unsafe { SetTimer(Some(self.hwnd), id, interval_ms.max(1), None) };
    }

    /// Stops a Win32 timer previously started with [`Self::set_timer`].
    pub fn kill_timer(&self, id: usize) {
        // SAFETY: `self.hwnd` is live; safe even if the timer is not active.
        let _ = unsafe { KillTimer(Some(self.hwnd), id) };
    }

    /// Positions the Win32 IME candidate window at `(x_dips, y_dips)` in client DIPs.
    pub fn set_ime_caret_pos(&self, x_dips: f32, y_dips: f32) {
        let scale = self.dpi.max(1) as f32 / 96.0;
        let x_px = (x_dips * scale).round() as i32;
        let y_px = (y_dips * scale).round() as i32;
        gf_win::ime::set_composition_pos(self.hwnd, x_px, y_px);
    }
}

/// Receives painting, DPI and mouse events from a [`LayeredWindow`].
///
/// All positions and sizes are DIPs relative to the window's top-left
/// corner unless stated otherwise.
pub trait WindowHandler: std::any::Any {
    /// Paints the window. The canvas has already been cleared to transparent
    /// black and is drawn in DIP coordinates for the window's DPI.
    fn paint(&mut self, canvas: &mut Canvas<'_>);

    /// Called when the window's DPI changed, after the surface was resized to
    /// the system's suggested rectangle. `ctx.dpi()` already reports `dpi`.
    fn dpi_changed(&mut self, _ctx: &WindowContext, _dpi: u32) {}

    /// Called after the client area changed size (including 0x0 when
    /// minimised).
    fn size_changed(&mut self, _ctx: &WindowContext, _width_dips: f32, _height_dips: f32) {}

    /// Extra hit-test override for pixels that are not fully transparent.
    /// Return `false` to let clicks pass through; fully transparent pixels
    /// (`alpha == 0`) always pass through regardless of this method.
    fn hit_test(&self, _x: f32, _y: f32) -> bool {
        true
    }

    /// The mouse moved inside the window.
    fn mouse_move(&mut self, _ctx: &WindowContext, _x: f32, _y: f32) {}

    /// The mouse left the window (armed by the first `WM_MOUSEMOVE` with
    /// `TrackMouseEvent(TME_LEAVE)`).
    fn mouse_leave(&mut self, _ctx: &WindowContext) {}

    /// Mouse capture was lost (`WM_CAPTURECHANGED`).
    fn capture_changed(&mut self, _ctx: &WindowContext) {}

    /// A mouse button was pressed inside the window.
    fn mouse_down(&mut self, _ctx: &WindowContext, _button: MouseButton, _x: f32, _y: f32) {}

    /// A mouse button was released inside the window.
    fn mouse_up(&mut self, _ctx: &WindowContext, _button: MouseButton, _x: f32, _y: f32) {}

    /// A mouse button was double-clicked inside the window.
    fn mouse_double_click(&mut self, _ctx: &WindowContext, _button: MouseButton, _x: f32, _y: f32) {
    }

    /// Returns the pointer cursor shape for client point `(x, y)` in DIPs.
    fn cursor_at(&self, _x: f32, _y: f32) -> CursorKind {
        CursorKind::Arrow
    }

    /// The vertical wheel was turned; `delta` is the raw wheel delta
    /// (`WHEEL_DELTA` = 120 per notch).
    fn mouse_wheel(&mut self, _ctx: &WindowContext, _delta: i32, _x: f32, _y: f32) {}

    /// The horizontal wheel was turned; `delta` is the raw wheel delta.
    fn mouse_hwheel(&mut self, _ctx: &WindowContext, _delta: i32, _x: f32, _y: f32) {}

    /// A non-system key was pressed while this window has keyboard focus
    /// (`WM_KEYDOWN`; `vk` is the virtual-key code, e.g. `VK_ESCAPE`).
    fn key_down(&mut self, _ctx: &WindowContext, _vk: u32) {}

    /// A non-system key was released (`WM_KEYUP`).
    fn key_up(&mut self, _ctx: &WindowContext, _vk: u32) {}

    /// A translated Unicode character arrived (`WM_CHAR`, with UTF-16 surrogate
    /// pairs already assembled into one `char`).
    fn char_input(&mut self, _ctx: &WindowContext, _ch: char) {}

    /// Keyboard focus entered (`true`) or left (`false`) this window.
    fn focus_changed(&mut self, _ctx: &WindowContext, _focused: bool) {}

    /// A periodic Win32 timer started with [`WindowContext::set_timer`] elapsed.
    fn timer(&mut self, _ctx: &WindowContext, _id: usize) {}

    /// Windows broadcast `WM_SETTINGCHANGE` (e.g. `"ImmersiveColorSet"`).
    fn setting_change(&mut self, _ctx: &WindowContext, _area: Option<&str>) {}

    /// The window lost activation (`WM_ACTIVATE` with `WA_INACTIVE`).
    fn deactivated(&mut self, _ctx: &WindowContext) {}

    /// Raw window-procedure hook, called before this crate's own handling.
    /// Return `Some(result)` to mark the message handled, or `None` to let
    /// the layered-window handling continue (a hook may still modify
    /// structures pointed to by `lparam`, like `WINDOWPOS`).
    fn raw_message(
        &mut self,
        _ctx: &WindowContext,
        _msg: u32,
        _wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Option<LRESULT> {
        None
    }
}

struct LayeredSource {
    memory_dc: HDC,
    width: u32,
    height: u32,
}

impl LayeredSource {
    fn update(self, hwnd: HWND) -> Result<()> {
        let size = SIZE {
            cx: self.width as i32,
            cy: self.height as i32,
        };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: `memory_dc` holds the painted 32-bit premultiplied DIB of
        // `width` x `height` pixels; all pointers live for the call.
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                None,
                Some(&size as *const SIZE),
                Some(self.memory_dc),
                Some(&src as *const POINT),
                COLORREF(0),
                Some(&blend as *const BLENDFUNCTION),
                ULW_ALPHA,
            )
        }
    }
}

/// The DIB section, memory DC and Direct2D render target of one window.
struct Surface {
    width: u32,
    height: u32,
    memory_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u8,
    factory: Option<windows::Win32::Graphics::Direct2D::ID2D1Factory>,
    dwrite: Option<windows::Win32::Graphics::DirectWrite::IDWriteFactory>,
    target: Option<windows::Win32::Graphics::Direct2D::ID2D1DCRenderTarget>,
}

impl Surface {
    fn new(width: u32, height: u32) -> Result<Self> {
        if width == 0 || height == 0 {
            return Err(Error::new(E_FAIL, "surface dimensions must be positive"));
        }
        // SAFETY: NULL requests a memory DC compatible with the screen.
        let memory_dc = unsafe { CreateCompatibleDC(None) };
        if memory_dc.is_invalid() {
            return Err(Error::from_thread());
        }
        let (bitmap, old_bitmap, bits) = match create_dib(memory_dc, width, height) {
            Ok(parts) => parts,
            Err(error) => {
                // SAFETY: `memory_dc` was just created and nothing else uses it.
                let _ = unsafe { DeleteDC(memory_dc) };
                return Err(error);
            }
        };
        let mut surface = Self {
            width,
            height,
            memory_dc,
            bitmap,
            old_bitmap,
            bits,
            factory: None,
            dwrite: None,
            target: None,
        };
        let (factory, dwrite, target) = create_dc_render_target()?;
        bind_render_target(&target, surface.memory_dc, width, height)?;
        surface.factory = Some(factory);
        surface.dwrite = Some(dwrite);
        surface.target = Some(target);
        Ok(surface)
    }

    fn draw(&mut self, dpi: u32, paint: impl FnOnce(&mut Canvas<'_>)) -> Result<()> {
        let (Some(factory), Some(dwrite), Some(target)) = (
            self.factory.as_ref(),
            self.dwrite.as_ref(),
            self.target.as_ref(),
        ) else {
            return Err(Error::new(E_FAIL, "surface has no render target"));
        };
        begin_draw(target, dpi)?;
        let mut canvas = Canvas::new(factory, dwrite, target, self.width, self.height, dpi);
        paint(&mut canvas);
        end_draw(target)
    }

    fn pixel_bgra(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let offset = ((y * self.width + x) * 4) as usize;
        // SAFETY: the DIB section is top-down 32-bit BGRA with
        // `width * height * 4` bytes and `offset` lies inside it.
        Some(unsafe {
            let pixel = self.bits.add(offset);
            [*pixel, *pixel.add(1), *pixel.add(2), *pixel.add(3)]
        })
    }

    fn alpha_at(&self, x: u32, y: u32) -> Option<u8> {
        self.pixel_bgra(x, y).map(|pixel| pixel[3])
    }
}

fn create_dib(memory_dc: HDC, width: u32, height: u32) -> Result<(HBITMAP, HGDIOBJ, *mut u8)> {
    let bitmap_info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // Negative height selects a top-down DIB: row 0 is the top row.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [RGBQUAD::default()],
    };
    let mut bits: *mut c_void = ptr::null_mut();
    // SAFETY: `bitmap_info` is initialized; `bits` is a valid out pointer and
    // a NULL section creates a fresh DIB with DIB_RGB_COLORS.
    let bitmap =
        unsafe { CreateDIBSection(None, &bitmap_info, DIB_RGB_COLORS, &mut bits, None, 0) }?;
    if bits.is_null() {
        // SAFETY: `bitmap` was just created and has not been selected anywhere.
        let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
        return Err(Error::new(
            E_FAIL,
            "CreateDIBSection returned no pixel memory",
        ));
    }
    // SAFETY: `memory_dc` is a live memory DC and `bitmap` is a fresh DIB.
    let old_bitmap = unsafe { SelectObject(memory_dc, HGDIOBJ(bitmap.0)) };
    if old_bitmap.is_invalid() {
        // SAFETY: `bitmap` was not selected into the DC and is not used elsewhere.
        let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
        return Err(Error::from_thread());
    }
    Ok((bitmap, old_bitmap, bits as *mut u8))
}

impl Drop for Surface {
    fn drop(&mut self) {
        // Release the Direct2D target before its bound DC goes away.
        self.target = None;
        self.dwrite = None;
        self.factory = None;
        // SAFETY: `old_bitmap` was the bitmap selected out of `memory_dc`
        // when this surface was created; restoring it deselects our DIB.
        let _ = unsafe { SelectObject(self.memory_dc, self.old_bitmap) };
        // SAFETY: `bitmap` is our created DIB and is no longer selected.
        let _ = unsafe { DeleteObject(HGDIOBJ(self.bitmap.0)) };
        // SAFETY: `memory_dc` was created by CreateCompatibleDC and is unused.
        let _ = unsafe { DeleteDC(self.memory_dc) };
    }
}

/// What `GWLP_USERDATA` points to. Only shared references to it are ever
/// created; the mutable part sits behind a `RefCell` so a re-entrant message
/// cannot alias it.
struct WindowCell {
    filter: Option<MessageFilter>,
    state: RefCell<WindowState>,
    /// Set by `WM_NCDESTROY` while the state was borrowed: the borrower frees
    /// the cell once its callback returns.
    destroyed: Cell<bool>,
    /// A `WM_PAINT` arrived while the state was borrowed.
    repaint_pending: Cell<bool>,
}

struct WindowState {
    handler: Box<dyn WindowHandler>,
    surface: Option<Surface>,
    dpi: u32,
    tracking_mouse_leave: bool,
    pending_high_surrogate: Option<u16>,
    ready: bool,
}

impl WindowState {
    fn paint(&mut self) -> Result<Option<LayeredSource>> {
        let Self {
            handler,
            surface,
            dpi,
            ..
        } = self;
        let Some(surface) = surface.as_mut() else {
            return Ok(None);
        };
        let dpi = *dpi;
        surface.draw(dpi, |canvas| handler.paint(canvas))?;
        Ok(Some(LayeredSource {
            memory_dc: surface.memory_dc,
            width: surface.width,
            height: surface.height,
        }))
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        if let Some(surface) = &self.surface
            && surface.width == width
            && surface.height == height
        {
            return Ok(());
        }
        self.surface = Some(Surface::new(width, height)?);
        Ok(())
    }
}

/// A top-level layered popup window with a per-pixel-alpha Direct2D surface.
pub struct LayeredWindow {
    hwnd: HWND,
    class_name: Vec<u16>,
    instance: HINSTANCE,
}

static NEXT_WINDOW_CLASS: AtomicU32 = AtomicU32::new(0);

fn next_class_name() -> Vec<u16> {
    let id = NEXT_WINDOW_CLASS.fetch_add(1, Ordering::Relaxed);
    format!("GlassFolders.LayeredWindow.{id}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Reads a signed 16-bit low word (`GET_X_LPARAM`).
fn signed_loword(value: isize) -> i32 {
    (value & 0xFFFF) as u16 as i16 as i32
}

/// Reads a signed 16-bit high word (`GET_Y_LPARAM`).
fn signed_hiword(value: isize) -> i32 {
    ((value >> 16) & 0xFFFF) as u16 as i16 as i32
}

fn dips_to_pixels(dips: f32, dpi: u32) -> u32 {
    let pixels = (dips.max(0.0) * dpi.max(1) as f32 / 96.0).round();
    if pixels.is_finite() && pixels >= 1.0 {
        pixels.min(i32::MAX as f32) as u32
    } else {
        1
    }
}

fn client_dips(lparam: LPARAM, dpi: u32) -> (f32, f32) {
    let scale = 96.0 / dpi.max(1) as f32;
    (
        signed_loword(lparam.0) as f32 * scale,
        signed_hiword(lparam.0) as f32 * scale,
    )
}

fn window_cell(hwnd: HWND) -> *const WindowCell {
    // SAFETY: GWLP_USERDATA is set from WM_NCCREATE until WM_NCDESTROY on
    // this window's own thread; reading it has no other effect.
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowCell }
}

/// Runs `f` with the window's state. Returns `None` when the window has no
/// state (not created yet or destroyed) or when the state is already
/// borrowed by an outer call on the stack (a re-entrant message).
fn with_state<R>(hwnd: HWND, f: impl FnOnce(&mut WindowState) -> R) -> Option<R> {
    let pointer = window_cell(hwnd);
    if pointer.is_null() {
        return None;
    }
    // SAFETY: the pointer is the live Box<WindowCell> owned by the window;
    // only shared references are created and all mutation goes through
    // RefCell/Cell, so nested calls cannot alias a `&mut`.
    let cell = unsafe { &*pointer };
    let result = {
        let mut state = cell.state.try_borrow_mut().ok()?;
        f(&mut state)
    };
    if cell.destroyed.get() {
        // SAFETY: WM_NCDESTROY ran inside `f`, cleared GWLP_USERDATA and
        // left the free to this borrower; `cell` is not used afterwards.
        drop(unsafe { Box::from_raw(pointer as *mut WindowCell) });
        return Some(result);
    }
    if cell.repaint_pending.take() {
        // SAFETY: replays a WM_PAINT that arrived while the state was
        // borrowed; InvalidateRect only marks the update region.
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    }
    Some(result)
}

fn filter_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    let pointer = window_cell(hwnd);
    if pointer.is_null() {
        return None;
    }
    // SAFETY: shared read of the live cell's immutable filter field.
    let filter = unsafe { (*pointer).filter }?;
    filter(hwnd, msg, wparam, lparam)
}

fn mark_repaint_pending(hwnd: HWND) {
    let pointer = window_cell(hwnd);
    if !pointer.is_null() {
        // SAFETY: shared access to the live cell; the flag is a Cell.
        unsafe { (*pointer).repaint_pending.set(true) };
    }
}

/// Keeps the DIB the size of the client area even when a resize happened
/// in a nested message that could not reach the state.
fn sync_surface_to_client(hwnd: HWND, state: &mut WindowState) -> Result<()> {
    let mut rect = RECT::default();
    // SAFETY: `rect` is a valid out pointer; GetClientRect sends no messages.
    unsafe { GetClientRect(hwnd, &mut rect) }?;
    let width = (rect.right - rect.left).max(0) as u32;
    let height = (rect.bottom - rect.top).max(0) as u32;
    state.resize(width, height)
}

fn render_and_update(hwnd: HWND) -> Result<()> {
    let source = with_state(hwnd, |state| {
        if state.ready {
            sync_surface_to_client(hwnd, state)?;
        }
        state.paint()
    })
    .ok_or_else(|| Error::new(E_FAIL, "window state is not available"))??;
    match source {
        Some(source) => source.update(hwnd),
        None => Ok(()),
    }
}

fn dispatch_mouse_button(hwnd: HWND, button: MouseButton, down: bool, lparam: LPARAM) {
    with_state(hwnd, |state| {
        if !state.ready {
            return;
        }
        let (x, y) = client_dips(lparam, state.dpi);
        let ctx = WindowContext::new(hwnd, state.dpi);
        if down {
            state.handler.mouse_down(&ctx, button, x, y);
        } else {
            state.handler.mouse_up(&ctx, button, x, y);
        }
    });
}

impl LayeredWindow {
    /// Registers a private window class, creates the hidden popup and paints
    /// it once. Nothing is shown until `show` or `show_no_activate` is called.
    pub fn new<H>(options: WindowOptions<'_>, handler: H) -> Result<Self>
    where
        H: WindowHandler + 'static,
    {
        Self::new_boxed(options, Box::new(handler))
    }

    /// [`LayeredWindow::new`] for a handler that is already boxed.
    pub fn new_boxed(options: WindowOptions<'_>, handler: Box<dyn WindowHandler>) -> Result<Self> {
        // SAFETY: asking for this executable's module needs no pointers.
        let module = unsafe { GetModuleHandleW(None) }?;
        let instance = HINSTANCE(module.0);
        let class_name = next_class_name();
        // SAFETY: the cursor resource name is the predefined IDC_ARROW integer atom.
        let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: HICON::default(),
            hCursor: cursor,
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hIconSm: HICON::default(),
        };
        // SAFETY: `class` is fully initialized and its strings outlive the call.
        let atom = unsafe { RegisterClassExW(&class) };
        if atom == 0 {
            return Err(Error::from_thread());
        }

        let cell = Box::new(WindowCell {
            filter: options.message_filter,
            state: RefCell::new(WindowState {
                handler,
                surface: None,
                dpi: 96,
                tracking_mouse_leave: false,
                pending_high_surrogate: None,
                ready: false,
            }),
            destroyed: Cell::new(false),
            repaint_pending: Cell::new(false),
        });
        let state_ptr = Box::into_raw(cell);
        let title = wide_null(options.title);
        // SAFETY: the class is registered for `instance`; `title` is
        // null-terminated for the call; `state_ptr` is handed to WM_NCCREATE
        // and freed either there (via WM_NCDESTROY) or in the error branch.
        let created = unsafe {
            CreateWindowExW(
                options.ex_style | WS_EX_LAYERED,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                options.style,
                options.x,
                options.y,
                0,
                0,
                options.owner,
                None,
                Some(instance),
                Some(state_ptr as *const c_void),
            )
        };
        let hwnd = match created {
            Ok(hwnd) => hwnd,
            Err(error) => {
                // SAFETY: window creation failed, so no window owns the box yet.
                drop(unsafe { Box::from_raw(state_ptr) });
                // SAFETY: the class was registered above and no window uses it.
                let _ = unsafe { UnregisterClassW(PCWSTR(class_name.as_ptr()), Some(instance)) };
                return Err(error);
            }
        };

        let initialized = initialize_window(
            hwnd,
            options.x,
            options.y,
            options.width_dips,
            options.height_dips,
        );
        if let Err(error) = initialized {
            // SAFETY: `hwnd` was created above and is owned by this function;
            // DestroyWindow sends WM_NCDESTROY, which frees the state box.
            let _ = unsafe { DestroyWindow(hwnd) };
            // SAFETY: no window uses the class after the window was destroyed.
            let _ = unsafe { UnregisterClassW(PCWSTR(class_name.as_ptr()), Some(instance)) };
            return Err(error);
        }
        Ok(Self {
            hwnd,
            class_name,
            instance,
        })
    }

    /// The native window handle.
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// The current DPI (96 = 100%).
    pub fn dpi(&self) -> u32 {
        with_state(self.hwnd, |state| state.dpi).unwrap_or(0)
    }

    /// The current backing surface size in physical pixels.
    pub fn size_pixels(&self) -> (u32, u32) {
        with_state(self.hwnd, |state| {
            state
                .surface
                .as_ref()
                .map_or((0, 0), |surface| (surface.width, surface.height))
        })
        .unwrap_or((0, 0))
    }

    /// The current backing surface size in DIPs.
    pub fn size_dips(&self) -> (f32, f32) {
        with_state(self.hwnd, |state| {
            let (width, height) = state
                .surface
                .as_ref()
                .map_or((0, 0), |surface| (surface.width, surface.height));
            let scale = 96.0 / state.dpi.max(1) as f32;
            (width as f32 * scale, height as f32 * scale)
        })
        .unwrap_or((0.0, 0.0))
    }

    /// The alpha byte of one backing-surface pixel, or `None` outside it.
    pub fn alpha_at(&self, x: u32, y: u32) -> Option<u8> {
        with_state(self.hwnd, |state| {
            state
                .surface
                .as_ref()
                .and_then(|surface| surface.alpha_at(x, y))
        })
        .flatten()
    }

    /// The premultiplied BGRA bytes of one backing-surface pixel (memory
    /// order: blue, green, red, alpha), or `None` outside it.
    pub fn pixel_bgra(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        with_state(self.hwnd, |state| {
            state
                .surface
                .as_ref()
                .and_then(|surface| surface.pixel_bgra(x, y))
        })
        .flatten()
    }

    /// Marks the whole window for repaint; the paint runs on the next
    /// `WM_PAINT` in the message loop.
    pub fn invalidate(&self) {
        // SAFETY: InvalidateRect only marks the update region.
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// Paints and calls `UpdateLayeredWindow` immediately.
    pub fn redraw_now(&self) -> Result<()> {
        render_and_update(self.hwnd)
    }

    /// Shows the window without activating it (`SW_SHOWNOACTIVATE`).
    pub fn show_no_activate(&self) {
        // SAFETY: `hwnd` is a live top-level window owned by this value.
        let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
        // SAFETY: marks the window so a resize made while hidden is painted
        // on the next WM_PAINT; InvalidateRect never re-enters the window.
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// Shows and activates the window (`SW_SHOW` + `SetForegroundWindow`).
    pub fn show(&self) {
        // SAFETY: `hwnd` is a live top-level window owned by this value.
        let _ = unsafe { ShowWindow(self.hwnd, SW_SHOW) };
        // SAFETY: brings the popup to foreground so it receives Escape and deactivation.
        let _ = unsafe { SetForegroundWindow(self.hwnd) };
        // SAFETY: marks the window so a resize made while hidden is painted
        // on the next WM_PAINT; InvalidateRect never re-enters the window.
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// Runs `f` with mutable access to the concrete handler type `H`, if it
    /// matches and is not currently borrowed.
    pub fn with_handler<H: WindowHandler + 'static, R>(
        &self,
        f: impl FnOnce(&mut H) -> R,
    ) -> Option<R> {
        with_state(self.hwnd, |state| {
            let any: &mut dyn std::any::Any = state.handler.as_mut();
            any.downcast_mut::<H>().map(f)
        })
        .flatten()
    }

    /// Runs `f` with mutable access to the concrete handler type `H` plus a
    /// [`WindowContext`] for timers, invalidation, or geometry queries.
    pub fn with_handler_ctx<H: WindowHandler + 'static, R>(
        &self,
        f: impl FnOnce(&mut H, &WindowContext) -> R,
    ) -> Option<R> {
        let hwnd = self.hwnd;
        with_state(hwnd, |state| {
            let ctx = WindowContext::new(hwnd, state.dpi);
            let any: &mut dyn std::any::Any = state.handler.as_mut();
            any.downcast_mut::<H>().map(|h| f(h, &ctx))
        })
        .flatten()
    }

    /// Hides the window.
    pub fn hide(&self) {
        // SAFETY: `hwnd` is a live top-level window owned by this value.
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
    }

    /// Moves the window to a screen position in physical pixels without
    /// activating or resizing it.
    pub fn set_position(&self, x: i32, y: i32) -> Result<()> {
        // SAFETY: `hwnd` is live and the flags keep z-order and size.
        unsafe {
            SetWindowPos(
                self.hwnd,
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
    }

    /// Resizes the window (keeping its position and z-order) so its surface
    /// covers `width_dips` x `height_dips` at the current DPI.
    pub fn set_size_dips(&self, width_dips: f32, height_dips: f32) -> Result<()> {
        let dpi = with_state(self.hwnd, |state| state.dpi)
            .ok_or_else(|| Error::new(E_FAIL, "window state is not available"))?;
        let width = dips_to_pixels(width_dips, dpi);
        let height = dips_to_pixels(height_dips, dpi);
        // SAFETY: `hwnd` is live; the flags keep position and z-order.
        unsafe {
            SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                width as i32,
                height as i32,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
    }

    /// Whether `TrackMouseEvent(TME_LEAVE)` was armed for the next leave.
    #[cfg(test)]
    fn tracks_mouse_leave(&self) -> bool {
        with_state(self.hwnd, |state| state.tracking_mouse_leave).unwrap_or(false)
    }
}

impl Drop for LayeredWindow {
    fn drop(&mut self) {
        // SAFETY: `hwnd` belongs to this value; DestroyWindow sends
        // WM_NCDESTROY which frees the window state.
        let _ = unsafe { DestroyWindow(self.hwnd) };
        // SAFETY: the class was registered for `instance` and no window uses it now.
        let _ = unsafe { UnregisterClassW(PCWSTR(self.class_name.as_ptr()), Some(self.instance)) };
    }
}

fn initialize_window(hwnd: HWND, x: i32, y: i32, width_dips: f32, height_dips: f32) -> Result<()> {
    // SAFETY: `hwnd` is a live window created by `LayeredWindow::new`.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let dpi = if dpi == 0 { 96 } else { dpi };
    let width = dips_to_pixels(width_dips, dpi);
    let height = dips_to_pixels(height_dips, dpi);
    let surface = Surface::new(width, height)?;
    with_state(hwnd, |state| {
        state.dpi = dpi;
        state.surface = Some(surface);
    })
    .ok_or_else(|| Error::new(E_FAIL, "window state is not available"))?;
    // SAFETY: `hwnd` is live; the window is still hidden so nothing flashes.
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            width as i32,
            height as i32,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )?;
    }
    with_state(hwnd, |state| state.ready = true)
        .ok_or_else(|| Error::new(E_FAIL, "window state is not available"))?;
    render_and_update(hwnd)
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: for WM_NCCREATE, lParam points to the CREATESTRUCTW of this
        // CreateWindowExW call, whose lpCreateParams is our state box.
        let create = unsafe { &*(lparam.0 as usize as *const CREATESTRUCTW) };
        // SAFETY: default non-client creation processing.
        let result = unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        if result.0 != 0 {
            // Adopt the cell only when creation continues: if WM_NCCREATE
            // fails, `LayeredWindow::new` still owns it and frees it.
            // SAFETY: store the cell pointer for the lifetime of the window.
            let _ =
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
        }
        return result;
    }
    if msg == WM_NCDESTROY {
        let pointer = window_cell(hwnd) as *mut WindowCell;
        if !pointer.is_null() {
            // SAFETY: clear before freeing so no later proc touches it.
            let _ = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            // SAFETY: shared access to the live cell to see whether a handler
            // callback further up the stack still borrows the state.
            let busy = unsafe { (*pointer).state.try_borrow_mut().is_err() };
            if busy {
                // SAFETY: as above; the borrower frees the cell when its
                // callback returns (see `with_state`).
                unsafe { (*pointer).destroyed.set(true) };
            } else {
                // SAFETY: the pointer came from Box::into_raw in
                // LayeredWindow::new and nothing borrows it.
                drop(unsafe { Box::from_raw(pointer) });
            }
        }
        // SAFETY: default non-client destroy processing after state cleanup.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // The stateless filter sees every message, including re-entrant ones.
    if let Some(result) = filter_message(hwnd, msg, wparam, lparam) {
        return result;
    }

    // The handler's raw hook runs before this module's own message handling.
    let hooked = with_state(hwnd, |state| {
        if !state.ready {
            return None;
        }
        let ctx = WindowContext::new(hwnd, state.dpi);
        state.handler.raw_message(&ctx, msg, wparam, lparam)
    });
    if let Some(Some(result)) = hooked {
        return result;
    }

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            // SAFETY: `paint` is a valid PAINTSTRUCT for this window; the
            // layered surface is updated separately in render_and_update.
            unsafe {
                let _ = BeginPaint(hwnd, &mut paint);
                let _ = EndPaint(hwnd, &paint);
            }
            match with_state(hwnd, |state| state.ready) {
                Some(true) => {
                    let _ = render_and_update(hwnd);
                }
                Some(false) => {}
                // A handler callback is running: paint once it returns.
                None => mark_repaint_pending(hwnd),
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let mut rect = RECT::default();
            // SAFETY: `rect` is a valid out pointer for the live window.
            if unsafe { GetClientRect(hwnd, &mut rect) }.is_ok() {
                let width = (rect.right - rect.left).max(0) as u32;
                let height = (rect.bottom - rect.top).max(0) as u32;
                let active = with_state(hwnd, |state| {
                    if !state.ready {
                        return false;
                    }
                    let _ = state.resize(width, height);
                    let scale = 96.0 / state.dpi.max(1) as f32;
                    let ctx = WindowContext::new(hwnd, state.dpi);
                    state
                        .handler
                        .size_changed(&ctx, width as f32 * scale, height as f32 * scale);
                    true
                });
                if active == Some(true) {
                    // SAFETY: marks the window for repaint at the new size.
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            if lparam.0 != 0 && new_dpi > 0 {
                // SAFETY: for WM_DPICHANGED, lParam points to the suggested RECT.
                let suggested = unsafe { *(lparam.0 as usize as *const RECT) };
                let updated = with_state(hwnd, |state| {
                    if !state.ready {
                        return false;
                    }
                    state.dpi = new_dpi;
                    true
                });
                if updated == Some(true) {
                    // Resize to the system's suggested rectangle first; this
                    // sends WM_SIZE synchronously, so no state borrow is held.
                    // SAFETY: `hwnd` is live and the rectangle is in physical pixels.
                    let _ = unsafe {
                        SetWindowPos(
                            hwnd,
                            None,
                            suggested.left,
                            suggested.top,
                            (suggested.right - suggested.left).max(1),
                            (suggested.bottom - suggested.top).max(1),
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        )
                    };
                    let _ = with_state(hwnd, |state| {
                        if !state.ready {
                            return;
                        }
                        let mut rect = RECT::default();
                        // SAFETY: ensures the surface matches the final client
                        // size even if SetWindowPos sent no WM_SIZE.
                        if unsafe { GetClientRect(hwnd, &mut rect) }.is_ok() {
                            let width = (rect.right - rect.left).max(0) as u32;
                            let height = (rect.bottom - rect.top).max(0) as u32;
                            let _ = state.resize(width, height);
                        }
                        let ctx = WindowContext::new(hwnd, state.dpi);
                        state.handler.dpi_changed(&ctx, new_dpi);
                    });
                    // SAFETY: marks the window for repaint at the new DPI.
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let mut point = POINT {
                x: signed_loword(lparam.0),
                y: signed_hiword(lparam.0),
            };
            // SAFETY: converts the screen point carried in lParam to client pixels.
            let converted = unsafe { ScreenToClient(hwnd, &mut point) }.as_bool();
            let hit = converted
                && with_state(hwnd, |state| {
                    if !state.ready || point.x < 0 || point.y < 0 {
                        return false;
                    }
                    let alpha = state
                        .surface
                        .as_ref()
                        .and_then(|surface| surface.alpha_at(point.x as u32, point.y as u32));
                    match alpha {
                        Some(alpha) if alpha > 0 => {
                            let scale = 96.0 / state.dpi.max(1) as f32;
                            state
                                .handler
                                .hit_test(point.x as f32 * scale, point.y as f32 * scale)
                        }
                        _ => false,
                    }
                })
                .unwrap_or(false);
            LRESULT(if hit {
                HTCLIENT as isize
            } else {
                HTTRANSPARENT as isize
            })
        }
        WM_MOUSEMOVE => {
            with_state(hwnd, |state| {
                if !state.ready {
                    return;
                }
                if !state.tracking_mouse_leave {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: `track` is initialized for this live window;
                    // TME_LEAVE asks for one WM_MOUSELEAVE when the cursor leaves.
                    if unsafe { TrackMouseEvent(&mut track) }.is_ok() {
                        state.tracking_mouse_leave = true;
                    }
                }
                let (x, y) = client_dips(lparam, state.dpi);
                let ctx = WindowContext::new(hwnd, state.dpi);
                state.handler.mouse_move(&ctx, x, y);
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_state(hwnd, |state| {
                if !state.ready {
                    return;
                }
                state.tracking_mouse_leave = false;
                let ctx = WindowContext::new(hwnd, state.dpi);
                state.handler.mouse_leave(&ctx);
            });
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with_state(hwnd, |state| {
                if !state.ready {
                    return;
                }
                let ctx = WindowContext::new(hwnd, state.dpi);
                state.handler.capture_changed(&ctx);
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            dispatch_mouse_button(hwnd, MouseButton::Left, true, lparam);
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            with_state(hwnd, |state| {
                if !state.ready {
                    return;
                }
                let (x, y) = client_dips(lparam, state.dpi);
                let ctx = WindowContext::new(hwnd, state.dpi);
                state
                    .handler
                    .mouse_double_click(&ctx, MouseButton::Left, x, y);
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            dispatch_mouse_button(hwnd, MouseButton::Left, false, lparam);
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            dispatch_mouse_button(hwnd, MouseButton::Right, true, lparam);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            dispatch_mouse_button(hwnd, MouseButton::Right, false, lparam);
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            dispatch_mouse_button(hwnd, MouseButton::Middle, true, lparam);
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            dispatch_mouse_button(hwnd, MouseButton::Middle, false, lparam);
            LRESULT(0)
        }
        WM_XBUTTONDOWN | WM_XBUTTONUP => {
            let button = match ((wparam.0 >> 16) & 0xFFFF) as u16 {
                XBUTTON2 => MouseButton::X2,
                XBUTTON1 => MouseButton::X1,
                _ => MouseButton::X1,
            };
            dispatch_mouse_button(hwnd, button, msg == WM_XBUTTONDOWN, lparam);
            LRESULT(0)
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            with_state(hwnd, |state| {
                if !state.ready {
                    return;
                }
                let mut point = POINT {
                    x: signed_loword(lparam.0),
                    y: signed_hiword(lparam.0),
                };
                // SAFETY: wheel messages carry screen coordinates in lParam.
                let _ = unsafe { ScreenToClient(hwnd, &mut point) };
                let scale = 96.0 / state.dpi.max(1) as f32;
                let (x, y) = (point.x as f32 * scale, point.y as f32 * scale);
                let ctx = WindowContext::new(hwnd, state.dpi);
                if msg == WM_MOUSEWHEEL {
                    state.handler.mouse_wheel(&ctx, delta, x, y);
                } else {
                    state.handler.mouse_hwheel(&ctx, delta, x, y);
                }
            });
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let kind = with_state(hwnd, |state| {
                    if !state.ready {
                        return CursorKind::Arrow;
                    }
                    let mut pt = POINT::default();
                    // SAFETY: `pt` is a valid stack out buffer.
                    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                        // SAFETY: converts screen point to client pixels.
                        let _ = unsafe { ScreenToClient(hwnd, &mut pt) };
                        let scale = 96.0 / state.dpi.max(1) as f32;
                        state
                            .handler
                            .cursor_at(pt.x as f32 * scale, pt.y as f32 * scale)
                    } else {
                        CursorKind::Arrow
                    }
                })
                .unwrap_or(CursorKind::Arrow);
                let id = match kind {
                    CursorKind::Arrow => IDC_ARROW,
                    CursorKind::Hand => IDC_HAND,
                    CursorKind::IBeam => IDC_IBEAM,
                };
                // SAFETY: `id` is a predefined cursor integer atom.
                if let Ok(cursor) = unsafe { LoadCursorW(None, id) } {
                    // SAFETY: sets the cursor for the current mouse position.
                    let _ = unsafe { SetCursor(Some(cursor)) };
                }
                return LRESULT(1);
            }
            // SAFETY: non-client cursor areas fall back to Windows default.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            with_state(hwnd, |state| {
                if !state.ready {
                    return;
                }
                let ctx = WindowContext::new(hwnd, state.dpi);
                state.handler.key_down(&ctx, vk);
            });
            LRESULT(0)
        }
        WM_KEYUP => {
            let vk = wparam.0 as u32;
            with_state(hwnd, |state| {
                if !state.ready {
                    return;
                }
                let ctx = WindowContext::new(hwnd, state.dpi);
                state.handler.key_up(&ctx, vk);
            });
            LRESULT(0)
        }
        WM_CHAR => {
            let unit = (wparam.0 & 0xFFFF) as u16;
            with_state(hwnd, |state| {
                if !state.ready {
                    return;
                }
                let ch = if (0xD800..=0xDBFF).contains(&unit) {
                    state.pending_high_surrogate = Some(unit);
                    None
                } else if (0xDC00..=0xDFFF).contains(&unit) {
                    state.pending_high_surrogate.take().and_then(|high| {
                        let code =
                            0x10000 + (((high as u32 - 0xD800) << 10) | (unit as u32 - 0xDC00));
                        char::from_u32(code)
                    })
                } else {
                    state.pending_high_surrogate = None;
                    char::from_u32(unit as u32)
                };
                if let Some(ch) = ch {
                    let ctx = WindowContext::new(hwnd, state.dpi);
                    state.handler.char_input(&ctx, ch);
                }
            });
            LRESULT(0)
        }
        WM_SETFOCUS => {
            with_state(hwnd, |state| {
                if !state.ready {
                    return;
                }
                let ctx = WindowContext::new(hwnd, state.dpi);
                state.handler.focus_changed(&ctx, true);
            });
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            with_state(hwnd, |state| {
                if !state.ready {
                    return;
                }
                state.pending_high_surrogate = None;
                let ctx = WindowContext::new(hwnd, state.dpi);
                state.handler.focus_changed(&ctx, false);
            });
            LRESULT(0)
        }
        WM_TIMER => {
            let id = wparam.0;
            with_state(hwnd, |state| {
                if !state.ready {
                    return;
                }
                let ctx = WindowContext::new(hwnd, state.dpi);
                state.handler.timer(&ctx, id);
            });
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            // SAFETY: called synchronously during WM_SETTINGCHANGE with Windows' lParam.
            let area = unsafe { gf_win::capture::setting_change_name(lparam) };
            with_state(hwnd, |state| {
                if !state.ready {
                    return;
                }
                let ctx = WindowContext::new(hwnd, state.dpi);
                state.handler.setting_change(&ctx, area.as_deref());
            });
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let active_state = (wparam.0 & 0xFFFF) as u32;
            if active_state == WA_INACTIVE {
                with_state(hwnd, |state| {
                    if !state.ready {
                        return;
                    }
                    let ctx = WindowContext::new(hwnd, state.dpi);
                    state.handler.deactivated(&ctx);
                });
            }
            LRESULT(0)
        }
        _ => {
            // SAFETY: unhandled messages are forwarded unchanged.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

#[cfg(test)]
mod tests;
