//! Explorer desktop handles and owned desktop-window primitives.
//!
//! Ports `Native/DesktopWindows.cs`: the undocumented shell window layout
//! (Progman → SHELLDLL_DefView → SysListView32, with the pre-24H2 fallback of
//! DefView living under a top-level WorkerW) and waiting for the desktop to
//! appear. The second half ports the Win32 side of `ProgmanOwnedHost`: a
//! surface is owned by Progman through `GWLP_HWNDPARENT`, shown without
//! activation at the bottom of the z-order, never activated on click, put
//! back when something minimises it, and never allowed to rise above other
//! windows.

use std::mem::size_of;
use std::thread::sleep;
use std::time::{Duration, Instant};

use gf_core::layout::RectInt;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MapWindowPoints, MonitorFromPoint, MonitorFromWindow,
};

use crate::capture;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GWLP_HWNDPARENT,
    GetClassNameW, GetCursorPos, GetForegroundWindow, GetParent, GetWindow, GetWindowLongPtrW,
    GetWindowRect, GetWindowTextW, HWND_BOTTOM, HWND_TOP, IsWindow, IsWindowVisible, MA_NOACTIVATE,
    PostMessageW, SIZE_MINIMIZED, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SetParent, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WINDOWPOS, WM_APP, WM_MOUSEACTIVATE, WM_SIZE, WM_WINDOWPOSCHANGING,
};
use windows::core::{BOOL, PCWSTR, w};

/// `WM_APP + 0x40`: posted to ourselves to re-show a minimised surface on the
/// next message-loop turn (the stand-in for `Dispatcher.BeginInvoke`).
const WM_OWNED_SHOW_AGAIN: u32 = WM_APP + 0x40;

/// Snapshot of Explorer's desktop window handles.
///
/// Windows 11 24H2+: Progman → SHELLDLL_DefView → SysListView32, with the
/// wallpaper WorkerW as a child of Progman. Older builds may keep
/// SHELLDLL_DefView inside a top-level WorkerW instead of Progman.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesktopWindows {
    pub progman: HWND,
    pub def_view: HWND,
    pub list_view: HWND,
    pub def_view_host: HWND,
    pub tray: HWND,
}

impl DesktopWindows {
    /// True when both Progman and DefView are non-null and still exist.
    pub fn is_valid(&self) -> bool {
        !self.progman.0.is_null()
            && !self.def_view.0.is_null()
            && is_window(self.progman)
            && is_window(self.def_view)
    }

    /// Reads the current handles from the shell. Missing windows become null
    /// handles (the caller checks [`DesktopWindows::is_valid`]).
    pub fn find() -> Self {
        // SAFETY: `FindWindowW` looks up top-level windows by their static
        // class names; no pointers are retained after the call.
        let progman = unsafe { FindWindowW(w!("Progman"), PCWSTR::null()) }.unwrap_or_default();
        let mut def_view = find_child(progman, w!("SHELLDLL_DefView"));
        let mut host = if def_view.0.is_null() {
            HWND::default()
        } else {
            progman
        };

        if def_view.0.is_null() {
            // Pre-24H2 layout (or after the "0x052C" spawn on old builds):
            // DefView lives inside a top-level WorkerW.
            let mut search = WorkerSearch {
                def_view: HWND::default(),
                host: HWND::default(),
            };
            // SAFETY: `search` lives on this stack for the duration of the
            // synchronous EnumWindows call, and the callback only writes to it.
            let _ = unsafe {
                EnumWindows(
                    Some(find_worker_with_defview),
                    LPARAM(&mut search as *mut WorkerSearch as isize),
                )
            };
            def_view = search.def_view;
            host = search.host;
        }

        let list_view = find_child(def_view, w!("SysListView32"));
        // SAFETY: same as FindWindowW above, for the taskbar window.
        let tray = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.unwrap_or_default();
        Self {
            progman,
            def_view,
            list_view,
            def_view_host: host,
            tray,
        }
    }

    /// Waits until Explorer's desktop exists (valid Progman and DefView, plus
    /// a non-null SysListView32), calling `pump` between tries and backing off
    /// from 100 ms to 1 s. Returns `None` after `timeout`.
    pub fn wait_for_desktop(timeout: Duration, mut pump: Option<&mut dyn FnMut()>) -> Option<Self> {
        let start = Instant::now();
        let mut delay_ms = 100u64;
        while start.elapsed() < timeout {
            let desktop = Self::find();
            if desktop.is_valid() && !desktop.list_view.0.is_null() {
                return Some(desktop);
            }
            if let Some(callback) = &mut pump {
                callback();
            }
            sleep(Duration::from_millis(delay_ms));
            delay_ms = (delay_ms * 2).min(1000);
        }
        None
    }
}

struct WorkerSearch {
    def_view: HWND,
    host: HWND,
}

fn class_name(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    // SAFETY: `buffer` is writable for its whole length and `hwnd` is the
    // window currently reported by EnumWindows.
    let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buffer[..len as usize])
    }
}

fn find_child(parent: HWND, class: PCWSTR) -> HWND {
    if parent.0.is_null() {
        return HWND::default();
    }
    // SAFETY: `parent` is a top-level or shell child window; `class` is a
    // static wide string and no pointer is retained.
    unsafe { FindWindowExW(Some(parent), None, class, PCWSTR::null()) }.unwrap_or_default()
}

unsafe extern "system" fn find_worker_with_defview(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: EnumWindows passes back the `WorkerSearch` pointer given to it.
    let search = unsafe { &mut *(lparam.0 as *mut WorkerSearch) };
    if class_name(hwnd) != "WorkerW" {
        return BOOL::from(true);
    }
    let def_view = find_child(hwnd, w!("SHELLDLL_DefView"));
    if def_view.0.is_null() {
        return BOOL::from(true);
    }
    search.def_view = def_view;
    search.host = hwnd;
    BOOL::from(false)
}

/// True when `hwnd` names an existing window.
pub fn is_window(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    // SAFETY: IsWindow only inspects the handle and never dereferences it.
    unsafe { IsWindow(Some(hwnd)) }.as_bool()
}

/// True when the window has `WS_VISIBLE`.
pub fn is_visible(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    // SAFETY: IsWindowVisible only reads the window's style.
    unsafe { IsWindowVisible(hwnd) }.as_bool()
}

/// `Win32.Style`: the window's `GWL_STYLE` bits.
pub fn style(hwnd: HWND) -> u32 {
    // SAFETY: reads a window-long value; zero/invalid handles return 0.
    unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 }
}

/// `Win32.ExStyle`: the window's `GWL_EXSTYLE` bits.
pub fn ex_style(hwnd: HWND) -> u32 {
    // SAFETY: reads a window-long value; zero/invalid handles return 0.
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 }
}

/// `Win32.Owner`: the window's owner (`GW_OWNER`), or null.
pub fn owner(hwnd: HWND) -> HWND {
    // SAFETY: GetWindow returns a borrowed handle or fails for no owner.
    unsafe { GetWindow(hwnd, GW_OWNER) }.unwrap_or_default()
}

/// `Win32.Rect`: the window's screen rectangle in physical pixels, or an
/// all-zero rectangle when the query fails.
pub fn window_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: `rect` is a valid out pointer for the call.
    let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
    rect
}

/// The current title text of a window (`GetWindowTextW`), empty on failure.
pub fn window_title(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    // SAFETY: `buffer` is writable for its whole length; the call copies at
    // most buffer.len() UTF-16 units and does not retain the pointer.
    let len = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buffer[..len as usize])
    }
}

/// Sets a top-level popup's owner through `GWLP_HWNDPARENT` (the owner is
/// what keeps an owned window above Progman and below normal app windows).
pub fn set_owner(hwnd: HWND, owner: HWND) {
    // SAFETY: for a non-child window GWLP_HWNDPARENT is its owner; the
    // previous owner returned by the call is not needed.
    let _ = unsafe { SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner.0 as isize) };
}

/// Shows a newly created surface at `(x, y)` at the bottom of the z-order
/// without activating or resizing it (`SetWindowPos(HWND_BOTTOM, ...,
/// SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW)`).
pub fn show_owned_at_bottom(hwnd: HWND, x: i32, y: i32) {
    // SAFETY: `hwnd` is the surface's live popup; SWP_NOSIZE keeps the
    // layered surface's size and HWND_BOTTOM keeps it below normal windows.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_BOTTOM),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    };
}

/// Re-shows and re-pins an existing surface (the `SetWindowPos` half of
/// `ProgmanOwnedHost.Reattach`).
pub fn show_owned_pinned(hwnd: HWND) {
    // SAFETY: same as `show_owned_at_bottom`, keeping the current position
    // and size (SWP_NOMOVE | SWP_NOSIZE).
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_BOTTOM),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    };
}

/// Moves a surface to `(x, y)` without activating it or changing its z-order.
pub fn move_owned(hwnd: HWND, x: i32, y: i32) {
    // SAFETY: `hwnd` is a live surface window; SWP_NOZORDER with no insert
    // handle leaves the z-order alone (the C# call passes hwndInsertAfter 0).
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
}

/// Returns the parent window of a child window (`GetParent`), or null on failure.
pub fn parent(hwnd: HWND) -> HWND {
    // SAFETY: `GetParent` only inspects the handle.
    unsafe { GetParent(hwnd) }.unwrap_or_default()
}

/// Re-parents `child` under `new_parent` (`SetParent`).
pub fn set_parent(child: HWND, new_parent: HWND) {
    // SAFETY: `child` and `new_parent` are live window handles.
    let _ = unsafe { SetParent(child, Some(new_parent)) };
}

/// Converts a physical screen point `(screen_x, screen_y)` into `parent`'s
/// client coordinates via `MapWindowPoints(NULL, parent, ...)`, matching
/// `DesktopChildHost.ToParentClient`.
pub fn screen_to_parent_client(parent: HWND, screen_x: i32, screen_y: i32) -> (i32, i32) {
    let mut pts = [POINT {
        x: screen_x,
        y: screen_y,
    }];
    // SAFETY: `pts` is a valid 1-element mutable slice for `MapWindowPoints`.
    let _ = unsafe { MapWindowPoints(None, Some(parent), &mut pts) };
    (pts[0].x, pts[0].y)
}

/// Shows a child surface at parent-client `(cx, cy)` on top of its siblings
/// without activating (`DesktopChildHost.CreateSurface` / `Reattach`).
pub fn show_child_at_top(hwnd: HWND, cx: i32, cy: i32) {
    // SAFETY: `hwnd` is a live child surface window.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            cx,
            cy,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    };
}

/// Moves a child surface to parent-client `(cx, cy)` on top of its siblings
/// without activating (`DesktopChildHost.Move`).
pub fn move_child_at_top(hwnd: HWND, cx: i32, cy: i32) {
    // SAFETY: `hwnd` is a live child surface window.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            cx,
            cy,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
}

/// Returns `(work_area, monitor_bounds, dpi_scale)` for the monitor nearest
/// `anchor`'s centre, matching `FolderPopup.Monitor()` + `Win32.MonitorInfo`.
pub fn monitor_for_rect(anchor: RectInt) -> (RectInt, RectInt, f64) {
    let center = POINT {
        x: anchor.left + anchor.width / 2,
        y: anchor.top + anchor.height / 2,
    };
    // SAFETY: `MONITOR_DEFAULTTONEAREST` always returns a valid monitor handle.
    let monitor = unsafe { MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    // SAFETY: `info.cbSize` is initialized and `info` is a valid out pointer.
    let _ = unsafe { GetMonitorInfoW(monitor, &mut info) };
    let to_rect_int = |r: RECT| RectInt::new(r.left, r.top, r.right - r.left, r.bottom - r.top);
    (
        to_rect_int(info.rcWork),
        to_rect_int(info.rcMonitor),
        capture::monitor_scale(monitor),
    )
}

/// Returns `(work_area, monitor_bounds, dpi_scale)` for the owner's monitor,
/// or the monitor currently holding the pointer, falling back to the primary
/// monitor (ports `GlassWindow.TargetMonitor`).
pub fn monitor_for_window_or_cursor(owner: Option<HWND>) -> (RectInt, RectInt, f64) {
    let monitor = if let Some(hwnd) = owner
        && !hwnd.0.is_null()
        && is_window(hwnd)
    {
        // SAFETY: `hwnd` is verified live; MONITOR_DEFAULTTONEAREST always succeeds.
        unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }
    } else {
        let mut cursor = POINT::default();
        // SAFETY: `cursor` is a valid out pointer; falls back to primary on failure.
        if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
            // SAFETY: MONITOR_DEFAULTTONEAREST always returns a valid monitor.
            unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST) }
        } else {
            // SAFETY: MONITOR_DEFAULTTOPRIMARY always returns the primary monitor.
            unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }
        }
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    // SAFETY: `info.cbSize` is initialized and `info` is a valid out pointer.
    let _ = unsafe { GetMonitorInfoW(monitor, &mut info) };
    let to_rect_int = |r: RECT| RectInt::new(r.left, r.top, r.right - r.left, r.bottom - r.top);
    (
        to_rect_int(info.rcWork),
        to_rect_int(info.rcMonitor),
        capture::monitor_scale(monitor),
    )
}

/// The primary monitor's work area in physical pixels (`Win32.PrimaryWorkArea`).
pub fn primary_work_area() -> RECT {
    // SAFETY: `MONITOR_DEFAULTTOPRIMARY` always returns the primary monitor handle.
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    // SAFETY: `info.cbSize` is set and `info` is a valid out pointer.
    let _ = unsafe { GetMonitorInfoW(monitor, &mut info) };
    info.rcWork
}

/// The foreground window (`GetForegroundWindow`), or null when none.
pub fn foreground_window() -> HWND {
    // SAFETY: reads the calling desktop's foreground window handle.
    unsafe { GetForegroundWindow() }
}

/// The window-procedure rules of `ProgmanOwnedHost`:
///
/// * `WM_MOUSEACTIVATE` returns `MA_NOACTIVATE` so clicking a surface never
///   activates it or brings it forward.
/// * `WM_SIZE` with `SIZE_MINIMIZED` posts a private message that re-shows
///   the surface with `SW_SHOWNOACTIVATE` and pins it to `HWND_BOTTOM` on the
///   next message-loop turn (C# uses `Dispatcher.BeginInvoke`).
/// * `WM_WINDOWPOSCHANGING` rewrites any z-order change (unless
///   `SWP_NOZORDER` is set) to `HWND_BOTTOM`, so clicks, `ShowWindow` and
///   drag loops can never raise a surface above other windows.
///
/// Returns `Some(result)` when the message is fully handled, `None` to let
/// the layered window's own handling (and the tile handler's hook) continue.
pub fn owned_host_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if msg == WM_MOUSEACTIVATE {
        return Some(LRESULT(MA_NOACTIVATE as isize));
    }
    if msg == WM_SIZE && wparam.0 == SIZE_MINIMIZED as usize {
        // SAFETY: posts to the window whose procedure is running; the message
        // carries no pointers and is handled on this UI thread.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_OWNED_SHOW_AGAIN, WPARAM(0), LPARAM(0)) };
        return None;
    }
    if msg == WM_OWNED_SHOW_AGAIN {
        // SAFETY: `hwnd` is live; SW_SHOWNOACTIVATE re-shows it without
        // activation and the SetWindowPos keeps it pinned below app windows.
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        // SAFETY: same live window; no SWP_SHOWWINDOW because ShowWindow just
        // displayed it (matches the C# deferred callback).
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_BOTTOM),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
        return Some(LRESULT(0));
    }
    if msg == WM_WINDOWPOSCHANGING && lparam.0 != 0 {
        // SAFETY: for WM_WINDOWPOSCHANGING, lParam points to a writable
        // WINDOWPOS that the window procedure may modify in place.
        let pos = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
        if (pos.flags.0 & SWP_NOZORDER.0) == 0 && pos.hwndInsertAfter != HWND_BOTTOM {
            pos.hwndInsertAfter = HWND_BOTTOM;
        }
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
    };

    /// A plain hidden top-level popup used as a stand-in window handle.
    struct TestPopup(HWND);

    impl TestPopup {
        fn new() -> Self {
            // SAFETY: the predefined STATIC class needs no registration; the
            // window is created hidden and destroyed in Drop.
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("STATIC"),
                    w!("gf-win desktop test"),
                    WS_POPUP,
                    0,
                    0,
                    8,
                    8,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .expect("create test popup");
            Self(hwnd)
        }
    }

    impl Drop for TestPopup {
        fn drop(&mut self) {
            // SAFETY: `self.0` belongs to this value and is destroyed once.
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn is_valid_requires_live_progman_and_defview() {
        let progman = TestPopup::new();
        let def_view = TestPopup::new();
        let mut desktop = DesktopWindows {
            progman: progman.0,
            def_view: def_view.0,
            list_view: HWND::default(),
            def_view_host: progman.0,
            tray: HWND::default(),
        };
        assert!(desktop.is_valid());

        let stale_def_view = def_view.0;
        drop(def_view);
        desktop.def_view = stale_def_view;
        assert!(!desktop.is_valid(), "destroyed DefView is not valid");

        desktop.def_view = progman.0;
        assert!(desktop.is_valid());
        desktop.progman = HWND::default();
        assert!(!desktop.is_valid(), "null Progman is not valid");

        desktop.progman = stale_def_view;
        assert!(!desktop.is_valid(), "destroyed Progman is not valid");
    }

    #[test]
    fn find_and_wait_find_the_running_shell_desktop() {
        let found = DesktopWindows::find();
        if !found.is_valid() {
            // GitHub's non-interactive runners may have no Explorer shell.
            eprintln!("skipping real-shell assertions: no Explorer desktop: {found:?}");
            return;
        }
        assert!(
            !found.list_view.0.is_null(),
            "SysListView32 not found: {found:?}"
        );
        assert!(
            !found.def_view_host.0.is_null(),
            "DefView host not found: {found:?}"
        );
        assert!(
            !found.tray.0.is_null(),
            "Shell_TrayWnd not found: {found:?}"
        );

        let waited = DesktopWindows::wait_for_desktop(Duration::from_secs(2), None)
            .expect("desktop ready immediately when Explorer is running");
        assert!(waited.is_valid());
        assert!(!waited.list_view.0.is_null());
    }

    #[test]
    fn window_title_reads_the_created_window_caption() {
        // SAFETY: STATIC is a predefined class; the window is created hidden
        // and destroyed before returning.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("GlassFolders.Tile.work"),
                WS_POPUP,
                0,
                0,
                8,
                8,
                None,
                None,
                None,
                None,
            )
        }
        .expect("create titled popup");
        assert_eq!(window_title(hwnd), "GlassFolders.Tile.work");
        // SAFETY: `hwnd` was created above and is destroyed once.
        let _ = unsafe { DestroyWindow(hwnd) };
    }

    #[test]
    fn wait_for_desktop_zero_timeout_returns_none_without_pumping() {
        let mut pumped = 0u32;
        let mut pump = || pumped += 1;
        let result = DesktopWindows::wait_for_desktop(Duration::ZERO, Some(&mut pump));
        assert!(result.is_none());
        assert_eq!(pumped, 0);
    }

    #[test]
    fn primary_work_area_is_non_empty() {
        let area = primary_work_area();
        assert!(area.right > area.left, "work area width: {area:?}");
        assert!(area.bottom > area.top, "work area height: {area:?}");
    }
}
