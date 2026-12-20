//! Win32 `ShellExecuteExW` implementation of [`gf_core::launch::Launcher`].
//!
//! Ports the execution half of `Native/Shell/ShellLauncher.cs` (the decision
//! logic lives in `gf_core::launch`).

use std::mem::size_of;

use gf_core::launch::{LaunchRequest, Launcher, launch_item, open_item_location};
use gf_core::model::FolderItem;
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_UNICODE, SHELLEXECUTEINFOW, ShellExecuteExW,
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

    /// Opens `item`'s folder or selects its file in Explorer.
    pub fn open_location(item: &FolderItem) -> bool {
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
}
