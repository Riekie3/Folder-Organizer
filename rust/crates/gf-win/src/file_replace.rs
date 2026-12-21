//! `ReplaceFileW` step of the crash-safe file save (`File.Replace` in `AtomicFile.cs`).

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use gf_core::storage::FileReplacer;
use windows::Win32::Storage::FileSystem::{REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW};
use windows::core::PCWSTR;

/// Swaps the finished temp file into place with `ReplaceFileW`, keeping the
/// previous file as the backup. The app's configuration and layout use this.
pub struct Win32FileReplacer;

impl FileReplacer for Win32FileReplacer {
    fn replace(&self, destination: &Path, replacement: &Path, backup: &Path) -> io::Result<()> {
        let [destination, replacement, backup] = [destination, replacement, backup].map(wide_null);
        // SAFETY: the three null-terminated paths outlive the call.
        unsafe {
            ReplaceFileW(
                PCWSTR(destination.as_ptr()),
                PCWSTR(replacement.as_ptr()),
                PCWSTR(backup.as_ptr()),
                REPLACEFILE_IGNORE_MERGE_ERRORS,
                None,
                None,
            )
        }
        .map_err(io::Error::from)
    }
}

fn wide_null(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gf_core::storage::write_all_text_with;
    use std::fs;

    #[test]
    fn saving_twice_keeps_the_previous_file_as_backup() {
        let dir = std::env::temp_dir().join(format!("gf-replace-\u{6587}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("folders.json");
        for text in ["one", "two", "three"] {
            write_all_text_with(&path, text, &Win32FileReplacer).unwrap();
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), "three");
        assert_eq!(
            fs::read_to_string(dir.join("folders.json.bak")).unwrap(),
            "two"
        );
        assert!(!dir.join("folders.json.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_destination_is_reported() {
        let missing = std::env::temp_dir().join("gf-replace-does-not-exist.json");
        assert!(
            Win32FileReplacer
                .replace(&missing, &missing, &missing)
                .is_err()
        );
    }
}
