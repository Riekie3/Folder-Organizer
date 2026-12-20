//! Event-driven Windows shell, session, power, and display watcher.
//!
//! Ports `src/GlassFolders.App/Desktop/ShellWatcher.cs`:
//! - `TaskbarCreated` broadcast when Explorer creates or restarts the shell.
//! - `SetWinEventHook(EVENT_OBJECT_DESTROY)` scoped to Explorer's process to
//!   detect `Progman` destruction immediately with zero polling.
//! - `WM_WTSSESSION_CHANGE` (`WTS_SESSION_UNLOCK`) via `WTSRegisterSessionNotification`.
//! - `WM_POWERBROADCAST` (`PBT_APMRESUMEAUTOMATIC` / `PBT_APMRESUMESUSPEND`).
//! - `WM_DISPLAYCHANGE`, `WM_DPICHANGED`, and `WM_SETTINGCHANGE`.
//!
//! Uses a hidden top-level (`WS_POPUP | WS_EX_TOOLWINDOW`) window because
//! Windows does not deliver broadcasts to message-only (`HWND_MESSAGE`) windows.

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::size_of;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, EVENT_OBJECT_DESTROY,
    GWLP_USERDATA, GetWindowLongPtrW, GetWindowThreadProcessId, HCURSOR, HICON, OBJID_WINDOW,
    PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, RegisterClassExW, RegisterWindowMessageW,
    SetWindowLongPtrW, UnregisterClassW, WINEVENT_OUTOFCONTEXT, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_NCCREATE, WM_NCDESTROY, WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_WTSSESSION_CHANGE,
    WNDCLASS_STYLES, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP, WTS_SESSION_UNLOCK,
};
use windows::core::{Error, PCWSTR, Result, w};

use crate::capture;

/// Events delivered by [`ShellWatcher`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellEvent {
    /// Watched `Progman` window was destroyed (`EVENT_OBJECT_DESTROY`).
    ShellLost,
    /// `TaskbarCreated` broadcast received from Explorer.
    ShellReady,
    /// Session unlocked (`WTS_SESSION_UNLOCK`) or system resumed from sleep.
    SystemResumed,
    /// Display topology or resolution changed (`WM_DISPLAYCHANGE`).
    DisplayChanged,
    /// Display DPI changed (`WM_DPICHANGED`).
    DpiChanged,
    /// System setting changed (`WM_SETTINGCHANGE`, optional area name e.g. `"ImmersiveColorSet"`).
    SettingChanged(Option<String>),
}

struct HookEntry {
    watched_hwnd: HWND,
    notify_hwnd: HWND,
}

thread_local! {
    static ACTIVE_HOOKS: RefCell<HashMap<isize, HookEntry>> = RefCell::new(HashMap::new());
}

type EventCallback = Box<dyn FnMut(ShellEvent)>;

struct WatcherState {
    taskbar_created: u32,
    on_event: RefCell<EventCallback>,
}

static NEXT_WATCHER_CLASS: AtomicU32 = AtomicU32::new(0);

/// Returns the owning process ID for `hwnd` (`Win32.ProcessId`), or `0` on failure.
pub fn process_id(hwnd: HWND) -> u32 {
    if hwnd.0.is_null() {
        return 0;
    }
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid stack out pointer.
    let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// Hidden top-level window listening for shell, session, power, and display events.
/// Must be created, used, and dropped on the UI thread.
pub struct ShellWatcher {
    hwnd: HWND,
    class_name: Vec<u16>,
    instance: HINSTANCE,
    taskbar_created: u32,
    session_registered: bool,
    hook: Option<HWINEVENTHOOK>,
}

impl ShellWatcher {
    /// Creates the hidden top-level watcher window and registers for WTS session
    /// notifications and `TaskbarCreated`.
    pub fn new(on_event: impl FnMut(ShellEvent) + 'static) -> Result<Self> {
        // SAFETY: static wide string; returns a system-wide message ID.
        let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        // SAFETY: queries current executable HMODULE without pointers.
        let module = unsafe { GetModuleHandleW(None) }?;
        let instance = HINSTANCE(module.0);

        let id = NEXT_WATCHER_CLASS.fetch_add(1, Ordering::Relaxed);
        let class_name: Vec<u16> = format!("GlassFolders.ShellWatcher.{id}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        let wnd_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: WNDCLASS_STYLES::default(),
            lpfnWndProc: Some(watcher_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: HICON::default(),
            hCursor: HCURSOR::default(),
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hIconSm: HICON::default(),
        };
        // SAFETY: `wnd_class` and `class_name` are live for RegisterClassExW.
        if unsafe { RegisterClassExW(&wnd_class) } == 0 {
            return Err(Error::from_thread());
        }

        let state = Box::new(WatcherState {
            taskbar_created,
            on_event: RefCell::new(Box::new(on_event)),
        });
        let state_ptr = Box::into_raw(state);

        // SAFETY: hidden top-level WS_POPUP + WS_EX_TOOLWINDOW; `state_ptr` is
        // adopted in WM_NCCREATE and freed in WM_NCDESTROY (or below on error).
        let hwnd = match unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                PCWSTR(class_name.as_ptr()),
                w!("GlassFolders.ShellWatcher"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                Some(state_ptr as *const _),
            )
        } {
            Ok(hwnd) => hwnd,
            Err(err) => {
                // SAFETY: CreateWindowExW failed before WM_NCCREATE adoption or
                // after WM_NCDESTROY cleared GWLP_USERDATA; check via pointer.
                drop(unsafe { Box::from_raw(state_ptr) });
                // SAFETY: cleans up the class we just registered.
                let _ = unsafe { UnregisterClassW(PCWSTR(class_name.as_ptr()), Some(instance)) };
                return Err(err);
            }
        };

        // SAFETY: `hwnd` is live; NOTIFY_FOR_THIS_SESSION watches only this user session.
        let session_registered =
            unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }.is_ok();

        Ok(Self {
            hwnd,
            class_name,
            instance,
            taskbar_created,
            session_registered,
            hook: None,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn taskbar_created_msg(&self) -> u32 {
        self.taskbar_created
    }

    /// Starts watching `progman` for destruction via an out-of-context WinEvent
    /// hook scoped to `progman`'s owning process. Call again after every reattach.
    pub fn watch(&mut self, progman: HWND) {
        self.unhook();
        let pid = process_id(progman);
        if pid == 0 {
            return;
        }
        // SAFETY: WINEVENT_OUTOFCONTEXT requires hmod = None and invokes
        // `win_event_proc` synchronously on this thread's message loop.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_DESTROY,
                EVENT_OBJECT_DESTROY,
                None,
                Some(win_event_proc),
                pid,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if !hook.is_invalid() {
            ACTIVE_HOOKS.with(|map| {
                map.borrow_mut().insert(
                    hook.0 as isize,
                    HookEntry {
                        watched_hwnd: progman,
                        notify_hwnd: self.hwnd,
                    },
                );
            });
            self.hook = Some(hook);
        }
    }

    fn unhook(&mut self) {
        if let Some(hook) = self.hook.take() {
            ACTIVE_HOOKS.with(|map| {
                map.borrow_mut().remove(&(hook.0 as isize));
            });
            // SAFETY: `hook` was returned by SetWinEventHook on this thread.
            let _ = unsafe { UnhookWinEvent(hook) };
        }
    }
}

impl Drop for ShellWatcher {
    fn drop(&mut self) {
        self.unhook();
        if self.session_registered && !self.hwnd.0.is_null() {
            // SAFETY: matches WTSRegisterSessionNotification in `new`.
            let _ = unsafe { WTSUnRegisterSessionNotification(self.hwnd) };
            self.session_registered = false;
        }
        if !self.hwnd.0.is_null() {
            // SAFETY: destroys our watcher window; WM_NCDESTROY frees WatcherState.
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
        // SAFETY: unregisters our private class after destroying its sole window.
        let _ = unsafe { UnregisterClassW(PCWSTR(self.class_name.as_ptr()), Some(self.instance)) };
    }
}

unsafe extern "system" fn win_event_proc(
    hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if event != EVENT_OBJECT_DESTROY || id_object != OBJID_WINDOW.0 || id_child != 0 {
        return;
    }
    let notify = ACTIVE_HOOKS.with(|map| {
        let mut map = map.borrow_mut();
        if let Some(entry) = map.get_mut(&(hook.0 as isize))
            && entry.watched_hwnd == hwnd
        {
            entry.watched_hwnd = HWND::default();
            return Some(entry.notify_hwnd);
        }
        None
    });
    if let Some(target) = notify {
        emit_event(target, ShellEvent::ShellLost);
    }
}

fn emit_event(hwnd: HWND, event: ShellEvent) {
    // SAFETY: GWLP_USERDATA holds our WatcherState pointer until WM_NCDESTROY.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WatcherState };
    if ptr.is_null() {
        return;
    }
    // SAFETY: shared reference to live WatcherState; RefCell guards re-entrancy.
    let state = unsafe { &*ptr };
    if let Ok(mut cb) = state.on_event.try_borrow_mut() {
        cb(event);
    }
}

unsafe extern "system" fn watcher_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: lParam points to CREATESTRUCTW whose lpCreateParams is WatcherState.
        let create = unsafe { &*(lparam.0 as usize as *const CREATESTRUCTW) };
        // SAFETY: default non-client creation.
        let res = unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        if res.0 != 0 {
            // SAFETY: store WatcherState pointer for the window's lifetime.
            let _ =
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
        }
        return res;
    }
    if msg == WM_NCDESTROY {
        // SAFETY: read and clear GWLP_USERDATA before freeing WatcherState.
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WatcherState };
        if !ptr.is_null() {
            // SAFETY: clear before freeing so no subsequent call touches it.
            let _ = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            // SAFETY: pointer came from Box::into_raw in ShellWatcher::new.
            drop(unsafe { Box::from_raw(ptr) });
        }
        // SAFETY: default non-client destroy.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: read live WatcherState pointer to check the dynamic TaskbarCreated ID.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WatcherState };
    let taskbar_created = if ptr.is_null() {
        0
    } else {
        // SAFETY: WatcherState lives until WM_NCDESTROY.
        unsafe { (*ptr).taskbar_created }
    };

    if taskbar_created != 0 && msg == taskbar_created {
        emit_event(hwnd, ShellEvent::ShellReady);
        return LRESULT(0);
    }
    match msg {
        WM_WTSSESSION_CHANGE => {
            if wparam.0 as u32 == WTS_SESSION_UNLOCK {
                emit_event(hwnd, ShellEvent::SystemResumed);
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            let power = wparam.0 as u32;
            if power == PBT_APMRESUMEAUTOMATIC || power == PBT_APMRESUMESUSPEND {
                emit_event(hwnd, ShellEvent::SystemResumed);
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            emit_event(hwnd, ShellEvent::DisplayChanged);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            emit_event(hwnd, ShellEvent::DpiChanged);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            // SAFETY: called synchronously during WM_SETTINGCHANGE with Windows' lParam.
            let area = unsafe { capture::setting_change_name(lparam) };
            emit_event(hwnd, ShellEvent::SettingChanged(area));
            LRESULT(0)
        }
        _ => {
            // SAFETY: default handling for all other messages.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, SendMessageW, TranslateMessage,
    };

    use super::*;

    fn pump_messages() {
        let mut msg = MSG::default();
        // SAFETY: drains this thread's queued messages.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    #[test]
    fn dispatches_taskbar_created_session_unlock_power_resume_and_system_messages() {
        let events = Rc::new(RefCell::new(Vec::<ShellEvent>::new()));
        let log = events.clone();
        let watcher = ShellWatcher::new(move |ev| log.borrow_mut().push(ev)).unwrap();
        let hwnd = watcher.hwnd();
        let tb = watcher.taskbar_created_msg();
        assert_ne!(tb, 0);

        let area: Vec<u16> = "ImmersiveColorSet\0".encode_utf16().collect();
        // SAFETY: synchronous messages sent to our live watcher window on this thread.
        unsafe {
            SendMessageW(hwnd, tb, None, None);
            SendMessageW(
                hwnd,
                WM_WTSSESSION_CHANGE,
                Some(WPARAM(WTS_SESSION_UNLOCK as usize)),
                None,
            );
            SendMessageW(
                hwnd,
                WM_POWERBROADCAST,
                Some(WPARAM(PBT_APMRESUMESUSPEND as usize)),
                None,
            );
            SendMessageW(hwnd, WM_DISPLAYCHANGE, None, None);
            SendMessageW(hwnd, WM_DPICHANGED, None, None);
            SendMessageW(
                hwnd,
                WM_SETTINGCHANGE,
                None,
                Some(LPARAM(area.as_ptr() as isize)),
            );
        }

        assert_eq!(
            *events.borrow(),
            vec![
                ShellEvent::ShellReady,
                ShellEvent::SystemResumed,
                ShellEvent::SystemResumed,
                ShellEvent::DisplayChanged,
                ShellEvent::DpiChanged,
                ShellEvent::SettingChanged(Some("ImmersiveColorSet".to_owned())),
            ]
        );
    }

    #[test]
    fn winevent_hook_detects_watched_window_destruction_as_shell_lost() {
        let events = Rc::new(RefCell::new(Vec::<ShellEvent>::new()));
        let log = events.clone();
        let mut watcher = ShellWatcher::new(move |ev| log.borrow_mut().push(ev)).unwrap();

        // Create a stand-in popup window in this process to exercise SetWinEventHook.
        // SAFETY: predefined STATIC class; positioned off-screen and destroyed right below.
        let dummy = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("gf-shellwatcher-dummy"),
                WS_POPUP,
                -30_000,
                -30_000,
                8,
                8,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        assert_eq!(process_id(dummy), std::process::id());

        watcher.watch(dummy);
        // SAFETY: destroys the stand-in window, triggering EVENT_OBJECT_DESTROY.
        let _ = unsafe { DestroyWindow(dummy) };
        for _ in 0..10 {
            pump_messages();
            if !events.borrow().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        assert_eq!(*events.borrow(), vec![ShellEvent::ShellLost]);
    }
}
