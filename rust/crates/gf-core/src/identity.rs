//! Build identity: process names and data folders for the Rust rebuild.
//!
//! The default build is the development identity (`RustDev`). It uses its own
//! process names and data folders so it can never reach an installed copy of
//! the C# app or the owner's real data. The `final-identity` cargo feature
//! selects the names the final Rust build shares with C#; it is off by default
//! and is only turned on for the Gate B cutover.

use std::path::{Path, PathBuf};

/// True when built with the `final-identity` feature.
pub const IS_FINAL: bool = cfg!(feature = "final-identity");

#[cfg(feature = "final-identity")]
pub const SINGLE_INSTANCE_MUTEX_NAME: &str = "Local\\GlassFolders.SingleInstance";
#[cfg(not(feature = "final-identity"))]
pub const SINGLE_INSTANCE_MUTEX_NAME: &str = "Local\\GlassFolders.RustDev.SingleInstance";

#[cfg(feature = "final-identity")]
pub const EXIT_EVENT_NAME: &str = "Local\\GlassFolders.Exit";
#[cfg(not(feature = "final-identity"))]
pub const EXIT_EVENT_NAME: &str = "Local\\GlassFolders.RustDev.Exit";

#[cfg(feature = "final-identity")]
pub const IPC_PIPE_NAME: &str = r"\\.\pipe\GlassFolders.IpcPipe";
#[cfg(not(feature = "final-identity"))]
pub const IPC_PIPE_NAME: &str = r"\\.\pipe\GlassFolders.RustDev.IpcPipe";

#[cfg(feature = "final-identity")]
pub const RUN_VALUE_NAME: &str = "GlassFolders";
#[cfg(not(feature = "final-identity"))]
pub const RUN_VALUE_NAME: &str = "GlassFolders-RustDev";

#[cfg(feature = "final-identity")]
pub const TRAY_TOOLTIP: &str = "GlassFolders";
#[cfg(not(feature = "final-identity"))]
pub const TRAY_TOOLTIP: &str = "GlassFolders (Rust dev)";

#[cfg(feature = "final-identity")]
const DATA_FOLDER_SEGMENTS: &[&str] = &["GlassFolders"];
#[cfg(not(feature = "final-identity"))]
const DATA_FOLDER_SEGMENTS: &[&str] = &["GlassFolders", "RustDev"];

fn data_dir_in(base: &Path) -> PathBuf {
    let mut dir = base.to_path_buf();
    for segment in DATA_FOLDER_SEGMENTS {
        dir.push(segment);
    }
    dir
}

/// Roaming data folder under an explicit base directory (normally `%APPDATA%`).
pub fn roaming_data_dir_in(appdata: &Path) -> PathBuf {
    data_dir_in(appdata)
}

/// Local data folder under an explicit base directory (normally `%LOCALAPPDATA%`).
pub fn local_data_dir_in(localappdata: &Path) -> PathBuf {
    data_dir_in(localappdata)
}

/// The running user's roaming data folder, or `None` when `%APPDATA%` is missing or empty.
pub fn roaming_data_dir() -> Option<PathBuf> {
    base_from_env("APPDATA").map(|base| roaming_data_dir_in(&base))
}

/// The running user's local data folder, or `None` when `%LOCALAPPDATA%` is missing or empty.
pub fn local_data_dir() -> Option<PathBuf> {
    base_from_env("LOCALAPPDATA").map(|base| local_data_dir_in(&base))
}

fn base_from_env(name: &str) -> Option<PathBuf> {
    let value = std::env::var_os(name)?;
    if value.is_empty() {
        None
    } else {
        Some(PathBuf::from(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(feature = "final-identity"))]
    #[test]
    fn default_build_uses_rust_dev_names() {
        const { assert!(!IS_FINAL) };
        assert_eq!(
            SINGLE_INSTANCE_MUTEX_NAME,
            "Local\\GlassFolders.RustDev.SingleInstance"
        );
        assert_eq!(EXIT_EVENT_NAME, "Local\\GlassFolders.RustDev.Exit");
        assert_eq!(IPC_PIPE_NAME, r"\\.\pipe\GlassFolders.RustDev.IpcPipe");
        assert_eq!(RUN_VALUE_NAME, "GlassFolders-RustDev");
        assert_eq!(TRAY_TOOLTIP, "GlassFolders (Rust dev)");

        let roaming = Path::new(r"C:\Users\test\AppData\Roaming");
        assert_eq!(
            roaming_data_dir_in(roaming),
            roaming.join("GlassFolders").join("RustDev")
        );
        let local = Path::new(r"C:\Users\test\AppData\Local");
        assert_eq!(
            local_data_dir_in(local),
            local.join("GlassFolders").join("RustDev")
        );
    }

    #[cfg(feature = "final-identity")]
    #[test]
    fn final_identity_uses_csharp_names() {
        const { assert!(IS_FINAL) };
        assert_eq!(
            SINGLE_INSTANCE_MUTEX_NAME,
            "Local\\GlassFolders.SingleInstance"
        );
        assert_eq!(EXIT_EVENT_NAME, "Local\\GlassFolders.Exit");
        assert_eq!(IPC_PIPE_NAME, r"\\.\pipe\GlassFolders.IpcPipe");
        assert_eq!(RUN_VALUE_NAME, "GlassFolders");
        assert_eq!(TRAY_TOOLTIP, "GlassFolders");

        let roaming = Path::new(r"C:\Users\test\AppData\Roaming");
        assert_eq!(roaming_data_dir_in(roaming), roaming.join("GlassFolders"));
        let local = Path::new(r"C:\Users\test\AppData\Local");
        assert_eq!(local_data_dir_in(local), local.join("GlassFolders"));
    }
}
