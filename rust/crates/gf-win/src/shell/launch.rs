//! Win32 `ShellExecuteExW` implementation of [`gf_core::launch::Launcher`].
//!
//! Ports the execution half of `Native/Shell/ShellLauncher.cs` (the decision
//! logic lives in `gf_core::launch`).

use std::mem::size_of;
use std::path::Path;
use std::ptr;

use gf_core::launch::{
    LaunchRequest, Launcher, launch_item, open_item_location, resolve_location_candidate,
};
use gf_core::model::FolderItem;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    ILFree, SEE_MASK_FLAG_NO_UI, SEE_MASK_UNICODE, SHELLEXECUTEINFOW, SHOpenFolderAndSelectItems,
    SHParseDisplayName, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

/// Launches items and opens locations through Windows Shell (`ShellExecuteExW`).
#[derive(Clone, Copy, Debug, Default)]
pub struct ShellLauncher;

impl ShellLauncher {
    /// Launches `item` using the C# decision order (`.lnk`/`.url` shortcut
    /// preferred when present, `shell:AppsFolder\<AUMID>` for Store apps, URL,
    /// or regular executable/file/folder).
    pub fn launch_item(item: &FolderItem) -> bool {
        launch_item(&mut Self, item)
    }

    /// Opens `item`'s folder or selects its file in Explorer using
    /// `SHOpenFolderAndSelectItems` (reusing an existing Explorer window when
    /// open and falling back to `explorer.exe /select` if Shell COM fails).
    pub fn open_location(item: &FolderItem) -> bool {
        let Some(candidate) = resolve_location_candidate(item) else {
            return false;
        };
        let path = Path::new(&candidate);
        if path.is_dir() {
            return open_item_location(&mut Self, item);
        }
        if path.is_file()
            && let Some(pidl) = parse_display_name_pidl(&candidate)
        {
            // SAFETY: with `apidl = None` (cidl = 0), `SHOpenFolderAndSelectItems`
            // opens the parent folder and selects the single item identified by `pidl`.
            if unsafe { SHOpenFolderAndSelectItems(pidl.as_ptr(), None, 0) }.is_ok() {
                return true;
            }
        }
        open_item_location(&mut Self, item)
    }
}

impl Launcher for ShellLauncher {
    fn launch(&mut self, request: &LaunchRequest) -> bool {
        if request.file_name.trim().is_empty() {
            return false;
        }
        let file = wide_null(&request.file_name);
        let params = request.arguments.as_deref().map(wide_null);
        let dir = request.working_directory.as_deref().map(wide_null);

        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_UNICODE,
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: params
                .as_ref()
                .map_or(PCWSTR::null(), |buf| PCWSTR(buf.as_ptr())),
            lpDirectory: dir
                .as_ref()
                .map_or(PCWSTR::null(), |buf| PCWSTR(buf.as_ptr())),
            nShow: SW_SHOWNORMAL.0,
            ..SHELLEXECUTEINFOW::default()
        };

        // SAFETY: `info.cbSize` is set and all wide-string buffers live until
        // after `ShellExecuteExW` returns.
        unsafe { ShellExecuteExW(&mut info) }.is_ok()
    }
}

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

struct PidlGuard(*mut ITEMIDLIST);

impl PidlGuard {
    fn as_ptr(&self) -> *const ITEMIDLIST {
        self.0 as *const ITEMIDLIST
    }
}

impl Drop for PidlGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by `SHParseDisplayName`.
            unsafe { ILFree(Some(self.0 as *const ITEMIDLIST)) };
        }
    }
}

fn parse_display_name_pidl(path: &str) -> Option<PidlGuard> {
    if path.is_empty() {
        return None;
    }
    let wide = wide_null(path);
    let mut pidl: *mut ITEMIDLIST = ptr::null_mut();
    // SAFETY: `wide` is null-terminated; `pidl` receives a newly allocated ITEMIDLIST
    // owned and freed by `PidlGuard`.
    unsafe { SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None) }.ok()?;
    if pidl.is_null() {
        None
    } else {
        Some(PidlGuard(pidl))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rule 10: automated tests must never launch real apps or shortcuts.
    /// We only verify rejection of empty / non-existent targets (SEE_MASK_FLAG_NO_UI
    /// guarantees no modal error dialog pops up).
    #[test]
    fn empty_and_missing_targets_fail_quietly_without_launching() {
        let mut launcher = ShellLauncher;
        assert!(!launcher.launch(&LaunchRequest {
            file_name: String::new(),
            arguments: None,
            working_directory: None,
        }));
        assert!(!launcher.launch(&LaunchRequest {
            file_name: r"Z:\gf-nonexistent-dir\missing-target-9999.exe".to_string(),
            arguments: None,
            working_directory: None,
        }));
    }

    #[test]
    fn open_location_parses_existing_file_pidl_and_rejects_missing_items() {
        use crate::com::ComApartment;
        use gf_core::model::FolderItemType;

        let _com = ComApartment::init_apartment().expect("init STA");
        let missing = FolderItem {
            item_type: FolderItemType::File,
            target_path: r"Z:\gf-nonexistent-dir\missing-9999.txt".to_owned(),
            ..Default::default()
        };
        assert!(!ShellLauncher::open_location(&missing));

        let temp = std::env::temp_dir().join(format!("gf-pidl-test-{}.txt", std::process::id()));
        std::fs::write(&temp, b"ok").unwrap();
        let pidl = parse_display_name_pidl(&temp.to_string_lossy())
            .expect("SHParseDisplayName resolves real file to PIDL");
        assert!(!pidl.as_ptr().is_null());
        drop(pidl);
        let _ = std::fs::remove_file(&temp);
    }
}
