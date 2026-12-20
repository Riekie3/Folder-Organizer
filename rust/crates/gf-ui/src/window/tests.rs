use std::mem::size_of;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEINPUT, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, DispatchMessageW, GetCursorPos, GetSystemMetrics, GetWindowRect, HTCLIENT,
    HTTRANSPARENT, HWND_TOPMOST, IsWindow, IsWindowVisible, MSG, PM_REMOVE, PeekMessageW,
    SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW,
    SetCursorPos, SetWindowPos, TranslateMessage, WM_DPICHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST,
    WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_WINDOWPOSCHANGING, WM_XBUTTONDOWN, WM_XBUTTONUP,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WindowFromPoint, XBUTTON1, XBUTTON2,
};

use super::{
    LayeredWindow, MouseButton, WM_APP_PROBE, WM_MOUSELEAVE, WindowContext, WindowHandler,
    WindowOptions, dips_to_pixels,
};
use crate::graphics::{Canvas, Color, Rect};

/// Serializes the tests that create real top-level windows and touch the
/// desktop cursor.
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn pump_messages() {
    let mut message = MSG::default();
    // SAFETY: `message` is a valid MSG buffer; PM_REMOVE drains this
    // thread's message queue.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn pack_xy(x: i32, y: i32) -> LPARAM {
    let low = x as isize & 0xFFFF;
    let high = y as isize & 0xFFFF;
    LPARAM((high << 16) | low)
}

fn window_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: `rect` is a valid out pointer for this live window.
    unsafe { GetWindowRect(hwnd, &mut rect) }.unwrap();
    rect
}

fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 1e-3,
        "expected {expected}, got {actual}"
    );
}

struct RoundedPainter {
    color: Color,
}

impl WindowHandler for RoundedPainter {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        let (width, height) = canvas.size_dips();
        canvas.fill_rounded_rect(
            Rect::from_xywh(20.0, 20.0, width - 40.0, height - 40.0),
            16.0,
            self.color,
        );
    }
}

#[test]
fn initial_paint_reports_sizes_and_premultiplied_pixels() {
    let _guard = lock();
    let window = LayeredWindow::new(
        WindowOptions::new("paint-test", 60, 60, 240.0, 240.0),
        RoundedPainter {
            color: Color::from_rgba8(200, 80, 40, 128),
        },
    )
    .unwrap();

    let dpi = window.dpi();
    assert!(dpi > 0);
    let expected_px = dips_to_pixels(240.0, dpi);
    let (pixel_width, pixel_height) = window.size_pixels();
    assert_eq!((pixel_width, pixel_height), (expected_px, expected_px));
    let (width_dips, height_dips) = window.size_dips();
    assert_close(width_dips, 240.0);
    assert_close(height_dips, 240.0);

    let centre = (pixel_width / 2, pixel_height / 2);
    assert_eq!(window.alpha_at(centre.0, centre.1), Some(128));
    let pixel = window.pixel_bgra(centre.0, centre.1).unwrap();
    assert_eq!(pixel[3], 128);
    // Premultiplied BGRA: blue 20, green 40, red 100, alpha 128.
    for (channel, expected) in [(0, 20), (1, 40), (2, 100)] {
        assert!(
            i32::from(pixel[channel]).abs_diff(expected) <= 2,
            "expected channel {expected} in {pixel:?}"
        );
    }

    let corner = dips_to_pixels(22.0, dpi);
    assert_eq!(window.alpha_at(corner, corner), Some(0));
    assert_eq!(window.pixel_bgra(0, 0), Some([0, 0, 0, 0]));
    assert_eq!(window.alpha_at(pixel_width, centre.1), None);
    assert_eq!(window.pixel_bgra(centre.0, pixel_height), None);
}

struct AlphaFill(Arc<AtomicU32>);

impl WindowHandler for AlphaFill {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        let (width, height) = canvas.size_dips();
        let alpha = self.0.load(Ordering::SeqCst) as u8;
        canvas.fill_rect(
            Rect::from_xywh(0.0, 0.0, width, height),
            Color::from_rgba8(10, 20, 30, alpha),
        );
    }
}

#[test]
fn redraw_now_repaints_on_demand() {
    let _guard = lock();
    let alpha = Arc::new(AtomicU32::new(64));
    let window = LayeredWindow::new(
        WindowOptions::new("redraw-test", 60, 60, 120.0, 80.0),
        AlphaFill(Arc::clone(&alpha)),
    )
    .unwrap();
    let (width, height) = window.size_pixels();
    assert_eq!(window.alpha_at(width / 2, height / 2), Some(64));

    alpha.store(200, Ordering::SeqCst);
    assert_eq!(window.alpha_at(width / 2, height / 2), Some(64));
    window.redraw_now().unwrap();
    assert_eq!(window.alpha_at(width / 2, height / 2), Some(200));
    assert_eq!(window.alpha_at(width - 1, height - 1), Some(200));
}

#[test]
fn invalidate_repaints_on_the_next_paint_message() {
    let _guard = lock();
    let alpha = Arc::new(AtomicU32::new(64));
    let window = LayeredWindow::new(
        WindowOptions::new("invalidate-test", 60, 60, 120.0, 80.0),
        AlphaFill(Arc::clone(&alpha)),
    )
    .unwrap();
    let (width, height) = window.size_pixels();
    window.show_no_activate();
    pump_messages();
    assert_eq!(window.alpha_at(width / 2, height / 2), Some(64));

    alpha.store(180, Ordering::SeqCst);
    window.invalidate();
    assert_eq!(
        window.alpha_at(width / 2, height / 2),
        Some(64),
        "invalidate must not repaint synchronously"
    );
    pump_messages();
    assert_eq!(window.alpha_at(width / 2, height / 2), Some(180));
}

struct RawHandler {
    seen: Arc<Mutex<Vec<(u32, usize, isize)>>>,
}

impl WindowHandler for RawHandler {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        let (width, height) = canvas.size_dips();
        canvas.fill_rect(Rect::from_xywh(0.0, 0.0, width, height), Color::WHITE);
    }

    fn raw_message(
        &mut self,
        _ctx: &WindowContext,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        self.seen.lock().unwrap().push((msg, wparam.0, lparam.0));
        if msg == WM_APP_PROBE && wparam.0 == 7 {
            Some(LRESULT(42))
        } else {
            None
        }
    }
}

#[test]
fn raw_message_hook_runs_before_default_handling() {
    let _guard = lock();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let window = LayeredWindow::new(
        WindowOptions::new("raw-test", 60, 60, 80.0, 80.0),
        RawHandler {
            seen: Arc::clone(&seen),
        },
    )
    .unwrap();

    // SAFETY: sends a private window message to this thread's own window.
    let handled = unsafe {
        SendMessageW(
            window.hwnd(),
            WM_APP_PROBE,
            Some(WPARAM(7)),
            Some(LPARAM(9)),
        )
    };
    assert_eq!(handled, LRESULT(42));
    // SAFETY: same window/message; the hook lets this one fall through.
    let forwarded = unsafe {
        SendMessageW(
            window.hwnd(),
            WM_APP_PROBE,
            Some(WPARAM(8)),
            Some(LPARAM(9)),
        )
    };
    assert_eq!(forwarded, LRESULT(0));

    let seen = seen.lock().unwrap();
    assert_eq!(
        seen.iter()
            .filter(|entry| **entry == (WM_APP_PROBE, 7, 9))
            .count(),
        1
    );
    assert_eq!(
        seen.iter()
            .filter(|entry| **entry == (WM_APP_PROBE, 8, 9))
            .count(),
        1
    );
}

#[derive(Debug, PartialEq)]
enum MouseEvent {
    Move(f32, f32),
    Leave,
    Down(MouseButton, f32, f32),
    Up(MouseButton, f32, f32),
    Wheel(i32, f32, f32),
    HWheel(i32, f32, f32),
}

struct MouseRecorder(Arc<Mutex<Vec<MouseEvent>>>);

impl WindowHandler for MouseRecorder {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        let (width, height) = canvas.size_dips();
        canvas.fill_rect(Rect::from_xywh(0.0, 0.0, width, height), Color::WHITE);
    }

    fn mouse_move(&mut self, _ctx: &WindowContext, x: f32, y: f32) {
        self.0.lock().unwrap().push(MouseEvent::Move(x, y));
    }

    fn mouse_leave(&mut self, _ctx: &WindowContext) {
        self.0.lock().unwrap().push(MouseEvent::Leave);
    }

    fn mouse_down(&mut self, _ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        self.0.lock().unwrap().push(MouseEvent::Down(button, x, y));
    }

    fn mouse_up(&mut self, _ctx: &WindowContext, button: MouseButton, x: f32, y: f32) {
        self.0.lock().unwrap().push(MouseEvent::Up(button, x, y));
    }

    fn mouse_wheel(&mut self, _ctx: &WindowContext, delta: i32, x: f32, y: f32) {
        self.0.lock().unwrap().push(MouseEvent::Wheel(delta, x, y));
    }

    fn mouse_hwheel(&mut self, _ctx: &WindowContext, delta: i32, x: f32, y: f32) {
        self.0.lock().unwrap().push(MouseEvent::HWheel(delta, x, y));
    }
}

#[test]
fn mouse_messages_are_dispatched_with_dip_coordinates() {
    let _guard = lock();
    let events = Arc::new(Mutex::new(Vec::new()));
    let window = LayeredWindow::new(
        WindowOptions::new("mouse-test", 180, 160, 160.0, 120.0),
        MouseRecorder(Arc::clone(&events)),
    )
    .unwrap();
    let hwnd = window.hwnd();
    let dpi = window.dpi();
    let scale = 96.0 / dpi as f32;
    let dips = |pixels: i32| pixels as f32 * scale;

    let mut origin = POINT::default();
    // SAFETY: `origin` is a valid out pointer for this live window.
    let _ = unsafe { ClientToScreen(hwnd, &mut origin) };
    let wheel_wparam = |delta: i32| WPARAM((((delta as u32) & 0xFFFF) << 16) as usize);
    let screen_xy = |x: i32, y: i32| pack_xy(origin.x + x, origin.y + y);

    // SAFETY: direct messages to this thread's own window with plain values
    // and a valid stack RECT for WM_DPICHANGED (not used here).
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(pack_xy(48, 24)));
        SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(pack_xy(10, 20)));
        SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(pack_xy(11, 21)));
        SendMessageW(hwnd, WM_RBUTTONDOWN, Some(WPARAM(2)), Some(pack_xy(12, 22)));
        SendMessageW(hwnd, WM_RBUTTONUP, Some(WPARAM(0)), Some(pack_xy(13, 23)));
        SendMessageW(
            hwnd,
            WM_MBUTTONDOWN,
            Some(WPARAM(0x10)),
            Some(pack_xy(14, 24)),
        );
        SendMessageW(hwnd, WM_MBUTTONUP, Some(WPARAM(0)), Some(pack_xy(15, 25)));
        SendMessageW(
            hwnd,
            WM_XBUTTONDOWN,
            Some(WPARAM(usize::from(XBUTTON1) << 16)),
            Some(pack_xy(16, 26)),
        );
        SendMessageW(
            hwnd,
            WM_XBUTTONDOWN,
            Some(WPARAM(usize::from(XBUTTON2) << 16)),
            Some(pack_xy(17, 27)),
        );
        SendMessageW(
            hwnd,
            WM_XBUTTONUP,
            Some(WPARAM(usize::from(XBUTTON2) << 16)),
            Some(pack_xy(18, 28)),
        );
        SendMessageW(
            hwnd,
            WM_MOUSEWHEEL,
            Some(wheel_wparam(120)),
            Some(screen_xy(30, 40)),
        );
        SendMessageW(
            hwnd,
            WM_MOUSEWHEEL,
            Some(wheel_wparam(-240)),
            Some(screen_xy(31, 41)),
        );
        SendMessageW(
            hwnd,
            WM_MOUSEHWHEEL,
            Some(wheel_wparam(-120)),
            Some(screen_xy(32, 42)),
        );
        SendMessageW(hwnd, WM_MOUSELEAVE, Some(WPARAM(0)), Some(LPARAM(0)));
    }

    use MouseButton::{Left, Middle, Right, X1, X2};
    use MouseEvent::{Down, HWheel, Leave, Move, Up, Wheel};
    let expected = vec![
        Move(dips(48), dips(24)),
        Down(Left, dips(10), dips(20)),
        Up(Left, dips(11), dips(21)),
        Down(Right, dips(12), dips(22)),
        Up(Right, dips(13), dips(23)),
        Down(Middle, dips(14), dips(24)),
        Up(Middle, dips(15), dips(25)),
        Down(X1, dips(16), dips(26)),
        Down(X2, dips(17), dips(27)),
        Up(X2, dips(18), dips(28)),
        Wheel(120, dips(30), dips(40)),
        Wheel(-240, dips(31), dips(41)),
        HWheel(-120, dips(32), dips(42)),
        Leave,
    ];
    assert_eq!(*events.lock().unwrap(), expected);
}

#[test]
fn mouse_move_arms_leave_tracking_and_leave_resets_it() {
    let _guard = lock();
    let events = Arc::new(Mutex::new(Vec::new()));
    let window = LayeredWindow::new(
        WindowOptions::new("track-test", 60, 60, 120.0, 80.0),
        MouseRecorder(Arc::clone(&events)),
    )
    .unwrap();
    window.show_no_activate();
    pump_messages();
    let hwnd = window.hwnd();

    assert!(!window.tracks_mouse_leave());
    // SAFETY: direct mouse messages to this thread's own visible window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(pack_xy(5, 5)));
    }
    assert!(
        window.tracks_mouse_leave(),
        "WM_MOUSEMOVE arms TrackMouseEvent(TME_LEAVE)"
    );
    // SAFETY: delivers the leave the track request would post.
    unsafe {
        SendMessageW(hwnd, WM_MOUSELEAVE, Some(WPARAM(0)), Some(LPARAM(0)));
    }
    assert!(!window.tracks_mouse_leave());
    // Drain any leave message the system posted itself because the cursor
    // was not over the test window.
    pump_messages();
    assert!(!window.tracks_mouse_leave());

    let events = events.lock().unwrap();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, MouseEvent::Move(..)))
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, MouseEvent::Leave))
    );
}

type DpiEvent = (u32, u32, f32, f32);

struct DpiRecorder {
    dpi_events: Arc<Mutex<Vec<DpiEvent>>>,
    size_events: Arc<Mutex<Vec<(f32, f32)>>>,
}

impl WindowHandler for DpiRecorder {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        canvas.fill_rect(
            Rect::from_xywh(20.0, 20.0, 100.0, 100.0),
            Color::from_rgba8(10, 200, 30, 255),
        );
    }

    fn dpi_changed(&mut self, ctx: &WindowContext, dpi: u32) {
        let (width, height) = ctx.size_dips();
        self.dpi_events
            .lock()
            .unwrap()
            .push((ctx.dpi(), dpi, width, height));
    }

    fn size_changed(&mut self, _ctx: &WindowContext, width: f32, height: f32) {
        self.size_events.lock().unwrap().push((width, height));
    }
}

#[test]
fn dpi_change_resizes_and_repaints_at_the_new_scale() {
    let _guard = lock();
    let x = 140;
    let y = 120;
    let dpi_events = Arc::new(Mutex::new(Vec::new()));
    let size_events = Arc::new(Mutex::new(Vec::new()));
    let window = LayeredWindow::new(
        WindowOptions::new("dpi-test", x, y, 200.0, 200.0),
        DpiRecorder {
            dpi_events: Arc::clone(&dpi_events),
            size_events: Arc::clone(&size_events),
        },
    )
    .unwrap();
    let old_dpi = window.dpi();
    let new_dpi = old_dpi * 2;
    assert!(new_dpi <= 0xFFFF);
    let new_width = dips_to_pixels(200.0, new_dpi);
    let new_height = dips_to_pixels(200.0, new_dpi);
    window.show_no_activate();
    pump_messages();

    let suggested = RECT {
        left: x,
        top: y,
        right: x + new_width as i32,
        bottom: y + new_height as i32,
    };
    // SAFETY: WM_DPICHANGED carries the new DPI in wParam and a pointer to
    // the suggested RECT in lParam; `suggested` outlives the SendMessageW.
    unsafe {
        SendMessageW(
            window.hwnd(),
            WM_DPICHANGED,
            Some(WPARAM(new_dpi as usize | ((new_dpi as usize) << 16))),
            Some(LPARAM(&suggested as *const RECT as isize)),
        );
    }

    assert_eq!(window.dpi(), new_dpi);
    assert_eq!(window.size_pixels(), (new_width, new_height));
    let (width_dips, height_dips) = window.size_dips();
    assert_close(width_dips, 200.0);
    assert_close(height_dips, 200.0);
    {
        let dpi_events = dpi_events.lock().unwrap();
        assert_eq!(dpi_events.len(), 1);
        let (ctx_dpi, new_dpi_seen, event_width, event_height) = dpi_events[0];
        assert_eq!(ctx_dpi, new_dpi);
        assert_eq!(new_dpi_seen, new_dpi);
        assert_close(event_width, 200.0);
        assert_close(event_height, 200.0);
    }
    let resize = size_events.lock().unwrap();
    assert!(
        resize.iter().any(|&(width, height)| {
            (width - 200.0).abs() < 0.01 && (height - 200.0).abs() < 0.01
        }),
        "WM_SIZE reports the new DIP size: {resize:?}"
    );
    drop(resize);

    pump_messages();
    let inside = dips_to_pixels(25.0, new_dpi);
    assert_eq!(window.pixel_bgra(inside, inside), Some([30, 200, 10, 255]));
    let outside = dips_to_pixels(5.0, new_dpi);
    assert_eq!(window.alpha_at(outside, outside), Some(0));
}

struct SizeRecorder(Arc<Mutex<Vec<(f32, f32)>>>);

impl WindowHandler for SizeRecorder {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        let (width, height) = canvas.size_dips();
        canvas.fill_rect(Rect::from_xywh(0.0, 0.0, width, height), Color::WHITE);
    }

    fn size_changed(&mut self, _ctx: &WindowContext, width: f32, height: f32) {
        self.0.lock().unwrap().push((width, height));
    }
}

#[test]
fn geometry_helpers_move_resize_show_and_hide() {
    let _guard = lock();
    let sizes = Arc::new(Mutex::new(Vec::new()));
    let window = LayeredWindow::new(
        WindowOptions::new("geometry-test", 120, 140, 100.0, 80.0),
        SizeRecorder(Arc::clone(&sizes)),
    )
    .unwrap();
    let dpi = window.dpi();
    let scale = 96.0 / dpi as f32;
    // SAFETY: asks about this live window.
    assert!(!unsafe { IsWindowVisible(window.hwnd()) }.as_bool());

    let initial = window_rect(window.hwnd());
    assert_eq!((initial.left, initial.top), (120, 140));
    let (width0, height0) = window.size_pixels();
    assert_eq!(
        (width0, height0),
        (dips_to_pixels(100.0, dpi), dips_to_pixels(80.0, dpi))
    );
    assert_eq!(
        (initial.right - initial.left, initial.bottom - initial.top),
        (width0 as i32, height0 as i32)
    );
    assert!(
        sizes.lock().unwrap().is_empty(),
        "creation resizes before the handler is ready"
    );

    window.set_position(300, 220).unwrap();
    let moved = window_rect(window.hwnd());
    assert_eq!((moved.left, moved.top), (300, 220));
    assert_eq!(
        (moved.right - moved.left, moved.bottom - moved.top),
        (width0 as i32, height0 as i32)
    );
    assert!(
        sizes.lock().unwrap().is_empty(),
        "moving does not report a size change"
    );

    window.set_size_dips(160.0, 90.0).unwrap();
    let width1 = dips_to_pixels(160.0, dpi);
    let height1 = dips_to_pixels(90.0, dpi);
    assert_eq!(window.size_pixels(), (width1, height1));
    {
        let sizes = sizes.lock().unwrap();
        assert_eq!(sizes.len(), 1);
        assert_close(sizes[0].0, width1 as f32 * scale);
        assert_close(sizes[0].1, height1 as f32 * scale);
    }
    let resized = window_rect(window.hwnd());
    assert_eq!((resized.left, resized.top), (300, 220));
    assert_eq!(
        (resized.right - resized.left, resized.bottom - resized.top),
        (width1 as i32, height1 as i32)
    );
    let (resized_w_dips, resized_h_dips) = window.size_dips();
    assert_close(resized_w_dips, width1 as f32 * scale);
    assert_close(resized_h_dips, height1 as f32 * scale);

    window.show_no_activate();
    // SAFETY: asks about this live window.
    assert!(unsafe { IsWindowVisible(window.hwnd()) }.as_bool());
    pump_messages();
    assert_eq!(window.alpha_at(width1 / 2, height1 / 2), Some(255));
    window.hide();
    // SAFETY: asks about this live window.
    assert!(!unsafe { IsWindowVisible(window.hwnd()) }.as_bool());
}

struct PaintedRect {
    rect: Rect,
    limit_x: Option<f32>,
}

impl WindowHandler for PaintedRect {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        canvas.fill_rect(self.rect, Color::WHITE);
    }

    fn hit_test(&self, x: f32, _y: f32) -> bool {
        match self.limit_x {
            Some(limit_x) => x < limit_x,
            None => true,
        }
    }
}

fn send_nchittest(hwnd: HWND, client_x: i32, client_y: i32) -> isize {
    let mut point = POINT {
        x: client_x,
        y: client_y,
    };
    // SAFETY: converts a client point of this live window to screen space.
    let _ = unsafe { ClientToScreen(hwnd, &mut point) };
    // SAFETY: direct message to this thread's own window with packed screen
    // coordinates in lParam.
    unsafe {
        SendMessageW(
            hwnd,
            WM_NCHITTEST,
            Some(WPARAM(0)),
            Some(pack_xy(point.x, point.y)),
        )
    }
    .0
}

fn painted_rect_window(title: &str, limit_x: Option<f32>) -> LayeredWindow {
    LayeredWindow::new(
        WindowOptions::new(title, 200, 180, 100.0, 100.0),
        PaintedRect {
            rect: Rect::from_xywh(10.0, 10.0, 80.0, 80.0),
            limit_x,
        },
    )
    .unwrap()
}

#[test]
fn hit_test_uses_the_painted_alpha() {
    let _guard = lock();
    let window = painted_rect_window("hit-alpha", None);
    let hwnd = window.hwnd();
    let dpi = window.dpi();
    let at = |dips: f32| dips_to_pixels(dips, dpi) as i32;

    assert_eq!(send_nchittest(hwnd, at(50.0), at(50.0)), HTCLIENT as isize);
    assert_eq!(
        send_nchittest(hwnd, at(5.0), at(5.0)),
        HTTRANSPARENT as isize
    );
    assert_eq!(
        send_nchittest(hwnd, at(95.0), at(50.0)),
        HTTRANSPARENT as isize
    );
    assert_eq!(send_nchittest(hwnd, -10, -10), HTTRANSPARENT as isize);
    assert_eq!(
        send_nchittest(hwnd, at(150.0), at(50.0)),
        HTTRANSPARENT as isize
    );
}

#[test]
fn hit_test_handler_override_only_applies_to_painted_pixels() {
    let _guard = lock();
    let window = painted_rect_window("hit-override", Some(50.0));
    let hwnd = window.hwnd();
    let dpi = window.dpi();
    let at = |dips: f32| dips_to_pixels(dips, dpi) as i32;

    // Painted and accepted by the override.
    assert_eq!(send_nchittest(hwnd, at(25.0), at(50.0)), HTCLIENT as isize);
    // Painted but rejected by the override.
    assert_eq!(
        send_nchittest(hwnd, at(75.0), at(50.0)),
        HTTRANSPARENT as isize
    );
    // Accepted by the override but fully transparent: alpha wins.
    assert_eq!(
        send_nchittest(hwnd, at(5.0), at(50.0)),
        HTTRANSPARENT as isize
    );
}

struct EmptyPainter;

impl WindowHandler for EmptyPainter {
    fn paint(&mut self, _canvas: &mut Canvas<'_>) {}
}

struct OpaqueBehind(Arc<AtomicUsize>);

impl WindowHandler for OpaqueBehind {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        let (width, height) = canvas.size_dips();
        canvas.fill_rect(
            Rect::from_xywh(0.0, 0.0, width, height),
            Color::from_rgba8(40, 120, 220, 255),
        );
    }

    fn mouse_down(&mut self, _ctx: &WindowContext, _button: MouseButton, _x: f32, _y: f32) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

struct TranslucentFront(Arc<AtomicUsize>);

impl WindowHandler for TranslucentFront {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        let (width, height) = canvas.size_dips();
        canvas.fill_rounded_rect(
            Rect::from_xywh(20.0, 20.0, width - 40.0, height - 40.0),
            16.0,
            Color::from_rgba8(200, 80, 40, 128),
        );
    }

    fn mouse_down(&mut self, _ctx: &WindowContext, _button: MouseButton, _x: f32, _y: f32) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

struct CursorRestore {
    saved: POINT,
}

impl CursorRestore {
    fn save() -> Option<Self> {
        let mut saved = POINT::default();
        // SAFETY: `saved` is a valid out pointer.
        unsafe { GetCursorPos(&mut saved) }.ok()?;
        Some(Self { saved })
    }
}

impl Drop for CursorRestore {
    fn drop(&mut self) {
        // SAFETY: restores the cursor position saved before the test.
        let _ = unsafe { SetCursorPos(self.saved.x, self.saved.y) };
    }
}

fn mouse_button_input(flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn click_at(x: i32, y: i32) {
    // SAFETY: moves the cursor to the screen point; the caller restores it.
    unsafe { SetCursorPos(x, y).unwrap() };
    std::thread::sleep(Duration::from_millis(60));
    pump_messages();
    let inputs = [
        mouse_button_input(MOUSEEVENTF_LEFTDOWN),
        mouse_button_input(MOUSEEVENTF_LEFTUP),
    ];
    // SAFETY: `inputs` is an array of two fully initialized INPUT structs
    // with the size passed to SendInput.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    assert_eq!(
        sent,
        inputs.len() as u32,
        "SendInput must inject both button events"
    );
    std::thread::sleep(Duration::from_millis(100));
    pump_messages();
}

#[test]
fn transparent_pixels_pass_clicks_to_the_window_behind() {
    let _guard = lock();
    let _cursor = CursorRestore::save().expect("cursor position is available");
    let screen_width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let screen_height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let x = 100;
    let y = 100;
    let behind_hits = Arc::new(AtomicUsize::new(0));
    let front_hits = Arc::new(AtomicUsize::new(0));
    // On this PC the first top-level window created on a fresh test thread
    // did not accept WS_EX_TOPMOST through SetWindowPos; a hidden anchor
    // created first makes both visible test windows behave normally.
    let _anchor = LayeredWindow::new(
        WindowOptions::new("topmost-anchor", 0, 0, 16.0, 16.0),
        EmptyPainter,
    )
    .unwrap();

    let mut options = WindowOptions::new("behind-test", x, y, 200.0, 200.0);
    options.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let behind = LayeredWindow::new(options, OpaqueBehind(Arc::clone(&behind_hits))).unwrap();
    options.title = "front-test";
    let front = LayeredWindow::new(options, TranslucentFront(Arc::clone(&front_hits))).unwrap();
    let behind_hwnd = behind.hwnd();
    let front_hwnd = front.hwnd();
    let (width_px, height_px) = front.size_pixels();
    assert_eq!(behind.size_pixels(), (width_px, height_px));
    assert!(
        screen_width > x + width_px as i32 && screen_height > y + height_px as i32,
        "test window must fit on screen ({screen_width}x{screen_height})"
    );

    behind.show_no_activate();
    front.show_no_activate();
    // SAFETY: pins both test windows above other windows so the OS hit test
    // can only choose between these two, then lets the queue settle.
    unsafe {
        SetWindowPos(
            behind_hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .unwrap();
        SetWindowPos(
            front_hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .unwrap();
    }
    pump_messages();

    let dpi = front.dpi();
    let corner_px = dips_to_pixels(3.0, dpi);
    assert_eq!(front.alpha_at(corner_px, corner_px), Some(0));
    let centre_px = (width_px / 2, height_px / 2);
    assert_eq!(front.alpha_at(centre_px.0, centre_px.1), Some(128));
    let corner = POINT {
        x: x + corner_px as i32,
        y: y + corner_px as i32,
    };
    let centre = POINT {
        x: x + centre_px.0 as i32,
        y: y + centre_px.1 as i32,
    };
    // SAFETY: asks the window manager which topmost window owns each point.
    assert_eq!(
        unsafe { WindowFromPoint(corner) },
        behind_hwnd,
        "a transparent pixel must hit the window behind"
    );
    assert_eq!(
        unsafe { WindowFromPoint(centre) },
        front_hwnd,
        "a painted pixel must hit the front window"
    );

    let front_before = front_hits.load(Ordering::SeqCst);
    let behind_before = behind_hits.load(Ordering::SeqCst);
    click_at(corner.x, corner.y);
    assert_eq!(
        front_hits.load(Ordering::SeqCst),
        front_before,
        "the front window must not receive clicks on transparent pixels"
    );
    assert_eq!(
        behind_hits.load(Ordering::SeqCst),
        behind_before + 1,
        "the window behind must receive a click on the transparent pixel"
    );

    // Keep the front window on top before clicking its painted area.
    // SAFETY: re-raises the test's front window without activating it.
    unsafe {
        SetWindowPos(
            front_hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .unwrap();
    }
    pump_messages();
    // SAFETY: asks which window owns the painted centre pixel.
    assert_eq!(unsafe { WindowFromPoint(centre) }, front_hwnd);
    let front_before = front_hits.load(Ordering::SeqCst);
    let behind_before = behind_hits.load(Ordering::SeqCst);
    click_at(centre.x, centre.y);
    assert_eq!(
        front_hits.load(Ordering::SeqCst),
        front_before + 1,
        "the front window must receive a click on its painted pixel"
    );
    assert_eq!(
        behind_hits.load(Ordering::SeqCst),
        behind_before,
        "the window behind must not receive clicks on painted pixels"
    );
}

/// Calls back into its own window from inside handler callbacks, the way a
/// tile drag (SetWindowPos), a native menu loop (nested WM_PAINT) or a popup
/// closing itself (DestroyWindow) will.
struct ReentrantHandler {
    paints: Arc<AtomicUsize>,
    callback_finished: Arc<AtomicUsize>,
    dropped_after_callback: Arc<AtomicUsize>,
}

impl WindowHandler for ReentrantHandler {
    fn paint(&mut self, canvas: &mut Canvas<'_>) {
        self.paints.fetch_add(1, Ordering::SeqCst);
        let (width, height) = canvas.size_dips();
        canvas.fill_rect(
            Rect::from_xywh(0.0, 0.0, width, height),
            Color::from_rgba8(255, 255, 255, 1),
        );
    }

    fn mouse_down(&mut self, ctx: &WindowContext, button: MouseButton, _x: f32, _y: f32) {
        let hwnd = ctx.hwnd();
        match button {
            MouseButton::Left => {
                // SAFETY: live window; sends WM_WINDOWPOSCHANGING/WM_SIZE back
                // into this window while its state is borrowed.
                let _ = unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        150,
                        90,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    )
                };
            }
            MouseButton::Middle => {
                // SAFETY: a synchronous WM_PAINT re-enters this window.
                unsafe { SendMessageW(hwnd, WM_PAINT, None, None) };
            }
            MouseButton::Right => {
                // SAFETY: destroys this live window from inside its own
                // callback; WM_NCDESTROY must defer freeing the state.
                let _ = unsafe { DestroyWindow(hwnd) };
            }
            _ => {}
        }
        self.callback_finished.fetch_add(1, Ordering::SeqCst);
    }
}

impl Drop for ReentrantHandler {
    fn drop(&mut self) {
        let finished = self.callback_finished.load(Ordering::SeqCst);
        self.dropped_after_callback
            .store(finished, Ordering::SeqCst);
    }
}

#[test]
fn reentrant_messages_from_handler_callbacks_are_safe() {
    let _guard = lock();
    let paints = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let dropped_after = Arc::new(AtomicUsize::new(usize::MAX));
    let mut options = WindowOptions::new("reentrant-test", 60, 60, 40.0, 30.0);
    options.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let window = LayeredWindow::new(
        options,
        ReentrantHandler {
            paints: paints.clone(),
            callback_finished: finished.clone(),
            dropped_after_callback: dropped_after.clone(),
        },
    )
    .unwrap();
    let hwnd = window.hwnd();

    // Resize from inside a callback: the nested WM_SIZE cannot reach the
    // state, so the next paint brings the surface to the client size.
    // SAFETY: synchronous message to the live window on this thread.
    unsafe { SendMessageW(hwnd, WM_LBUTTONDOWN, None, Some(pack_xy(1, 1))) };
    window.redraw_now().unwrap();
    assert_eq!(window.size_pixels(), (150, 90));
    assert_eq!(window.alpha_at(149, 89), Some(1));

    // A WM_PAINT sent while the state is borrowed is replayed afterwards
    // (hidden or offscreen windows get no WM_PAINT; alpha 1 keeps it unseen).
    window.show_no_activate();
    pump_messages();
    let before = paints.load(Ordering::SeqCst);
    // SAFETY: as above.
    unsafe { SendMessageW(hwnd, WM_MBUTTONDOWN, None, Some(pack_xy(1, 1))) };
    assert_eq!(
        paints.load(Ordering::SeqCst),
        before,
        "nested paint deferred"
    );
    pump_messages();
    assert_eq!(
        paints.load(Ordering::SeqCst),
        before + 1,
        "deferred paint ran"
    );

    // Destroying the window from inside its own callback frees the state
    // (and drops the handler) only after the callback has returned.
    // SAFETY: as above.
    unsafe { SendMessageW(hwnd, WM_RBUTTONDOWN, None, Some(pack_xy(1, 1))) };
    // SAFETY: IsWindow only inspects the handle.
    assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
    assert_eq!(finished.load(Ordering::SeqCst), 3);
    assert_eq!(dropped_after.load(Ordering::SeqCst), 3);
    assert_eq!(window.size_pixels(), (0, 0), "state is gone");
    drop(window);
}

static FILTER_POS_CHANGING: AtomicUsize = AtomicUsize::new(0);

fn counting_filter(_hwnd: HWND, msg: u32, _wparam: WPARAM, _lparam: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_WINDOWPOSCHANGING => {
            FILTER_POS_CHANGING.fetch_add(1, Ordering::SeqCst);
            None
        }
        WM_APP_PROBE => Some(LRESULT(7)),
        _ => None,
    }
}

#[test]
fn message_filter_runs_first_and_sees_reentrant_messages() {
    let _guard = lock();
    let mut options = WindowOptions::new("filter-test", 20_000, 20_000, 40.0, 30.0);
    options.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    options.message_filter = Some(counting_filter);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let window = LayeredWindow::new(
        options,
        RawHandler {
            seen: Arc::clone(&seen),
        },
    )
    .unwrap();
    let hwnd = window.hwnd();

    // The filter answers before the handler's raw hook is consulted.
    // SAFETY: synchronous message to the live window on this thread.
    let result = unsafe { SendMessageW(hwnd, WM_APP_PROBE, None, None) };
    assert_eq!(result, LRESULT(7));
    assert!(
        !seen
            .lock()
            .unwrap()
            .iter()
            .any(|entry| entry.0 == WM_APP_PROBE)
    );

    // A move made while the state is borrowed still reaches the filter.
    FILTER_POS_CHANGING.store(0, Ordering::SeqCst);
    let reentrant = ReentrantHandler {
        paints: Arc::new(AtomicUsize::new(0)),
        callback_finished: Arc::new(AtomicUsize::new(0)),
        dropped_after_callback: Arc::new(AtomicUsize::new(0)),
    };
    let mut options = WindowOptions::new("filter-reentrant", 20_000, 20_000, 40.0, 30.0);
    options.ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    options.message_filter = Some(counting_filter);
    let second = LayeredWindow::new(options, reentrant).unwrap();
    let before = FILTER_POS_CHANGING.load(Ordering::SeqCst);
    // SAFETY: as above.
    unsafe { SendMessageW(second.hwnd(), WM_LBUTTONDOWN, None, Some(pack_xy(1, 1))) };
    assert!(FILTER_POS_CHANGING.load(Ordering::SeqCst) > before);
    drop(second);
    drop(window);
}
