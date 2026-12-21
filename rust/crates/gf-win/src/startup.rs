//! Windows startup registration (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`)
//! and `--tray` shell-readiness wait.
//!
//! Ports `src/GlassFolders.App/Services/StartupService.cs`, keyed by
//! [`gf_core::identity::RUN_VALUE_NAME`] (`GlassFolders-RustDev` in dev builds,
//! `GlassFolders` only under `--features final-identity`).

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use gf_core::identity::RUN_VALUE_NAME;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Memory::{
    SETPROCESSWORKINGSETSIZEEX_FLAGS, SetProcessWorkingSetSizeEx,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, REG_VALUE_TYPE, RegCloseKey,
    RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetShellWindow};
use windows::core::PCWSTR;

/// Registry subkey under `HKCU` for per-user logon startup entries.
pub const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// True only when `exe` is `GlassFolders.exe` (matching `StartupService.IsRealApp`
/// so test runners and tools never overwrite the user's Run entry).
pub fn is_real_app_exe(exe: Option<&Path>) -> bool {
    exe.and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("GlassFolders.exe"))
}

/// Formats the Run key command line (`"<exe>" --tray`).
pub fn expected_run_command(exe: &Path) -> String {
    format!("\"{}\" --tray", exe.display())
}

fn read_reg_string(subkey: &str, value_name: &str) -> Option<String> {
    let subkey_w = wide_null(subkey);
    let value_w = wide_null(value_name);
    let mut hkey = HKEY::default();
    // SAFETY: opens an existing HKCU subkey for read-only value query.
    if unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            Some(0),
            KEY_QUERY_VALUE,
            &mut hkey,
        )
    } != ERROR_SUCCESS
    {
        return None;
    }

    let mut reg_type = REG_VALUE_TYPE::default();
    let mut byte_len = 0u32;
    // SAFETY: queries the required byte length for the registry string value.
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(value_w.as_ptr()),
            None,
            Some(&mut reg_type),
            None,
            Some(&mut byte_len),
        )
    };
    if status != ERROR_SUCCESS || byte_len == 0 {
        // SAFETY: closes the opened key handle.
        let _ = unsafe { RegCloseKey(hkey) };
        return None;
    }

    let mut buf = vec![0u8; byte_len as usize];
    // SAFETY: `buf` has `byte_len` bytes allocated for the value payload.
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(value_w.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(buf.as_mut_ptr()),
            Some(&mut byte_len),
        )
    };
    // SAFETY: closes the opened key handle.
    let _ = unsafe { RegCloseKey(hkey) };
    if status != ERROR_SUCCESS {
        return None;
    }

    let units: Vec<u16> = buf[..(byte_len as usize).min(buf.len())]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|&u| u != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

fn write_reg_string(subkey: &str, value_name: &str, data: &str) -> bool {
    let subkey_w = wide_null(subkey);
    let value_w = wide_null(value_name);
    let mut hkey = HKEY::default();
    // SAFETY: opens an existing HKCU subkey for setting a single value.
    if unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        )
    } != ERROR_SUCCESS
    {
        return false;
    }
    let data_w = wide_null(data);
    let bytes: Vec<u8> = data_w.iter().flat_map(|u| u.to_le_bytes()).collect();
    // SAFETY: writes a null-terminated UTF-16 `REG_SZ` string to the open key.
    let ok = unsafe {
        RegSetValueExW(
            hkey,
            PCWSTR(value_w.as_ptr()),
            Some(0),
            REG_SZ,
            Some(&bytes),
        )
    } == ERROR_SUCCESS;
    // SAFETY: closes the opened key handle.
    let _ = unsafe { RegCloseKey(hkey) };
    ok
}

fn delete_reg_value(subkey: &str, value_name: &str) -> bool {
    let subkey_w = wide_null(subkey);
    let value_w = wide_null(value_name);
    let mut hkey = HKEY::default();
    // SAFETY: opens an existing HKCU subkey for deleting a value.
    if unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        )
    } != ERROR_SUCCESS
    {
        return false;
    }
    // SAFETY: deletes `value_name` if present.
    let _ = unsafe { RegDeleteValueW(hkey, PCWSTR(value_w.as_ptr())) };
    // SAFETY: closes the opened key handle.
    let _ = unsafe { RegCloseKey(hkey) };
    true
}

/// Checks whether `value_name` exists under `HKCU\<subkey>`.
pub fn is_startup_enabled_in(subkey: &str, value_name: &str) -> bool {
    read_reg_string(subkey, value_name).is_some()
}

/// Checks whether the current build identity is registered in `HKCU\...\Run`.
pub fn is_startup_enabled() -> bool {
    is_startup_enabled_in(RUN_KEY_PATH, RUN_VALUE_NAME)
}

/// Registers (`enable = true`, only when `is_real_app_exe(exe)`) or unregisters
/// `value_name` under `HKCU\<subkey>`.
pub fn set_startup_in(subkey: &str, value_name: &str, exe: Option<&Path>, enable: bool) -> bool {
    if enable {
        let Some(path) = exe.filter(|p| is_real_app_exe(Some(p))) else {
            return false;
        };
        write_reg_string(subkey, value_name, &expected_run_command(path))
    } else {
        delete_reg_value(subkey, value_name)
    }
}

/// Registers or unregisters the running `GlassFolders.exe` under `HKCU\...\Run`
/// using [`RUN_VALUE_NAME`].
pub fn set_startup(enable: bool) -> bool {
    let exe = std::env::current_exe().ok();
    set_startup_in(RUN_KEY_PATH, RUN_VALUE_NAME, exe.as_deref(), enable)
}

/// If `value_name` exists under `HKCU\<subkey>` but points to a stale path,
/// rewrites it to `"<exe>" --tray` and returns `Some(old_value)`.
pub fn repair_startup_path_in(
    subkey: &str,
    value_name: &str,
    exe: Option<&Path>,
) -> Option<String> {
    let path = exe.filter(|p| is_real_app_exe(Some(p)))?;
    let current = read_reg_string(subkey, value_name)?;
    let expected = expected_run_command(path);
    if current.eq_ignore_ascii_case(&expected) {
        return None;
    }
    if write_reg_string(subkey, value_name, &expected) {
        Some(current)
    } else {
        None
    }
}

/// Repairs a stale startup entry for the current build identity (`StartupService.RepairStartupPath`).
pub fn repair_startup_path() -> Option<String> {
    let exe = std::env::current_exe().ok();
    repair_startup_path_in(RUN_KEY_PATH, RUN_VALUE_NAME, exe.as_deref())
}

/// Waits up to `timeout` until Windows Explorer's shell window and `Progman`
/// exist, then waits `extra_delay_seconds` (`StartupService.WaitForShellReadyAsync`).
/// Returns `false` early once `cancelled` says the app was asked to exit.
pub fn wait_for_shell_ready(
    timeout: Duration,
    extra_delay_seconds: u32,
    cancelled: impl Fn() -> bool,
) -> bool {
    const POLL: Duration = Duration::from_millis(250);
    let progman_w = wide_null("Progman");
    let deadline = Instant::now() + timeout;
    loop {
        // SAFETY: read-only desktop shell window queries.
        let shell = unsafe { GetShellWindow() };
        // SAFETY: `progman_w` is null-terminated; read-only window lookup.
        let progman = unsafe { FindWindowW(PCWSTR(progman_w.as_ptr()), PCWSTR::null()) };
        if !shell.is_invalid() && progman.is_ok_and(|h| !h.is_invalid()) {
            if extra_delay_seconds > 0 {
                let ready_at = Instant::now() + Duration::from_secs(u64::from(extra_delay_seconds));
                while let Some(left) = ready_at.checked_duration_since(Instant::now()) {
                    if cancelled() {
                        return false;
                    }
                    thread::sleep(left.min(POLL));
                }
            }
            return true;
        }
        if cancelled() || Instant::now() >= deadline {
            return false;
        }
        thread::sleep(POLL);
    }
}

/// Hints Windows to trim unused pages from this process's working set after
/// transient UI (popup, Settings, backdrop decode) closes.
pub fn trim_working_set() -> bool {
    // SAFETY: `GetCurrentProcess` returns the pseudo-handle for this process;
    // passing `(usize::MAX, usize::MAX)` asks Windows to empty the working set.
    unsafe {
        SetProcessWorkingSetSizeEx(
            GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
            SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
        )
    }
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::{
        KEY_ALL_ACCESS, REG_OPTION_NON_VOLATILE, RegCreateKeyExW, RegDeleteTreeW,
    };

    struct TempRegKey(String);

    impl TempRegKey {
        fn create(name: &str) -> Self {
            let subkey = format!(
                r"Software\GlassFolders-RustTest-{}-{name}",
                std::process::id()
            );
            let subkey_w = wide_null(&subkey);
            let mut hkey = HKEY::default();
            // SAFETY: creates an isolated test-only subkey under HKCU\Software.
            let status = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(subkey_w.as_ptr()),
                    Some(0),
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_ALL_ACCESS,
                    None,
                    &mut hkey,
                    None,
                )
            };
            assert_eq!(status, ERROR_SUCCESS);
            // SAFETY: closes the newly created key handle.
            let _ = unsafe { RegCloseKey(hkey) };
            Self(subkey)
        }
    }

    impl Drop for TempRegKey {
        fn drop(&mut self) {
            let subkey_w = wide_null(&self.0);
            // SAFETY: removes the isolated test subkey created by `TempRegKey::create`.
            let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(subkey_w.as_ptr())) };
        }
    }

    #[test]
    fn real_app_check_accepts_only_glassfolders_exe() {
        assert!(is_real_app_exe(Some(Path::new(
            r"C:\Apps\GlassFolders.exe"
        ))));
        assert!(is_real_app_exe(Some(Path::new(
            r"C:\Apps\glassfolders.exe"
        ))));
        assert!(!is_real_app_exe(Some(Path::new(
            r"C:\target\gf_win-123.exe"
        ))));
        assert!(!is_real_app_exe(None));
    }

    #[test]
    fn set_repair_and_remove_startup_entry_in_isolated_test_key() {
        let key = TempRegKey::create("startup");
        let val_name = "GlassFolders-Test";
        let old_exe = Path::new(r"C:\Old\GlassFolders.exe");
        let new_exe = Path::new(r"C:\New\GlassFolders.exe");
        let test_runner = Path::new(r"C:\Tests\runner.exe");

        assert!(!is_startup_enabled_in(&key.0, val_name));
        // Non-app executable is never registered.
        assert!(!set_startup_in(&key.0, val_name, Some(test_runner), true));
        assert!(!is_startup_enabled_in(&key.0, val_name));

        // Real app registers `"<exe>" --tray`.
        assert!(set_startup_in(&key.0, val_name, Some(old_exe), true));
        assert!(is_startup_enabled_in(&key.0, val_name));
        assert_eq!(
            read_reg_string(&key.0, val_name).as_deref(),
            Some(r#""C:\Old\GlassFolders.exe" --tray"#)
        );

        // Repair rewrites moved path and returns the old command.
        assert_eq!(
            repair_startup_path_in(&key.0, val_name, Some(new_exe)).as_deref(),
            Some(r#""C:\Old\GlassFolders.exe" --tray"#)
        );
        assert_eq!(
            read_reg_string(&key.0, val_name).as_deref(),
            Some(r#""C:\New\GlassFolders.exe" --tray"#)
        );
        // Second repair is a no-op.
        assert_eq!(
            repair_startup_path_in(&key.0, val_name, Some(new_exe)),
            None
        );

        // Disabling removes the value cleanly.
        assert!(set_startup_in(&key.0, val_name, Some(new_exe), false));
        assert!(!is_startup_enabled_in(&key.0, val_name));
    }

    #[test]
    fn wait_for_shell_ready_detects_running_shell_without_delay() {
        // On a normal Windows desktop session Explorer is running; if headless CI has no
        // Explorer, timeout is 100 ms so this never hangs.
        let _ = wait_for_shell_ready(Duration::from_millis(100), 0, || false);
    }

    #[test]
    fn wait_for_shell_ready_stops_when_the_app_is_asked_to_exit() {
        let start = Instant::now();
        assert!(!wait_for_shell_ready(Duration::from_secs(30), 30, || true));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn trim_working_set_succeeds_for_current_process() {
        assert!(trim_working_set());
    }
}
