//! Base window for frosted-glass chrome windows (Settings, Folder Editor,
//! About, Message Boxes, and the dev Control Gallery).
//!
//! Ports `src/GlassFolders.App/UI/GlassWindow.cs`:
//! - Centres itself on the owner's monitor (or the monitor holding the pointer).
//! - Captures that whole monitor once before showing (`allow_reblur = true`) so
//!   the card can be dragged anywhere on the monitor while the frosted glass
//!   stays anchored to the real screen behind it.
//! - Follows live theme / transparency / blur changes via [`GlassWindow::apply_appearance`]
//!   and `WM_SETTINGCHANGE`.

use std::cell::Cell;

use gf_core::layout::RectInt;
use gf_core::model::GlassAppearance;
use gf_win::desktop;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, IsWindowEnabled, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetCursorPos, GetMessageW, IsWindow, IsWindowVisible, MSG, PostQuitMessage,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos, TranslateMessage,
    WM_CLOSE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::Result;

use crate::appearance::AppearanceService;
use crate::glass::card::{GlassCard, SHADOW_MARGIN};
use crate::glass::snapshot::BackdropSnapshot;
use crate::graphics::{Canvas, OffscreenSurface, Rect, Transform2D};
use crate::theme::ThemeColors;
use crate::widget::{Widget, WidgetHost, WidgetId};
use crate::window::{
    CursorKind, LayeredWindow, MouseButton, WindowContext, WindowHandler, WindowOptions,
};

/// Configuration for creating a [`GlassWindow`].
pub struct GlassWindowOptions<'a> {
    pub title: &'a str,
    /// Card width in DIPs (the window adds `2 * SHADOW_MARGIN` for the soft shadow).
    pub card_width_dips: f32,
    /// Card height in DIPs (the window adds `2 * SHADOW_MARGIN` for the soft shadow).
    pub card_height_dips: f32,
    /// Optional owner window whose monitor is used for initial placement.
    pub owner: Option<HWND>,
    /// Uses `GlassAppearance::chrome_corner_radius()` when `true` (default), or
    /// `corner_radius` when `false`.
    pub chrome_radius: bool,
    /// Top region (in card DIPs) where dragging empty space moves the window.
    pub drag_bar_height: f32,
    /// When `true`, skips live screen capture (used in headless tests).
    pub skip_capture: bool,
    /// Optional pre-built backdrop snapshot (overrides live screen capture).
    pub custom_backdrop: Option<BackdropSnapshot>,
    /// When `true`, hides the window from the taskbar via `WS_EX_TOOLWINDOW`
    /// (matches C# `GlassWindow` `ShowInTaskbar = false`).
    pub tool_window: bool,
    /// Optional callback invoked when Escape is pressed or close is requested.
    pub on_close: Option<Box<dyn FnMut()>>,
    /// Optional callback invoked when Enter is pressed and the focused widget
    /// did not consume it (e.g. default dialog button).
    pub on_enter: Option<Box<dyn FnMut()>>,
}

impl<'a> GlassWindowOptions<'a> {
    pub fn new(title: &'a str, card_width_dips: f32, card_height_dips: f32) -> Self {
        Self {
            title,
            card_width_dips,
            card_height_dips,
            owner: None,
            chrome_radius: true,
            drag_bar_height: 52.0,
            skip_capture: false,
            custom_backdrop: None,
            tool_window: true,
            on_close: None,
            on_enter: None,
        }
    }
}

/// Computes the centred physical top-left window coordinate on `work_area`
/// matching `GlassWindow.PrepareGlass`.
pub fn centered_position(
    work_area: RectInt,
    window_width_dips: f32,
    window_height_dips: f32,
    scale: f64,
) -> (i32, i32) {
    let x = work_area.left
        + ((work_area.width as f64 - window_width_dips as f64 * scale) / 2.0).round() as i32;
    let y = work_area.top
        + ((work_area.height as f64 - window_height_dips as f64 * scale) / 2.0).round() as i32;
    (x.max(work_area.left), y.max(work_area.top))
}

type SettingChangeCallback = Box<dyn FnMut(Option<&str>)>;
type TimerCallback = Box<dyn FnMut(usize)>;

struct GlassWindowHandler {
    card: GlassCard,
    host: WidgetHost,
    glass: GlassAppearance,
    is_light: bool,
    chrome_radius: bool,
    card_width_dips: f32,
    card_height_dips: f32,
    /// Current window top-left in physical screen pixels (updated while dragging).
    window_x: i32,
    window_y: i32,
    drag_bar_height: f32,
    dragging_window: bool,
    drag_start_cursor: (i32, i32),
    drag_start_window: (i32, i32),
    on_close: Option<Box<dyn FnMut()>>,
    on_enter: Option<Box<dyn FnMut()>>,
    on_setting_change: Option<SettingChangeCallback>,
    on_timer: Option<TimerCallback>,
}

impl GlassWindowHandler {
    fn theme(&self) -> &'static ThemeColors {
        ThemeColors::for_light(self.is_light)
    }

    fn card_rect(&self) -> Rect {
        Rect::from_xywh(
            SHADOW_MARGIN,
            SHADOW_MARGIN,
            self.card_width_dips,
            self.card_height_dips,
        )
    }

    fn card_screen_rect(&self, dpi: u32) -> RectInt {
        let scale = dpi.max(1) as f64 / 96.0;
        let margin_px = (SHADOW_MARGIN as f64 * scale).round() as i32;
        let card_w_px = (self.card_width_dips as f64 * scale).round().max(1.0) as i32;
        let card_h_px = (self.card_height_dips as f64 * scale).round().max(1.0) as i32;
        RectInt::new(
            self.window_x + margin_px,
            self.window_y + margin_px,
            card_w_px,
            card_h_px,
        )
    }

    fn apply_appearance(&mut self, glass: GlassAppearance, is_light: bool, glass_allowed: bool) {
        self.glass = glass;
        self.is_light = is_light;
        if !glass_allowed {
            self.card.set_backdrop(None);
        } else if let Some(current) = self.card.backdrop()
            && current.blur_radius() != glass.blur_radius
            && let Some(reblurred) = current.with_blur(glass.blur_radius)
        {
            self.card.set_backdrop(Some(reblurred));
        }
        self.card
            .apply_appearance(&self.glass, self.is_light, self.chrome_radius);
    }

    fn to_card_local(&self, x: f32, y: f32) -> (f32, f32) {
        (x - SHADOW_MARGIN, y - SHADOW_MARGIN)
    }
}

impl WindowHandler for GlassWindowHandler {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        let card_rect = self.card_rect();
        let screen_rect = self.card_screen_rect(canvas.dpi());
        let theme = self.theme();
        let is_light = self.is_light;
        let host = &self.host;
        self.card.paint(canvas, card_rect, screen_rect, |c, _r| {
            c.with_transform(Transform2D::translate(card_rect.left, card_rect.top), |c| {
                host.paint(c, theme, is_light);
            });
        });
    }

    fn hit_test(&self, x: f32, y: f32) -> bool {
        self.card_rect().contains(x, y)
    }

    fn cursor_at(&self, x: f32, y: f32) -> CursorKind {
        let (lx, ly) = self.to_card_local(x, y);
        self.host.cursor_at(lx, ly)
    }

    fn mouse_move(&mut self, ctx: &WindowContext, x: f32, y: f32) {
        if self.dragging_window {
            let mut cursor = POINT::default();
            // SAFETY: `cursor` is a valid stack out buffer.
            if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
                let nx = self.drag_start_window.0 + (cursor.x - self.drag_start_cursor.0);
                let ny = self.drag_start_window.1 + (cursor.y - self.drag_start_cursor.1);
                if nx != self.window_x || ny != self.window_y {
                    self.window_x = nx;
                    self.window_y = ny;
                    // SAFETY: moves our own live layered window; backdrop stays fixed to screen coords.
                    let _ = unsafe {
                        SetWindowPos(
                            ctx.hwnd(),
                            None,
                            nx,
                            ny,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        )
                    };
                    ctx.invalidate();
                }
            }
            return;
        }
        let (lx, ly) = self.to_card_local(x, y);
        let theme = self.theme();
        let is_light = self.is_light;
        self.host.on_mouse_move(ctx, lx, ly, theme, is_light);
    }

    fn mouse_leave(&mut self, ctx: &WindowContext) {
        let theme = self.theme();
        let is_light = self.is_light;
        self.host.on_mouse_leave(ctx, theme, is_light);
    }

    fn mouse_down(&mut self, ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        let (lx, ly) = self.to_card_local(x, y);
        if button == MouseButton::Left
            && ly >= 0.0
            && ly < self.drag_bar_height
            && self.host.root().hit_test(lx, ly).is_none()
        {
            let mut cursor = POINT::default();
            // SAFETY: `cursor` is a valid stack out buffer.
            if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
                self.dragging_window = true;
                self.drag_start_cursor = (cursor.x, cursor.y);
                self.drag_start_window = (self.window_x, self.window_y);
                ctx.set_capture();
                return;
            }
        }
        let theme = self.theme();
        let is_light = self.is_light;
        self.host
            .on_mouse_down(ctx, button, lx, ly, theme, is_light);
    }

    fn mouse_double_click(&mut self, ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        let (lx, ly) = self.to_card_local(x, y);
        let theme = self.theme();
        let is_light = self.is_light;
        self.host
            .on_mouse_double_click(ctx, button, lx, ly, theme, is_light);
    }

    fn mouse_up(&mut self, ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        if self.dragging_window && button == MouseButton::Left {
            self.dragging_window = false;
            ctx.release_capture();
            return;
        }
        let (lx, ly) = self.to_card_local(x, y);
        let theme = self.theme();
        let is_light = self.is_light;
        self.host.on_mouse_up(ctx, button, lx, ly, theme, is_light);
    }

    fn mouse_wheel(&mut self, ctx: &WindowContext, delta: i32, x: f32, y: f32) {
        let (lx, ly) = self.to_card_local(x, y);
        let theme = self.theme();
        let is_light = self.is_light;
        self.host
            .on_mouse_wheel(ctx, delta, lx, ly, theme, is_light);
    }

    fn raw_message(
        &mut self,
        _ctx: &WindowContext,
        msg: u32,
        _wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Option<LRESULT> {
        if msg == WM_CLOSE {
            if let Some(cb) = self.on_close.as_mut() {
                cb();
            }
            return Some(LRESULT(0));
        }
        None
    }

    fn key_down(&mut self, ctx: &WindowContext, vk: u32) {
        if vk == VK_ESCAPE.0 as u32 {
            if let Some(cb) = self.on_close.as_mut() {
                cb();
            }
            return;
        }
        let theme = self.theme();
        let is_light = self.is_light;
        let handled = self.host.on_key_down_handled(ctx, vk, theme, is_light);
        if !handled
            && vk == VK_RETURN.0 as u32
            && let Some(cb) = self.on_enter.as_mut()
        {
            cb();
        }
    }

    fn key_up(&mut self, ctx: &WindowContext, vk: u32) {
        let theme = self.theme();
        let is_light = self.is_light;
        self.host.on_key_up(ctx, vk, theme, is_light);
    }

    fn char_input(&mut self, ctx: &WindowContext, ch: char) {
        let theme = self.theme();
        let is_light = self.is_light;
        self.host.on_char(ctx, ch, theme, is_light);
    }

    fn focus_changed(&mut self, ctx: &WindowContext, focused: bool) {
        let theme = self.theme();
        let is_light = self.is_light;
        if self
            .host
            .set_window_focused(focused, Some(ctx), theme, is_light)
        {
            ctx.invalidate();
        }
    }

    fn timer(&mut self, ctx: &WindowContext, id: usize) {
        let theme = self.theme();
        let is_light = self.is_light;
        self.host.on_timer(ctx, id, theme, is_light);
        if let Some(cb) = self.on_timer.as_mut() {
            cb(id);
        }
    }

    fn setting_change(&mut self, _ctx: &WindowContext, area: Option<&str>) {
        if let Some(cb) = self.on_setting_change.as_mut() {
            cb(area);
        }
    }
}

/// Top-level frosted-glass chrome window hosting a retained [`Widget`] tree on
/// a [`GlassCard`].
pub struct GlassWindow {
    window: LayeredWindow,
}

impl GlassWindow {
    /// Creates a hidden [`GlassWindow`] centred on the target monitor, captures
    /// that monitor's backdrop once (unless `skip_capture` or `custom_backdrop`
    /// is set), lays out `root`, and prepares the initial glass surface.
    pub fn new(
        options: GlassWindowOptions<'_>,
        appearance: &AppearanceService,
        root: Box<dyn Widget>,
    ) -> Result<Self> {
        let total_w = options.card_width_dips + SHADOW_MARGIN * 2.0;
        let total_h = options.card_height_dips + SHADOW_MARGIN * 2.0;
        let (work_area, monitor_rect, scale) = desktop::monitor_for_window_or_cursor(options.owner);
        let (x, y) = centered_position(work_area, total_w, total_h, scale);

        let glass = appearance.glass();
        let is_light = appearance.is_light();
        let backdrop = if let Some(custom) = options.custom_backdrop {
            Some(custom)
        } else if !options.skip_capture && appearance.is_glass_allowed() {
            BackdropSnapshot::capture(monitor_rect, scale, glass.blur_radius, true)
        } else {
            None
        };

        let mut card = GlassCard::new();
        card.set_backdrop(backdrop);
        card.apply_appearance(&glass, is_light, options.chrome_radius);

        let mut host = WidgetHost::new(root);
        host.layout(Rect::from_xywh(
            0.0,
            0.0,
            options.card_width_dips,
            options.card_height_dips,
        ));

        let handler = GlassWindowHandler {
            card,
            host,
            glass,
            is_light,
            chrome_radius: options.chrome_radius,
            card_width_dips: options.card_width_dips,
            card_height_dips: options.card_height_dips,
            window_x: x,
            window_y: y,
            drag_bar_height: options.drag_bar_height,
            dragging_window: false,
            drag_start_cursor: (0, 0),
            drag_start_window: (x, y),
            on_close: options.on_close,
            on_enter: options.on_enter,
            on_setting_change: None,
            on_timer: None,
        };

        let mut win_opts = WindowOptions::new(options.title, x, y, total_w, total_h);
        win_opts.style = WS_POPUP;
        if options.tool_window {
            win_opts.ex_style = WS_EX_TOOLWINDOW;
        }
        win_opts.owner = options.owner;

        let window = LayeredWindow::new(win_opts, handler)?;
        Ok(Self { window })
    }

    pub fn hwnd(&self) -> HWND {
        self.window.hwnd()
    }

    pub fn show(&self) {
        self.window.show();
    }

    pub fn show_no_activate(&self) {
        self.window.show_no_activate();
    }

    pub fn hide(&self) {
        self.window.hide();
    }

    pub fn invalidate(&self) {
        self.window.invalidate();
    }

    pub fn redraw_now(&self) -> Result<()> {
        self.window.redraw_now()
    }

    /// Updates theme, glass sliders, or high-contrast/transparency state live
    /// without recapturing the screen behind the open window.
    pub fn apply_appearance(&self, glass: GlassAppearance, is_light: bool, glass_allowed: bool) {
        self.window.with_handler::<GlassWindowHandler, _>(|h| {
            h.apply_appearance(glass, is_light, glass_allowed);
        });
        self.window.invalidate();
    }

    /// Registers a callback invoked when Windows broadcasts `WM_SETTINGCHANGE`.
    pub fn set_on_setting_change(&self, cb: impl FnMut(Option<&str>) + 'static) {
        self.window.with_handler::<GlassWindowHandler, _>(|h| {
            h.on_setting_change = Some(Box::new(cb));
        });
    }

    /// Registers a callback invoked on `WM_TIMER` ticks for this window.
    pub fn set_on_timer(&self, cb: impl FnMut(usize) + 'static) {
        self.window.with_handler::<GlassWindowHandler, _>(|h| {
            h.on_timer = Some(Box::new(cb));
        });
    }

    /// Replaces the root [`Widget`] tree, lays it out to the card size, and
    /// schedules a repaint.
    pub fn replace_root(&self, root: Box<dyn Widget>) {
        self.window.with_handler::<GlassWindowHandler, _>(|h| {
            let mut host = WidgetHost::new(root);
            host.layout(Rect::from_xywh(
                0.0,
                0.0,
                h.card_width_dips,
                h.card_height_dips,
            ));
            h.host = host;
        });
        self.window.invalidate();
    }

    /// Brings the window to the foreground (used when re-opening Settings).
    pub fn bring_to_front(&self) {
        self.window.show();
        // SAFETY: raises our own live top-level window to the foreground.
        let _ = unsafe { SetForegroundWindow(self.window.hwnd()) };
    }

    /// Arms a Win32 timer on this window.
    pub fn set_timer(&self, id: usize, ms: u32) {
        gf_win::message_window::set_timer(self.window.hwnd(), id, ms);
    }

    /// Cancels a Win32 timer on this window.
    pub fn kill_timer(&self, id: usize) {
        gf_win::message_window::kill_timer(self.window.hwnd(), id);
    }

    /// Gives mutable access to the hosted [`WidgetHost`] (e.g. to update live
    /// control state or trigger re-layout) and invalidates the window.
    pub fn with_host<R>(&self, f: impl FnOnce(&mut WidgetHost) -> R) -> Option<R> {
        let out = self
            .window
            .with_handler::<GlassWindowHandler, _>(|h| f(&mut h.host));
        self.window.invalidate();
        out
    }

    /// Sets initial or programmatic keyboard focus to `target` and invalidates.
    pub fn focus_widget(&self, target: WidgetId) {
        let _ = self
            .window
            .with_handler_ctx::<GlassWindowHandler, _>(|h, ctx| {
                let theme = h.theme();
                let is_light = h.is_light;
                h.host.set_focus(Some(target), Some(ctx), theme, is_light);
            });
        self.window.invalidate();
    }

    /// Shows the window modally over an optional visible `owner` and pumps
    /// Win32 messages until `done.get()` becomes `true`.
    pub fn run_modal(&self, owner: Option<HWND>, done: &Cell<bool>) {
        struct OwnerGuard(Option<HWND>);
        impl Drop for OwnerGuard {
            fn drop(&mut self) {
                if let Some(hwnd) = self.0 {
                    // SAFETY: re-enables the owner window we disabled on entry.
                    if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                        // SAFETY: `hwnd` is still a valid window.
                        let _ = unsafe { EnableWindow(hwnd, true) };
                        // SAFETY: restores focus back to the owner window.
                        let _ = unsafe { SetForegroundWindow(hwnd) };
                    }
                }
            }
        }

        let disabled_owner = owner.filter(|&hwnd| {
            hwnd != self.hwnd()
                // SAFETY: read-only window state queries on a candidate owner HWND.
                && unsafe { IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool() && IsWindowEnabled(hwnd).as_bool() }
        });
        if let Some(hwnd) = disabled_owner {
            // SAFETY: disables the visible owner window for true modal focus.
            let _ = unsafe { EnableWindow(hwnd, false) };
        }
        let _owner_guard = OwnerGuard(disabled_owner);

        self.show();
        // SAFETY: brings our modal dialog to the foreground.
        let _ = unsafe { SetForegroundWindow(self.hwnd()) };

        let mut msg = MSG::default();
        while !done.get() {
            // SAFETY: standard Win32 message loop for the current UI thread.
            let status = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if status.0 <= 0 {
                if status.0 == 0 {
                    // SAFETY: reposts WM_QUIT so the outer app loop exits cleanly.
                    unsafe { PostQuitMessage(msg.wParam.0 as i32) };
                }
                break;
            }
            // SAFETY: translates virtual-key messages and dispatches to WndProc.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        self.hide();
    }

    /// Renders a [`GlassCard`] + [`WidgetHost`] off-screen at `dpi` over a
    /// synthetic or captured [`BackdropSnapshot`] — used by `--render-samples`
    /// and headless tests without showing any window.
    #[allow(clippy::too_many_arguments)]
    pub fn render_offscreen(
        card_width_dips: f32,
        card_height_dips: f32,
        dpi: u32,
        glass: &GlassAppearance,
        is_light: bool,
        chrome_radius: bool,
        backdrop: Option<BackdropSnapshot>,
        card_screen_rect: RectInt,
        root: Box<dyn Widget>,
    ) -> Result<(u32, u32, Vec<u8>)> {
        let total_w_dips = card_width_dips + SHADOW_MARGIN * 2.0;
        let total_h_dips = card_height_dips + SHADOW_MARGIN * 2.0;
        let scale = dpi.max(1) as f32 / 96.0;
        let w_px = (total_w_dips * scale).round().max(1.0) as u32;
        let h_px = (total_h_dips * scale).round().max(1.0) as u32;

        let mut card = GlassCard::new();
        card.set_backdrop(backdrop);
        card.apply_appearance(glass, is_light, chrome_radius);

        let mut host = WidgetHost::new(root);
        host.layout(Rect::from_xywh(0.0, 0.0, card_width_dips, card_height_dips));
        let theme = ThemeColors::for_light(is_light);
        let card_rect = Rect::from_xywh(
            SHADOW_MARGIN,
            SHADOW_MARGIN,
            card_width_dips,
            card_height_dips,
        );

        let mut surface = OffscreenSurface::new(w_px, h_px)?;
        surface.paint(dpi, |canvas| {
            card.paint(canvas, card_rect, card_screen_rect, |c, _r| {
                c.with_transform(Transform2D::translate(card_rect.left, card_rect.top), |c| {
                    host.paint(c, theme, is_light);
                });
            });
        })?;
        Ok((w_px, h_px, surface.pixels().to_vec()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::Label;
    use crate::widget::{Border, Stack};

    #[test]
    fn centered_position_places_window_in_middle_and_clamps_to_work_area() {
        let work = RectInt::new(100, 50, 1920, 1040);
        let (x, y) = centered_position(work, 800.0, 600.0, 1.25);
        // 800 * 1.25 = 1000 -> 100 + (1920 - 1000)/2 = 560
        // 600 * 1.25 = 750  -> 50 + (1040 - 750)/2 = 195
        assert_eq!((x, y), (560, 195));

        // Oversized window clamps to top-left of work area.
        let (cx, cy) = centered_position(work, 3000.0, 2000.0, 1.0);
        assert_eq!((cx, cy), (100, 50));
    }

    #[test]
    fn glass_window_applies_appearance_reblur_and_renders_offscreen() {
        let w = 400;
        let h = 300;
        let mut bg = vec![0u8; (w * h * 4) as usize];
        for px in bg.as_chunks_mut::<4>().0 {
            px[0] = 210; // B
            px[1] = 140; // G
            px[2] = 70; // R
            px[3] = 255;
        }
        let snap =
            BackdropSnapshot::from_pixels(&bg, w, h, RectInt::new(0, 0, w, h), 1.0, 16, true);
        let snap2 =
            BackdropSnapshot::from_pixels(&bg, w, h, RectInt::new(0, 0, w, h), 1.0, 16, true);

        let appearance = AppearanceService::new();
        let mut opts = GlassWindowOptions::new("GlassWindow Test", 260.0, 180.0);
        opts.skip_capture = true;
        opts.custom_backdrop = Some(snap);
        let win = GlassWindow::new(
            opts,
            &appearance,
            Box::new(Border::settings_card(Box::new(Label::card_title("Hello")))),
        )
        .unwrap();

        // Changing blur radius re-blurs kept unblurred copy without dropping backdrop.
        let glass = GlassAppearance {
            blur_radius: 24,
            ..Default::default()
        };
        win.apply_appearance(glass, true, true);
        let reblurred_radius = win
            .window
            .with_handler::<GlassWindowHandler, _>(|h| h.card.backdrop().map(|b| b.blur_radius()))
            .flatten();
        assert_eq!(reblurred_radius, Some(24));

        // Disabling glass falls back to solid panel (backdrop cleared).
        win.apply_appearance(glass, false, false);
        let cleared = win
            .window
            .with_handler::<GlassWindowHandler, _>(|h| h.card.backdrop().is_none());
        assert_eq!(cleared, Some(true));

        // Off-screen render works headlessly in both themes.
        let (pw, ph, pixels) = GlassWindow::render_offscreen(
            260.0,
            180.0,
            96,
            &glass,
            false,
            true,
            Some(snap2),
            RectInt::new(70, 60, 260, 180),
            Box::new(Stack::vertical().child(Box::new(Label::card_title("Gallery")))),
        )
        .unwrap();
        assert_eq!((pw, ph), (340, 260));
        assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
    }
}
