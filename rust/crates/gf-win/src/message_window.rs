//! The single hidden message window and the UI thread's message loop.
//!
//! Worker threads post their results to this window with `PostMessageW`
//! (section 4.1 of the plan); closing it (`WM_CLOSE`) destroys the window and
//! ends the loop with exit code 0. A console Ctrl+C or Ctrl+Break asks the
//! same window to close so the process exits the same clean way.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::mem::size_of;
use std::sync::atomic::{AtomicPtr, Ordering};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HCURSOR, HICON,
    IsWindow, KillTimer, MSG, PM_REMOVE, PeekMessageW, PostMessageW, PostQuitMessage,
    RegisterClassExW, SendMessageW, SetTimer, TranslateMessage, UnregisterClassW, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CLOSE, WM_DESTROY, WM_NULL, WM_TIMER, WM_USER, WNDCLASS_STYLES, WNDCLASSEXW,
};
use windows::core::{BOOL, PCWSTR, Result, w};

/// Window class name of the app's hidden message window.
pub const MESSAGE_WINDOW_CLASS: PCWSTR = w!("GlassFolders.HiddenWindow");
/// Window title (never shown) of the hidden message window.
pub const MESSAGE_WINDOW_TITLE: PCWSTR = w!("GlassFolders");

/// The hidden top-level window that owns the UI thread's message queue.
pub struct MessageWindow {
    hwnd: HWND,
    instance: HINSTANCE,
}

impl MessageWindow {
    /// Registers the window class and creates the hidden top-level window.
    pub fn create() -> Result<Self> {
        // SAFETY: asking for the current executable's module needs no pointers.
        let module = unsafe { GetModuleHandleW(None) }?;
        let instance = HINSTANCE(module.0);
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: WNDCLASS_STYLES::default(),
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: HICON::default(),
            hCursor: HCURSOR::default(),
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: MESSAGE_WINDOW_CLASS,
            hIconSm: HICON::default(),
        };
        // SAFETY: `class` is a fully initialised WNDCLASSEXW that outlives the call.
        let atom = unsafe { RegisterClassExW(&class) };
        if atom == 0 {
            return Err(windows::core::Error::from_thread());
        }

        // SAFETY: the class was just registered for `instance`; strings and
        // parent/menu pointers are valid or null and the window is not shown.
        let created = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                MESSAGE_WINDOW_CLASS,
                MESSAGE_WINDOW_TITLE,
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )
        };
        match created {
            Ok(hwnd) => Ok(Self { hwnd, instance }),
            Err(error) => {
                // SAFETY: nothing uses the class any more, so remove the registration made above.
                let _ = unsafe { UnregisterClassW(MESSAGE_WINDOW_CLASS, Some(instance)) };
                Err(error)
            }
        }
    }

    /// The native window handle, for posts from worker threads and event hooks.
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }
}

impl Drop for MessageWindow {
    fn drop(&mut self) {
        // SAFETY: `hwnd` is the window created by `create` and owned by this value.
        let _ = unsafe { DestroyWindow(self.hwnd) };
        // SAFETY: the class was registered from `instance` in `create` and no window uses it now.
        let _ = unsafe { UnregisterClassW(MESSAGE_WINDOW_CLASS, Some(self.instance)) };
    }
}

thread_local! {
    /// The window whose app messages [`run_message_loop_with`] routes (null when none).
    static ROUTED_TARGET: Cell<*mut core::ffi::c_void> = const { Cell::new(std::ptr::null_mut()) };
    /// App messages and timers that a nested message loop delivered to the
    /// window procedure, in arrival order.
    static DEFERRED: RefCell<VecDeque<(u32, WPARAM, LPARAM)>> =
        const { RefCell::new(VecDeque::new()) };
}

/// Whether `msg` is handled by the `on_app_message` callback of
/// [`run_message_loop_with`] instead of a window procedure.
fn is_app_message(msg: u32) -> bool {
    // WM_USER and up are this window's own messages too: the tray icon uses one.
    (WM_USER..=0xBFFF).contains(&msg) || msg == WM_TIMER
}

/// Keeps an app message that reached the window procedure, so
/// [`run_message_loop_with`] handles it: one dispatched by a nested loop (a
/// menu, a dialog, a Windows file picker) once that loop ends, and one sent
/// instead of posted (Explorer does this for the tray icon) right away.
/// Repeats of the same timer are kept only once.
fn defer_app_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) {
    DEFERRED.with_borrow_mut(|queue| {
        let repeated = msg == WM_TIMER && queue.iter().any(|q| q.0 == msg && q.1 == wparam);
        if !repeated {
            queue.push_back((msg, wparam, lparam));
        }
    });
    // A sent message does not end the wait in `GetMessageW`; this does.
    let _ = post_message(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
}

/// Clears the routing target when the outer loop ends, even by unwinding.
struct RoutingGuard;

impl Drop for RoutingGuard {
    fn drop(&mut self) {
        ROUTED_TARGET.set(std::ptr::null_mut());
        DEFERRED.with_borrow_mut(VecDeque::clear);
    }
}

/// Runs the UI thread's message loop until `WM_QUIT` and returns its exit code.
pub fn run_message_loop() -> i32 {
    run_message_loop_with(HWND::default(), |_, _, _| {})
}

/// Runs the UI thread's message loop until `WM_QUIT`, routing posted `WM_APP..`
/// messages and timers addressed to `dispatch_target` to `on_app_message`
/// outside any window procedure.
///
/// `on_app_message` may itself run a nested message loop (a menu or dialog).
/// App messages arriving meanwhile are kept and handled when it returns.
pub fn run_message_loop_with(
    dispatch_target: HWND,
    mut on_app_message: impl FnMut(u32, WPARAM, LPARAM),
) -> i32 {
    ROUTED_TARGET.set(dispatch_target.0);
    let _routing = RoutingGuard;
    let mut message = MSG::default();
    loop {
        // The window is gone once it was asked to close, so what is still
        // waiting must not open anything new; `WM_QUIT` is next in the queue.
        while is_routed_window_alive(dispatch_target) {
            let Some((msg, wparam, lparam)) = DEFERRED.with_borrow_mut(VecDeque::pop_front) else {
                break;
            };
            on_app_message(msg, wparam, lparam);
        }
        // SAFETY: `message` is a valid MSG buffer; zero filters retrieve every message.
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if result.0 == 0 {
            return message.wParam.0 as i32;
        }
        if result.0 == -1 {
            return -1;
        }
        if !dispatch_target.0.is_null()
            && message.hwnd == dispatch_target
            && is_app_message(message.message)
        {
            on_app_message(message.message, message.wParam, message.lParam);
            continue;
        }
        // SAFETY: GetMessageW returned a message, so it is safe to translate and dispatch it.
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn is_routed_window_alive(target: HWND) -> bool {
    // SAFETY: IsWindow only queries whether the handle still names a window.
    !target.0.is_null() && unsafe { IsWindow(Some(target)) }.as_bool()
}

/// Posts a message asynchronously to `hwnd`'s message queue (safe to call from
/// any thread, including worker threads and window-procedure callbacks).
pub fn post_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Result<()> {
    // SAFETY: PostMessageW enqueues the message without blocking or retaining pointers.
    unsafe { PostMessageW(Some(hwnd), msg, wparam, lparam) }
}

/// Arms or resets a Win32 timer on `hwnd` delivering `WM_TIMER` with `id`.
pub fn set_timer(hwnd: HWND, id: usize, delay_ms: u32) {
    // SAFETY: `hwnd` is live on this UI thread; NULL proc posts `WM_TIMER`.
    let _ = unsafe { SetTimer(Some(hwnd), id, delay_ms.max(1), None) };
}

/// Cancels a Win32 timer previously armed on `hwnd`.
pub fn kill_timer(hwnd: HWND, id: usize) {
    // SAFETY: `hwnd` is live; safe even if no timer with `id` is active.
    let _ = unsafe { KillTimer(Some(hwnd), id) };
}

/// Drains the messages currently queued for the calling thread, dispatching
/// each one synchronously.
pub fn pump_pending_messages() {
    let mut message = MSG::default();
    // SAFETY: `message` is a valid MSG buffer; PM_REMOVE drains this thread's
    // queue and each returned message is dispatched immediately on this thread.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Sends a message synchronously to `hwnd` on the calling thread.
///
/// Callers passing a pointer in `lparam` must keep the pointee valid for the
/// duration of the call.
pub fn send_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: SendMessageW only delivers the values to the window procedure.
    unsafe { SendMessageW(hwnd, msg, Some(wparam), Some(lparam)) }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DESTROY {
        // SAFETY: PostQuitMessage only posts WM_QUIT to the calling thread's queue.
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    // Only a nested loop dispatches these here: the outer loop routes them itself.
    if is_app_message(msg) && ROUTED_TARGET.get() == hwnd.0 {
        defer_app_message(hwnd, msg, wparam, lparam);
        return LRESULT(0);
    }
    // SAFETY: unhandled messages are forwarded unchanged to the default window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

static CONSOLE_TARGET: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());

/// Console Ctrl+C / Ctrl+Break handler that asks the hidden window to close
/// (`WM_CLOSE`), so the message loop ends with exit code 0. Removed on drop.
pub struct ConsoleCloseHandler {
    _private: (),
}

impl ConsoleCloseHandler {
    /// Installs the process-wide console handler; `target` is the hidden
    /// message window it posts `WM_CLOSE` to.
    pub fn install(target: HWND) -> Result<Self> {
        CONSOLE_TARGET.store(target.0, Ordering::SeqCst);
        // SAFETY: the handler is a valid `extern "system"` function and `add` is true.
        if let Err(error) = unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), true) } {
            CONSOLE_TARGET.store(std::ptr::null_mut(), Ordering::SeqCst);
            return Err(error);
        }
        Ok(Self { _private: () })
    }
}

impl Drop for ConsoleCloseHandler {
    fn drop(&mut self) {
        // SAFETY: removes the handler function registered in `install`.
        let _ = unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), false) };
        CONSOLE_TARGET.store(std::ptr::null_mut(), Ordering::SeqCst);
    }
}

unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> BOOL {
    if !matches!(ctrl_type, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
        return BOOL::from(false);
    }
    let target = CONSOLE_TARGET.load(Ordering::SeqCst);
    if target.is_null() {
        return BOOL::from(false);
    }
    // SAFETY: `target` was stored from a live HWND by `install`; PostMessageW
    // is callable from the system's handler thread and only posts WM_CLOSE.
    let posted =
        unsafe { PostMessageW(Some(HWND(target)), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok();
    BOOL::from(posted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use windows::Win32::UI::WindowsAndMessaging::WM_APP;

    /// The window class is process-wide, so the tests that create the hidden
    /// window must not overlap.
    static WINDOW_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn hidden_window_quits_the_loop_with_zero_on_wm_close() {
        let _lock = WINDOW_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let window = MessageWindow::create().expect("create hidden message window");
        assert!(!window.hwnd().is_invalid());
        // SAFETY: the window exists until `window` is dropped, and the message is posted from this thread.
        unsafe {
            PostMessageW(Some(window.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0))
                .expect("post WM_CLOSE");
        }
        assert_eq!(run_message_loop(), 0);
    }

    #[test]
    fn app_messages_during_a_nested_loop_are_handled_after_it() {
        let _lock = WINDOW_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let window = MessageWindow::create().expect("create hidden message window");
        let hwnd = window.hwnd();
        let post = |msg, value| post_message(hwnd, msg, WPARAM(value), LPARAM(0)).unwrap();
        post(WM_APP + 1, 0);
        let mut seen = Vec::new();
        let code = run_message_loop_with(hwnd, |msg, wparam, _| {
            seen.push((msg, wparam.0));
            if msg == WM_APP + 1 {
                // A menu or dialog pumping its own messages.
                post(WM_APP + 2, 7);
                post(WM_TIMER, 5);
                post(WM_TIMER, 5);
                post(WM_APP + 3, 8);
                pump_pending_messages();
            }
            if msg == WM_APP + 3 {
                post(WM_CLOSE, 0);
            }
        });
        assert_eq!(code, 0);
        assert_eq!(
            seen,
            [
                (WM_APP + 1, 0),
                (WM_APP + 2, 7),
                (WM_TIMER, 5),
                (WM_APP + 3, 8)
            ]
        );
    }

    #[test]
    fn tray_style_messages_arrive_whether_posted_or_sent_by_another_thread() {
        use windows::Win32::UI::WindowsAndMessaging::SendNotifyMessageW;
        let _lock = WINDOW_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let window = MessageWindow::create().expect("create hidden message window");
        let hwnd = window.hwnd();
        let raw = hwnd.0 as usize;
        post_message(hwnd, WM_USER + 100, WPARAM(1), LPARAM(0)).unwrap();
        let sender = std::thread::spawn(move || {
            let target = HWND(raw as *mut core::ffi::c_void);
            std::thread::sleep(std::time::Duration::from_millis(100));
            // SAFETY: a plain message to a window that lives until this thread is joined.
            unsafe { SendNotifyMessageW(target, WM_USER + 100, WPARAM(2), LPARAM(0)) }.unwrap();
            // Ends the loop even if the message above was lost or left waiting.
            std::thread::sleep(std::time::Duration::from_millis(500));
            let _ = post_message(target, WM_CLOSE, WPARAM(0), LPARAM(0));
        });
        let started = std::time::Instant::now();
        let mut seen = Vec::new();
        run_message_loop_with(hwnd, |msg, wparam, _| {
            seen.push((msg, wparam.0, started.elapsed().as_millis() < 500));
        });
        sender.join().unwrap();
        assert_eq!(seen, [(WM_USER + 100, 1, true), (WM_USER + 100, 2, true)]);
    }

    #[test]
    fn closing_during_a_nested_loop_drops_waiting_messages() {
        let _lock = WINDOW_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let window = MessageWindow::create().expect("create hidden message window");
        let hwnd = window.hwnd();
        let post = |msg| post_message(hwnd, msg, WPARAM(0), LPARAM(0)).unwrap();
        post(WM_APP + 1);
        let mut seen = Vec::new();
        let code = run_message_loop_with(hwnd, |msg, _, _| {
            seen.push(msg);
            post(WM_APP + 2);
            post(WM_CLOSE);
            // A nested loop that, like the menus, puts WM_QUIT back when it ends.
            let mut message = MSG::default();
            // SAFETY: `message` is a valid MSG buffer on this thread.
            while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
                // SAFETY: dispatches the message just retrieved on this thread.
                unsafe { DispatchMessageW(&message) };
            }
            // SAFETY: only posts WM_QUIT to this thread's queue.
            unsafe { PostQuitMessage(0) };
        });
        assert_eq!(code, 0);
        assert_eq!(seen, [WM_APP + 1]);
    }

    #[test]
    fn console_ctrl_c_and_break_close_the_hidden_window() {
        for event in [CTRL_C_EVENT, CTRL_BREAK_EVENT] {
            let _lock = WINDOW_TEST_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let window = MessageWindow::create().expect("create hidden message window");
            let handler = ConsoleCloseHandler::install(window.hwnd()).expect("install handler");
            // SAFETY: calls the handler exactly as the system would for a
            // console control event while its target window is alive.
            let handled = unsafe { console_ctrl_handler(event) };
            assert_ne!(handled, BOOL::from(false), "event {event} was not handled");
            assert_eq!(run_message_loop(), 0);
            drop(handler);
            drop(window);
        }
    }
}
