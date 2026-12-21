//! Single-instance enforcement via a named mutex, a local named pipe server
//! for secondary-launch commands (`SHOW_SETTINGS`), and a named exit event for
//! clean installer/external shutdown.
//!
//! Ports `src/GlassFolders.App/Services/SingleInstance.cs` using the build
//! identity names from [`gf_core::identity`] so dev builds stay completely
//! isolated from an installed copy of GlassFolders.

use std::ffi::c_void;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use gf_core::identity::{EXIT_EVENT_NAME, IPC_PIPE_NAME, SINGLE_INSTANCE_MUTEX_NAME};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED, FILE_SHARE_MODE, FlushFileBuffers,
    OPEN_EXISTING, PIPE_ACCESS_INBOUND, ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, ReleaseMutex, SetEvent,
    WaitForMultipleObjects,
};
use windows::core::{PCWSTR, Result};

/// Command sent from a secondary launch to bring up the primary's Settings window.
pub const CMD_SHOW_SETTINGS: &str = "SHOW_SETTINGS";

/// Kernel object names for a [`SingleInstanceGuard`] instance.
#[derive(Clone, Copy, Debug)]
pub struct SingleInstanceNames<'a> {
    pub mutex_name: &'a str,
    pub exit_event_name: &'a str,
    pub pipe_name: &'a str,
}

impl SingleInstanceNames<'static> {
    /// Names for the active build identity (`RustDev` by default, or C#-shared
    /// names when compiled with `--features final-identity`).
    pub const fn current_identity() -> Self {
        Self {
            mutex_name: SINGLE_INSTANCE_MUTEX_NAME,
            exit_event_name: EXIT_EVENT_NAME,
            pipe_name: IPC_PIPE_NAME,
        }
    }
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Raw handle wrapper that is `Send` for passing dedicated OS event handles to
/// our worker threads (closed only after joining the threads in `Drop`).
#[derive(Clone, Copy)]
struct SendHandle(usize);

impl SendHandle {
    fn from_handle(h: HANDLE) -> Self {
        Self(h.0 as usize)
    }

    fn as_handle(self) -> HANDLE {
        HANDLE(self.0 as *mut c_void)
    }
}

/// Owns the single-instance mutex, exit event watcher thread, and named pipe
/// server thread. Dropping stops both threads cleanly and releases the mutex.
pub struct SingleInstanceGuard {
    mutex: HANDLE,
    exit_event: HANDLE,
    stop_event: HANDLE,
    exit_thread: Option<JoinHandle<()>>,
    pipe_thread: Option<JoinHandle<()>>,
}

impl SingleInstanceGuard {
    /// Attempts to claim single-instance ownership.
    ///
    /// - Returns `Ok(Some(guard))` if this process is the primary instance.
    /// - Returns `Ok(None)` if another primary instance already holds the mutex.
    pub fn acquire(
        names: SingleInstanceNames<'_>,
        on_command: impl Fn(String) + Send + Sync + 'static,
        on_exit: impl Fn() + Send + Sync + 'static,
    ) -> Result<Option<Self>> {
        let mutex_w = wide_null(names.mutex_name);
        // SAFETY: `mutex_w` is null-terminated; creates or opens the named mutex.
        let mutex = unsafe { CreateMutexW(None, true, PCWSTR(mutex_w.as_ptr())) }?;
        // SAFETY: reads thread-local error immediately after `CreateMutexW`.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            // SAFETY: mutex already owned by primary instance; close our duplicate handle.
            let _ = unsafe { CloseHandle(mutex) };
            return Ok(None);
        }

        let exit_w = wide_null(names.exit_event_name);
        // SAFETY: `exit_w` is null-terminated; auto-reset initially unsignalled event.
        let exit_event = match unsafe { CreateEventW(None, false, false, PCWSTR(exit_w.as_ptr())) }
        {
            Ok(h) => h,
            Err(err) => {
                // SAFETY: releases and closes the mutex we acquired above.
                unsafe {
                    let _ = ReleaseMutex(mutex);
                    let _ = CloseHandle(mutex);
                }
                return Err(err);
            }
        };

        // SAFETY: unnamed manual-reset stop event used to wake worker threads cleanly on Drop.
        let stop_event = match unsafe { CreateEventW(None, true, false, PCWSTR::null()) } {
            Ok(h) => h,
            Err(err) => {
                // SAFETY: cleans up handles acquired above.
                unsafe {
                    let _ = CloseHandle(exit_event);
                    let _ = ReleaseMutex(mutex);
                    let _ = CloseHandle(mutex);
                }
                return Err(err);
            }
        };

        let exit_h = SendHandle::from_handle(exit_event);
        let stop_h_exit = SendHandle::from_handle(stop_event);
        let on_exit = Arc::new(on_exit);
        let exit_thread = thread::Builder::new()
            .name("gf-exit-watch".to_owned())
            .spawn(move || {
                let handles = [exit_h.as_handle(), stop_h_exit.as_handle()];
                // Keeps listening after the first signal, so a second one also counts.
                // SAFETY: both handles remain open until `Drop` joins this thread.
                while unsafe { WaitForMultipleObjects(&handles, false, INFINITE) } == WAIT_OBJECT_0
                {
                    on_exit();
                }
            })
            .ok();

        let pipe_name = names.pipe_name.to_owned();
        let stop_h_pipe = SendHandle::from_handle(stop_event);
        let on_command = Arc::new(on_command);
        let pipe_thread = thread::Builder::new()
            .name("gf-ipc-pipe".to_owned())
            .spawn(move || {
                run_pipe_server(&pipe_name, stop_h_pipe.as_handle(), &*on_command);
            })
            .ok();

        Ok(Some(Self {
            mutex,
            exit_event,
            stop_event,
            exit_thread,
            pipe_thread,
        }))
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        // SAFETY: signals both worker threads to exit immediately.
        let _ = unsafe { SetEvent(self.stop_event) };
        if let Some(t) = self.exit_thread.take() {
            let _ = t.join();
        }
        if let Some(t) = self.pipe_thread.take() {
            let _ = t.join();
        }
        // SAFETY: worker threads have exited; release mutex and close all kernel handles.
        unsafe {
            let _ = CloseHandle(self.stop_event);
            let _ = CloseHandle(self.exit_event);
            let _ = ReleaseMutex(self.mutex);
            let _ = CloseHandle(self.mutex);
        }
    }
}

fn run_pipe_server(
    pipe_name: &str,
    stop_event: HANDLE,
    on_command: &(dyn Fn(String) + Send + Sync),
) {
    let pipe_w = wide_null(pipe_name);
    // SAFETY: manual-reset event reused for overlapped pipe I/O on this worker thread.
    let Ok(io_event) = (unsafe { CreateEventW(None, true, false, PCWSTR::null()) }) else {
        return;
    };

    loop {
        // SAFETY: `pipe_w` is null-terminated; creates one inbound overlapped byte pipe instance.
        let pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(pipe_w.as_ptr()),
                PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                0,
                512,
                0,
                None,
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            break;
        }

        let mut ov = OVERLAPPED {
            hEvent: io_event,
            ..Default::default()
        };
        // SAFETY: `pipe` is valid and `ov` lives through the wait/cancel below.
        let connected = match unsafe { ConnectNamedPipe(pipe, Some(&mut ov)) } {
            Ok(()) => true,
            Err(err) if err.code() == ERROR_PIPE_CONNECTED.to_hresult() => true,
            Err(err) if err.code() == ERROR_IO_PENDING.to_hresult() => {
                let handles = [io_event, stop_event];
                // SAFETY: both event handles are live.
                let wait = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                if wait == WAIT_OBJECT_0 {
                    let mut transferred = 0u32;
                    // SAFETY: overlapped connect completed; retrieves status.
                    unsafe { GetOverlappedResult(pipe, &ov, &mut transferred, false) }.is_ok()
                } else {
                    // SAFETY: cancels pending overlapped connect before closing `pipe`.
                    let _ = unsafe { CancelIoEx(pipe, Some(&ov)) };
                    let mut transferred = 0u32;
                    let _ = unsafe { GetOverlappedResult(pipe, &ov, &mut transferred, true) };
                    // SAFETY: closes the pipe handle before exiting loop.
                    let _ = unsafe { CloseHandle(pipe) };
                    break;
                }
            }
            Err(_) => false,
        };

        if connected {
            if let Some(cmd) = read_command_line(pipe, io_event, stop_event)
                && !cmd.is_empty()
            {
                on_command(cmd);
            }
            // SAFETY: disconnects client before closing this pipe instance.
            let _ = unsafe { DisconnectNamedPipe(pipe) };
        }
        // SAFETY: closes the completed pipe instance.
        let _ = unsafe { CloseHandle(pipe) };

        // Check whether stop was signalled while handling the connection.
        let handles = [stop_event];
        // SAFETY: zero-timeout poll of `stop_event`.
        if unsafe { WaitForMultipleObjects(&handles, false, 0) } == WAIT_OBJECT_0 {
            break;
        }
    }

    // SAFETY: closes the thread-private overlapped I/O event.
    let _ = unsafe { CloseHandle(io_event) };
}

fn read_command_line(pipe: HANDLE, io_event: HANDLE, stop_event: HANDLE) -> Option<String> {
    let mut buf = [0u8; 512];
    let mut ov = OVERLAPPED {
        hEvent: io_event,
        ..Default::default()
    };
    let mut read_bytes = 0u32;
    // SAFETY: `buf` and `ov` stay alive until the overlapped read finishes or cancels.
    let ok = match unsafe { ReadFile(pipe, Some(&mut buf), Some(&mut read_bytes), Some(&mut ov)) } {
        Ok(()) => true,
        Err(err) if err.code() == ERROR_IO_PENDING.to_hresult() => {
            let handles = [io_event, stop_event];
            // SAFETY: both handles are live.
            let wait = unsafe { WaitForMultipleObjects(&handles, false, 2000) };
            if wait == WAIT_OBJECT_0 {
                // SAFETY: retrieves the byte count of the completed overlapped read.
                unsafe { GetOverlappedResult(pipe, &ov, &mut read_bytes, false) }.is_ok()
            } else {
                // SAFETY: cancels the pending read before `buf` drops.
                let _ = unsafe { CancelIoEx(pipe, Some(&ov)) };
                let _ = unsafe { GetOverlappedResult(pipe, &ov, &mut read_bytes, true) };
                false
            }
        }
        Err(_) => false,
    };
    if !ok || read_bytes == 0 {
        return None;
    }
    let slice = &buf[..(read_bytes as usize).min(buf.len())];
    let text = String::from_utf8_lossy(slice);
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

/// Sends a single-line command (e.g. [`CMD_SHOW_SETTINGS`]) to the primary
/// instance's named pipe.
pub fn send_command(pipe_name: &str, command: &str, timeout_ms: u32) -> bool {
    let pipe_w = wide_null(pipe_name);
    let handle = loop {
        // SAFETY: `pipe_w` is null-terminated; opens the existing server pipe for writing.
        match unsafe {
            CreateFileW(
                PCWSTR(pipe_w.as_ptr()),
                GENERIC_WRITE.0,
                FILE_SHARE_MODE(0),
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        } {
            Ok(h) if h != INVALID_HANDLE_VALUE => break h,
            Err(err) if err.code() == ERROR_PIPE_BUSY.to_hresult() => {
                // SAFETY: waits for a pipe instance to become available.
                if !unsafe { WaitNamedPipeW(PCWSTR(pipe_w.as_ptr()), timeout_ms) }.as_bool() {
                    return false;
                }
            }
            _ => return false,
        }
    };

    let payload = format!("{command}\n");
    let mut written = 0u32;
    // SAFETY: `handle` is an open writable pipe handle and `payload` is live.
    let ok = unsafe { WriteFile(handle, Some(payload.as_bytes()), Some(&mut written), None) }
        .is_ok()
        && written as usize == payload.len();
    // SAFETY: flushes and closes the client pipe handle.
    unsafe {
        let _ = FlushFileBuffers(handle);
        let _ = CloseHandle(handle);
    }
    ok
}

/// Signals the running instance's named exit event so it saves and shuts down cleanly.
pub fn signal_exit(exit_event_name: &str) -> bool {
    let exit_w = wide_null(exit_event_name);
    // SAFETY: `exit_w` is null-terminated; opens the named event with modify permission only.
    let Ok(handle) = (unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(exit_w.as_ptr())) })
    else {
        return false;
    };
    // SAFETY: `handle` is a valid event handle opened with `EVENT_MODIFY_STATE`.
    let ok = unsafe { SetEvent(handle) }.is_ok();
    // SAFETY: closes the temporary handle.
    let _ = unsafe { CloseHandle(handle) };
    ok
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    static NEXT_TEST_ID: AtomicU32 = AtomicU32::new(1);

    fn unique_names() -> (String, String, String) {
        let pid = std::process::id();
        let n = NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed);
        (
            format!("Local\\GlassFolders.Test.{pid}.{n}.Mutex"),
            format!("Local\\GlassFolders.Test.{pid}.{n}.Exit"),
            format!(r"\\.\pipe\GlassFolders.Test.{pid}.{n}.Pipe"),
        )
    }

    #[test]
    fn mutex_blocks_second_instance_pipe_delivers_command_and_exit_event_fires() {
        let (mutex_name, exit_event_name, pipe_name) = unique_names();
        let names = SingleInstanceNames {
            mutex_name: &mutex_name,
            exit_event_name: &exit_event_name,
            pipe_name: &pipe_name,
        };

        let (cmd_tx, cmd_rx) = mpsc::channel();
        let exit_fired = Arc::new(AtomicBool::new(false));
        let exit_flag = Arc::clone(&exit_fired);

        let guard = SingleInstanceGuard::acquire(
            names,
            move |cmd| {
                let _ = cmd_tx.send(cmd);
            },
            move || {
                exit_flag.store(true, Ordering::SeqCst);
            },
        )
        .unwrap()
        .expect("first instance must acquire mutex");

        // Second acquire with the same mutex name must report already running (`None`).
        let second = SingleInstanceGuard::acquire(names, |_| {}, || {}).unwrap();
        assert!(second.is_none());

        // Give the server thread a brief moment to create its pipe instance.
        let mut sent = false;
        for _ in 0..20 {
            if send_command(&pipe_name, CMD_SHOW_SETTINGS, 200) {
                sent = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(sent, "secondary launch must connect to pipe server");
        let received = cmd_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("primary must receive SHOW_SETTINGS");
        assert_eq!(received, CMD_SHOW_SETTINGS);

        // Every signal wakes the exit-watch thread, not only the first one.
        for _ in 0..2 {
            assert!(signal_exit(&exit_event_name));
            let mut observed = false;
            for _ in 0..40 {
                if exit_fired.swap(false, Ordering::SeqCst) {
                    observed = true;
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
            assert!(observed, "exit callback must fire when exit event is set");
        }

        // Dropping releases the mutex so a fresh instance can acquire it again.
        drop(guard);
        let reacquired = SingleInstanceGuard::acquire(names, |_| {}, || {})
            .unwrap()
            .expect("mutex must be reusable after drop");
        drop(reacquired);
    }
}
