//! Desktop-layer hosts for folder tile surfaces.
//!
//! Ports `App/Desktop/IDesktopHost.cs`, `DesktopSurface.cs` and
//! `ProgmanOwnedHost.cs`. The Win32 pieces the host needs live in
//! `gf-win::desktop`; the layered surface itself is `gf-ui::window`.
//!
//! R2.3 implements the default owned host (each surface is a top-level
//! non-activating tool window owned by Progman through `GWLP_HWNDPARENT`).
//! The two child hosts, the shell watcher and the surface `Lost` event arrive
//! with Phase 4 (R4.1, R4.8).

use std::fmt;

use gf_ui::graphics::Canvas;
use gf_ui::window::{LayeredWindow, MouseButton, WindowContext, WindowHandler, WindowOptions};
use gf_win::desktop::{
    DesktopWindows, is_visible, is_window, move_owned, owned_host_message, owner, set_owner,
    show_owned_at_bottom, show_owned_pinned, window_rect,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    WS_CLIPCHILDREN, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::Error;

/// `IDesktopHost` implementations selected by `--host=`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DesktopHostKind {
    #[default]
    Owned,
    ChildDefView,
    ChildProgman,
}

impl DesktopHostKind {
    /// Ports `DesktopHostFactory.Parse`: `"child"`/`"child-defview"` select
    /// the DefView child host, `"child-progman"` the Progman child host;
    /// anything else (including no value) is the owned host.
    pub fn parse(value: Option<&str>) -> Self {
        match value.map(str::to_ascii_lowercase).as_deref() {
            Some("child" | "child-defview") => Self::ChildDefView,
            Some("child-progman") => Self::ChildProgman,
            _ => Self::Owned,
        }
    }
}

/// Errors from creating a desktop surface.
#[derive(Debug)]
pub enum DesktopError {
    /// The C# `InvalidOperationException("Desktop shell is not available.")`.
    ShellUnavailable,
    /// The layered window could not be created or initialised.
    Window(Error),
}

impl fmt::Display for DesktopError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ShellUnavailable => formatter.write_str("Desktop shell is not available."),
            Self::Window(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for DesktopError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::ShellUnavailable => None,
            Self::Window(error) => Some(error),
        }
    }
}

impl From<Error> for DesktopError {
    fn from(error: Error) -> Self {
        Self::Window(error)
    }
}

/// One layered surface on the desktop layer (`DesktopSurface.cs`).
///
/// Dropping or calling [`DesktopSurface::dispose`] destroys the native
/// window. The C# `Lost` event (someone else destroyed the window) is not
/// ported yet: nothing exposes the handle to foreign destruction before the
/// Phase 4 shell watcher.
pub struct DesktopSurface {
    id: String,
    window: Option<LayeredWindow>,
}

impl DesktopSurface {
    /// The folder id this surface was created for.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The native window handle, or `None` after disposal.
    pub fn hwnd(&self) -> Option<HWND> {
        self.window.as_ref().map(LayeredWindow::hwnd)
    }

    /// True while the surface is not disposed and its window still exists.
    pub fn is_alive(&self) -> bool {
        self.hwnd().is_some_and(is_window)
    }

    /// The window's screen rectangle in physical pixels (all zero once the
    /// window is gone), matching C# `DesktopSurface.ScreenRect`.
    pub fn screen_rect(&self) -> RECT {
        self.hwnd().map(window_rect).unwrap_or_default()
    }

    /// The layered window (painting state and DIB pixel access).
    pub fn window(&self) -> Option<&LayeredWindow> {
        self.window.as_ref()
    }

    /// Destroys the native window now instead of at drop.
    pub fn dispose(&mut self) {
        self.window = None;
    }
}

/// The `IDesktopHost` interface.
pub trait DesktopHost {
    /// Host name used in logs and the layout file name.
    fn name(&self) -> &'static str;

    /// Current Explorer desktop handles, or `None` when the shell is not
    /// available.
    fn desktop(&self) -> Option<DesktopWindows>;

    /// Re-reads Explorer's desktop handles; false when the shell is not ready.
    fn refresh_desktop(&mut self) -> bool;

    /// Creates a surface showing `content` with its top-left at screen pixel
    /// `(x, y)` and its layered surface sized `size_dips` (WPF sized the
    /// window to its content; the layered surface needs the size up front).
    fn create_surface(
        &mut self,
        id: &str,
        content: Box<dyn WindowHandler>,
        x: i32,
        y: i32,
        size_dips: (f32, f32),
    ) -> Result<DesktopSurface, DesktopError>;

    /// Reconnects an existing surface to the (possibly new) desktop. False
    /// means the caller has to recreate the surface.
    fn reattach(&mut self, surface: &DesktopSurface) -> bool;

    /// Moves a surface so its top-left is at screen pixel `(x, y)`.
    fn move_surface(&self, surface: &DesktopSurface, x: i32, y: i32);

    /// True when the surface is still connected to the current desktop the
    /// way this host expects.
    fn is_attached(&self, surface: &DesktopSurface) -> bool;
}

/// Applies the `ProgmanOwnedHost` window-procedure rules before delegating to
/// the tile's own handler.
struct OwnedSurfaceHandler {
    content: Box<dyn WindowHandler>,
}

impl WindowHandler for OwnedSurfaceHandler {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        self.content.paint(canvas);
    }

    fn dpi_changed(&mut self, ctx: &WindowContext, dpi: u32) {
        self.content.dpi_changed(ctx, dpi);
    }

    fn size_changed(&mut self, ctx: &WindowContext, width_dips: f32, height_dips: f32) {
        self.content.size_changed(ctx, width_dips, height_dips);
    }

    fn hit_test(&self, x: f32, y: f32) -> bool {
        self.content.hit_test(x, y)
    }

    fn mouse_move(&mut self, ctx: &WindowContext, x: f32, y: f32) {
        self.content.mouse_move(ctx, x, y);
    }

    fn mouse_leave(&mut self, ctx: &WindowContext) {
        self.content.mouse_leave(ctx);
    }

    fn mouse_down(&mut self, ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        self.content.mouse_down(ctx, button, x, y);
    }

    fn mouse_up(&mut self, ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        self.content.mouse_up(ctx, button, x, y);
    }

    fn mouse_wheel(&mut self, ctx: &WindowContext, delta: i32, x: f32, y: f32) {
        self.content.mouse_wheel(ctx, delta, x, y);
    }

    fn mouse_hwheel(&mut self, ctx: &WindowContext, delta: i32, x: f32, y: f32) {
        self.content.mouse_hwheel(ctx, delta, x, y);
    }

    fn raw_message(
        &mut self,
        ctx: &WindowContext,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        if let Some(result) = owned_host_message(ctx.hwnd(), msg, wparam, lparam) {
            return Some(result);
        }
        self.content.raw_message(ctx, msg, wparam, lparam)
    }
}

/// Option A from `ProgmanOwnedHost.cs`: each surface is a top-level popup
/// owned by Progman. Owned windows stay above their owner, so the surface
/// sits just above the desktop and below normal app windows. `WS_EX_TOOLWINDOW`
/// and `WS_EX_NOACTIVATE` keep it out of the taskbar and Alt+Tab, and the
/// window procedure never activates or raises it.
#[derive(Debug, Default)]
pub struct ProgmanOwnedHost {
    desktop: Option<DesktopWindows>,
}

impl ProgmanOwnedHost {
    /// Creates a host that has not read the desktop handles yet.
    pub fn new() -> Self {
        Self::default()
    }

    fn ensure_desktop(&mut self) -> Result<DesktopWindows, DesktopError> {
        if self.desktop.is_none() && !self.refresh_desktop() {
            return Err(DesktopError::ShellUnavailable);
        }
        self.desktop.ok_or(DesktopError::ShellUnavailable)
    }

    #[cfg(test)]
    fn set_desktop_for_test(&mut self, desktop: DesktopWindows) {
        self.desktop = Some(desktop);
    }
}

impl DesktopHost for ProgmanOwnedHost {
    fn name(&self) -> &'static str {
        "owned"
    }

    fn desktop(&self) -> Option<DesktopWindows> {
        self.desktop
    }

    fn refresh_desktop(&mut self) -> bool {
        let found = DesktopWindows::find();
        self.desktop = found.is_valid().then_some(found);
        self.desktop.is_some()
    }

    fn create_surface(
        &mut self,
        id: &str,
        content: Box<dyn WindowHandler>,
        x: i32,
        y: i32,
        size_dips: (f32, f32),
    ) -> Result<DesktopSurface, DesktopError> {
        let desktop = self.ensure_desktop()?;
        let title = format!("GlassFolders.Tile.{id}");
        let options = WindowOptions {
            title: &title,
            x,
            y,
            width_dips: size_dips.0,
            height_dips: size_dips.1,
            style: WS_POPUP | WS_CLIPCHILDREN,
            ex_style: WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            owner: None,
        };
        let window = LayeredWindow::new(options, OwnedSurfaceHandler { content })?;
        let hwnd = window.hwnd();
        // C#: source.AddHook(WndProc); var surface = ...; Attach(surface.Hwnd);
        // SetWindowPos(surface.Hwnd, HWND_BOTTOM, x, y, 0, 0, SWP_NOSIZE |
        // SWP_NOACTIVATE | SWP_SHOWWINDOW).
        set_owner(hwnd, desktop.progman);
        show_owned_at_bottom(hwnd, x, y);
        Ok(DesktopSurface {
            id: id.to_string(),
            window: Some(window),
        })
    }

    fn reattach(&mut self, surface: &DesktopSurface) -> bool {
        let Some(desktop) = self.desktop else {
            return false;
        };
        if !surface.is_alive() {
            return false;
        }
        let Some(hwnd) = surface.hwnd() else {
            return false;
        };
        set_owner(hwnd, desktop.progman);
        show_owned_pinned(hwnd);
        true
    }

    fn move_surface(&self, surface: &DesktopSurface, x: i32, y: i32) {
        if let Some(hwnd) = surface.hwnd() {
            move_owned(hwnd, x, y);
        }
    }

    fn is_attached(&self, surface: &DesktopSurface) -> bool {
        let Some(desktop) = self.desktop else {
            return false;
        };
        if !surface.is_alive() {
            return false;
        }
        let Some(hwnd) = surface.hwnd() else {
            return false;
        };
        owner(hwnd) == desktop.progman && is_visible(hwnd)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, MutexGuard};

    use gf_ui::graphics::{Color, Rect};
    use gf_ui::window::WindowOptions;
    use gf_win::desktop::{
        DesktopWindows, ex_style, foreground_window, is_window, owner, style, window_title,
    };
    use gf_win::message_window::{pump_pending_messages, send_message};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BOTTOM, HWND_TOP, MA_NOACTIVATE, SIZE_MINIMIZED, SWP_NOZORDER, WINDOWPOS,
        WM_MOUSEACTIVATE, WM_SIZE, WM_WINDOWPOSCHANGING, WS_CHILD, WS_CLIPCHILDREN,
        WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    use super::*;

    /// Serializes tests that create and show real top-level windows.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn lock() -> MutexGuard<'static, ()> {
        TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Offscreen coordinates so the test windows never cover the owner's
    /// desktop or take a click.
    const OFFSCREEN_X: i32 = 20_000;
    const OFFSCREEN_Y: i32 = 20_000;

    struct PaintedSquare {
        color: Color,
    }

    impl WindowHandler for PaintedSquare {
        fn paint(&mut self, canvas: &mut Canvas<'_>) {
            let (width, height) = canvas.size_dips();
            canvas.fill_rect(Rect::from_xywh(0.0, 0.0, width, height), self.color);
        }
    }

    fn square() -> Box<dyn WindowHandler> {
        Box::new(PaintedSquare {
            color: Color::from_rgba8(20, 60, 200, 128),
        })
    }

    /// A hidden layered window used as the injected "Progman" so the host
    /// tests do not depend on Explorer being present.
    fn dummy_owner() -> LayeredWindow {
        LayeredWindow::new(
            WindowOptions::new("gf-app owned host test owner", 40, 40, 8.0, 8.0),
            PaintedSquare {
                color: Color::WHITE,
            },
        )
        .expect("create hidden dummy owner")
    }

    fn synthetic_desktop(owner_window: &LayeredWindow) -> DesktopWindows {
        DesktopWindows {
            progman: owner_window.hwnd(),
            def_view: owner_window.hwnd(),
            list_view: HWND::default(),
            def_view_host: owner_window.hwnd(),
            tray: HWND::default(),
        }
    }

    fn host_over(owner_window: &LayeredWindow) -> ProgmanOwnedHost {
        let mut host = ProgmanOwnedHost::new();
        host.set_desktop_for_test(synthetic_desktop(owner_window));
        host
    }

    #[test]
    fn host_kind_parses_the_csharp_names() {
        for (value, expected) in [
            (None, DesktopHostKind::Owned),
            (Some("owned"), DesktopHostKind::Owned),
            (Some("OWNED"), DesktopHostKind::Owned),
            (Some(""), DesktopHostKind::Owned),
            (Some("something-else"), DesktopHostKind::Owned),
            (Some("child"), DesktopHostKind::ChildDefView),
            (Some("child-defview"), DesktopHostKind::ChildDefView),
            (Some("Child-DefView"), DesktopHostKind::ChildDefView),
            (Some("child-progman"), DesktopHostKind::ChildProgman),
            (Some("CHILD-PROGMAN"), DesktopHostKind::ChildProgman),
        ] {
            assert_eq!(DesktopHostKind::parse(value), expected, "value {value:?}");
        }
    }

    #[test]
    fn owned_host_creates_a_tool_window_owned_by_progman() {
        let _guard = lock();
        let owner_window = dummy_owner();
        let expected_owner = owner_window.hwnd();
        let mut host = host_over(&owner_window);
        assert_eq!(host.name(), "owned");
        assert_eq!(host.desktop(), Some(synthetic_desktop(&owner_window)));

        let mut surface = host
            .create_surface("work", square(), OFFSCREEN_X, OFFSCREEN_Y, (96.0, 80.0))
            .expect("create owned surface");
        let hwnd = surface.hwnd().expect("live handle");
        assert_eq!(surface.id(), "work");
        assert!(surface.is_alive());
        assert_eq!(window_title(hwnd), "GlassFolders.Tile.work");

        let style_bits = style(hwnd);
        assert_ne!(
            style_bits & WS_POPUP.0,
            0,
            "WS_POPUP missing: {style_bits:#x}"
        );
        assert_ne!(style_bits & WS_CLIPCHILDREN.0, 0, "WS_CLIPCHILDREN missing");
        assert_eq!(style_bits & WS_CHILD.0, 0, "surface must be top-level");
        let ex_bits = ex_style(hwnd);
        assert_ne!(ex_bits & WS_EX_TOOLWINDOW.0, 0, "WS_EX_TOOLWINDOW missing");
        assert_ne!(ex_bits & WS_EX_NOACTIVATE.0, 0, "WS_EX_NOACTIVATE missing");
        assert_ne!(ex_bits & WS_EX_LAYERED.0, 0, "WS_EX_LAYERED missing");
        assert_eq!(ex_bits & WS_EX_APPWINDOW.0, 0, "must not be an app window");
        assert_eq!(owner(hwnd), expected_owner);
        assert!(is_visible(hwnd));
        assert!(host.is_attached(&surface));

        let window = surface.window().expect("window while alive");
        let (pixel_width, pixel_height) = window.size_pixels();
        let (dip_width, dip_height) = window.size_dips();
        assert!((dip_width - 96.0).abs() < 0.01, "dip width {dip_width}");
        assert!((dip_height - 80.0).abs() < 0.01, "dip height {dip_height}");
        assert_eq!(
            window.alpha_at(pixel_width / 2, pixel_height / 2),
            Some(128),
            "surface content is painted"
        );

        let rect = surface.screen_rect();
        assert_eq!(
            (rect.left, rect.top, rect.right, rect.bottom),
            (
                OFFSCREEN_X,
                OFFSCREEN_Y,
                OFFSCREEN_X + pixel_width as i32,
                OFFSCREEN_Y + pixel_height as i32
            )
        );

        // C# WM_MOUSEACTIVATE returns MA_NOACTIVATE.
        let result = send_message(hwnd, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0));
        assert_eq!(result, LRESULT(MA_NOACTIVATE as isize));

        // WM_WINDOWPOSCHANGING rewrites a raise request to HWND_BOTTOM in place.
        let mut raise = WINDOWPOS {
            hwnd,
            hwndInsertAfter: HWND_TOP,
            ..WINDOWPOS::default()
        };
        let pointer = &mut raise as *mut WINDOWPOS as isize;
        send_message(hwnd, WM_WINDOWPOSCHANGING, WPARAM(0), LPARAM(pointer));
        assert_eq!(raise.hwndInsertAfter, HWND_BOTTOM);

        // ...but leaves the insert-after alone when SWP_NOZORDER is set.
        let mut no_zorder = WINDOWPOS {
            hwnd,
            hwndInsertAfter: HWND_TOP,
            flags: SWP_NOZORDER,
            ..WINDOWPOS::default()
        };
        let pointer = &mut no_zorder as *mut WINDOWPOS as isize;
        send_message(hwnd, WM_WINDOWPOSCHANGING, WPARAM(0), LPARAM(pointer));
        assert_eq!(no_zorder.hwndInsertAfter, HWND_TOP);

        // Move keeps the size and attachment and updates the screen rect.
        host.move_surface(&surface, OFFSCREEN_X + 120, OFFSCREEN_Y + 80);
        let moved = surface.screen_rect();
        assert_eq!(
            (moved.left, moved.top, moved.right, moved.bottom),
            (
                OFFSCREEN_X + 120,
                OFFSCREEN_Y + 80,
                OFFSCREEN_X + 120 + pixel_width as i32,
                OFFSCREEN_Y + 80 + pixel_height as i32
            )
        );
        assert_eq!(owner(hwnd), expected_owner);

        // Reattach re-shows a hidden surface and re-establishes the owner.
        window.hide();
        assert!(!is_visible(hwnd));
        assert!(!host.is_attached(&surface));
        assert!(host.reattach(&surface));
        assert!(is_visible(hwnd));
        assert!(host.is_attached(&surface));
        assert_eq!(owner(hwnd), expected_owner);

        // Dispose destroys the native window; host operations become no-ops.
        surface.dispose();
        assert!(!surface.is_alive());
        assert_eq!(surface.hwnd(), None);
        assert_eq!(surface.window().map(|_| ()), None);
        assert_eq!(
            (
                surface.screen_rect().left,
                surface.screen_rect().top,
                surface.screen_rect().right,
                surface.screen_rect().bottom
            ),
            (0, 0, 0, 0)
        );
        assert!(!is_window(hwnd));
        assert!(!host.reattach(&surface));
        assert!(!host.is_attached(&surface));
        host.move_surface(&surface, 10, 10);
        drop(owner_window);
    }

    #[test]
    fn minimized_surface_is_reshown_without_activation_on_the_next_turn() {
        let _guard = lock();
        let owner_window = dummy_owner();
        let mut host = host_over(&owner_window);
        let surface = host
            .create_surface(
                "minimized",
                square(),
                OFFSCREEN_X,
                OFFSCREEN_Y,
                (64.0, 64.0),
            )
            .expect("create owned surface");
        let hwnd = surface.hwnd().expect("live handle");
        let window = surface.window().expect("window while alive");

        window.hide();
        assert!(!is_visible(hwnd));
        // WM_SIZE(SIZE_MINIMIZED) posts a private message (C# BeginInvoke);
        // the window is not shown synchronously by that message.
        send_message(hwnd, WM_SIZE, WPARAM(SIZE_MINIMIZED as usize), LPARAM(0));
        assert!(!is_visible(hwnd), "show is deferred to the next turn");

        pump_pending_messages();
        assert!(is_visible(hwnd), "deferred message re-shows the surface");
        assert!(host.is_attached(&surface));
        assert_eq!(owner(hwnd), owner_window.hwnd());
        assert_ne!(
            foreground_window(),
            hwnd,
            "re-show must not activate (SW_SHOWNOACTIVATE)"
        );
    }

    #[test]
    fn refresh_desktop_reads_the_shell_and_creation_needs_it() {
        let _guard = lock();
        let mut host = ProgmanOwnedHost::new();
        assert_eq!(host.desktop(), None);
        assert!(!host.is_attached(&DesktopSurface {
            id: "none".to_string(),
            window: None,
        }));
        assert!(!host.reattach(&DesktopSurface {
            id: "none".to_string(),
            window: None,
        }));

        let found = DesktopWindows::find();
        if !found.is_valid() {
            // GitHub's non-interactive runners may have no Explorer shell.
            assert!(!host.refresh_desktop());
            let error = host
                .create_surface("work", square(), 0, 0, (48.0, 48.0))
                .err()
                .expect("no shell means no surface");
            assert!(matches!(error, DesktopError::ShellUnavailable));
            assert_eq!(error.to_string(), "Desktop shell is not available.");
            return;
        }

        assert!(host.refresh_desktop());
        assert_eq!(host.desktop(), Some(found));
        let surface = host
            .create_surface(
                "real-shell",
                square(),
                OFFSCREEN_X,
                OFFSCREEN_Y,
                (48.0, 48.0),
            )
            .expect("create surface on the real desktop");
        let hwnd = surface.hwnd().expect("live handle");
        assert_eq!(owner(hwnd), found.progman);
        assert!(host.is_attached(&surface));
        assert!(is_visible(hwnd));
        assert_eq!(
            ex_style(hwnd) & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_LAYERED.0),
            WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_LAYERED.0
        );
        drop(surface);
        assert!(!is_window(hwnd));
    }

    #[test]
    fn desktop_error_displays_the_csharp_message() {
        let unavailable = DesktopError::ShellUnavailable;
        assert_eq!(unavailable.to_string(), "Desktop shell is not available.");
        assert!(std::error::Error::source(&unavailable).is_none());
    }
}
