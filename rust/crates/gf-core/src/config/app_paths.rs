//! Port of `Config/AppPaths.cs`: where the app keeps its data.
//!
//! Normal mode uses `%APPDATA%` and `%LOCALAPPDATA%` plus the build identity
//! (`GlassFolders\RustDev` for the development build; see `identity`). When
//! `portable.flag` sits next to the executable, everything lives under
//! `<exe dir>\data`. The dev-only `--data-dir <dir>` flag uses
//! [`AppPaths::with_data_dir`].

use std::path::{Path, PathBuf};

use crate::identity;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    base_app_data_dir: PathBuf,
    base_local_app_data_dir: PathBuf,
    is_portable: bool,
}

impl AppPaths {
    /// Paths for the running process: the user's roaming/local folders with
    /// the build identity, or portable mode when `portable.flag` is next to
    /// this executable.
    pub fn resolve() -> Self {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let roaming = env_path("APPDATA");
        let local = env_path("LOCALAPPDATA");
        Self::resolve_for(&exe_dir, &roaming, &local)
    }

    /// Testable form of [`AppPaths::resolve`]: `exe_dir` decides portable mode
    /// and roots `<exe dir>\data`; `roaming_base` and `local_base` stand in for
    /// the user's `%APPDATA%` and `%LOCALAPPDATA%`.
    pub fn resolve_for(exe_dir: &Path, roaming_base: &Path, local_base: &Path) -> Self {
        if exe_dir.join("portable.flag").is_file() {
            return Self::portable(exe_dir);
        }
        Self {
            base_app_data_dir: identity::roaming_data_dir_in(roaming_base),
            base_local_app_data_dir: identity::local_data_dir_in(local_base),
            is_portable: false,
        }
    }

    /// Zero-footprint portable mode rooted at `<exe dir>\data`.
    pub fn portable(exe_dir: &Path) -> Self {
        let data = exe_dir.join("data");
        Self {
            base_local_app_data_dir: data.join("local"),
            base_app_data_dir: data,
            is_portable: true,
        }
    }

    /// The dev-only `--data-dir <dir>` override: configuration goes to `<dir>`
    /// and local data (logs, icon cache, updates) to `<dir>\local`.
    pub fn with_data_dir(dir: &Path) -> Self {
        Self {
            base_app_data_dir: dir.to_path_buf(),
            base_local_app_data_dir: dir.join("local"),
            is_portable: false,
        }
    }

    pub fn is_portable(&self) -> bool {
        self.is_portable
    }

    /// Primary configuration root (folders, settings, layout files).
    pub fn base_app_data_dir(&self) -> &Path {
        &self.base_app_data_dir
    }

    /// Local machine root (diagnostics logs, icon cache, update downloads).
    pub fn base_local_app_data_dir(&self) -> &Path {
        &self.base_local_app_data_dir
    }

    pub fn folders_path(&self) -> PathBuf {
        self.base_app_data_dir.join("folders.json")
    }

    pub fn settings_path(&self) -> PathBuf {
        self.base_app_data_dir.join("settings.json")
    }

    /// Desktop positions for a desktop host kind (`owned`, `child-defview`, `child-progman`).
    pub fn layout_path(&self, host_kind: &str) -> PathBuf {
        self.base_app_data_dir
            .join(format!("poc-layout-{host_kind}.json"))
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.base_app_data_dir.join("backups")
    }

    pub fn folder_icons_dir(&self) -> PathBuf {
        self.base_app_data_dir.join("folder-icons")
    }

    pub fn item_icons_dir(&self) -> PathBuf {
        self.base_app_data_dir.join("item-icons")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.base_local_app_data_dir.join("logs")
    }

    pub fn icon_cache_dir(&self) -> PathBuf {
        self.base_local_app_data_dir.join("IconCache")
    }

    pub fn updates_dir(&self) -> PathBuf {
        self.base_local_app_data_dir.join("Updates")
    }
}

fn env_path(name: &str) -> PathBuf {
    std::env::var_os(name)
        .map(PathBuf::from)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn non_empty(path: &Path) -> bool {
        !path.as_os_str().is_empty()
    }

    #[test]
    fn app_paths_default_to_valid_non_empty_paths() {
        let paths = AppPaths::resolve();
        assert!(non_empty(paths.base_app_data_dir()));
        assert!(non_empty(paths.base_local_app_data_dir()));
        assert!(non_empty(&paths.folders_path()));
        assert!(non_empty(&paths.settings_path()));
        assert!(non_empty(&paths.backups_dir()));
        assert!(non_empty(&paths.logs_dir()));
        assert!(non_empty(&paths.icon_cache_dir()));
    }

    #[test]
    fn configuration_paths_are_rooted_in_base_app_data_dir() {
        let paths = AppPaths::resolve();
        for path in [
            paths.folders_path(),
            paths.settings_path(),
            paths.backups_dir(),
            paths.folder_icons_dir(),
            paths.item_icons_dir(),
            paths.layout_path("owned"),
        ] {
            assert!(path.starts_with(paths.base_app_data_dir()), "{path:?}");
        }
    }

    #[test]
    fn local_cache_paths_are_rooted_in_base_local_app_data_dir() {
        let paths = AppPaths::resolve();
        for path in [
            paths.logs_dir(),
            paths.icon_cache_dir(),
            paths.updates_dir(),
        ] {
            assert!(
                path.starts_with(paths.base_local_app_data_dir()),
                "{path:?}"
            );
        }
    }

    #[cfg(not(feature = "final-identity"))]
    #[test]
    fn normal_dev_paths_use_the_rust_dev_subfolders() {
        let exe_dir = Path::new(r"C:\Dev\GlassFolders");
        let roaming = Path::new(r"C:\Users\test\AppData\Roaming");
        let local = Path::new(r"C:\Users\test\AppData\Local");
        let paths = AppPaths::resolve_for(exe_dir, roaming, local);

        assert!(!paths.is_portable());
        assert_eq!(
            paths.base_app_data_dir(),
            roaming.join("GlassFolders").join("RustDev")
        );
        assert_eq!(
            paths.base_local_app_data_dir(),
            local.join("GlassFolders").join("RustDev")
        );
        assert_eq!(
            paths.layout_path("owned"),
            roaming
                .join("GlassFolders")
                .join("RustDev")
                .join("poc-layout-owned.json")
        );
    }

    #[test]
    fn portable_flag_next_to_the_exe_switches_to_the_data_folder() {
        let temp = tempfile::tempdir().unwrap();
        let roaming = Path::new(r"C:\Users\test\AppData\Roaming");
        let local = Path::new(r"C:\Users\test\AppData\Local");

        let normal = AppPaths::resolve_for(temp.path(), roaming, local);
        assert!(!normal.is_portable());

        std::fs::write(temp.path().join("portable.flag"), "").unwrap();
        let paths = AppPaths::resolve_for(temp.path(), roaming, local);

        assert!(paths.is_portable());
        assert_eq!(paths.base_app_data_dir(), temp.path().join("data"));
        assert_eq!(
            paths.base_local_app_data_dir(),
            temp.path().join("data").join("local")
        );
        assert_eq!(
            paths.folders_path(),
            temp.path().join("data").join("folders.json")
        );
        assert_eq!(
            paths.logs_dir(),
            temp.path().join("data").join("local").join("logs")
        );
        assert_eq!(
            paths.icon_cache_dir(),
            temp.path().join("data").join("local").join("IconCache")
        );
        assert_eq!(
            paths.updates_dir(),
            temp.path().join("data").join("local").join("Updates")
        );
    }

    #[test]
    fn data_dir_override_puts_base_and_local_under_the_same_root() {
        let root = Path::new(r"C:\Temp\gf-data");
        let paths = AppPaths::with_data_dir(root);

        assert!(!paths.is_portable());
        assert_eq!(paths.base_app_data_dir(), root);
        assert_eq!(paths.base_local_app_data_dir(), root.join("local"));
        assert_eq!(paths.folders_path(), root.join("folders.json"));
        assert_eq!(paths.settings_path(), root.join("settings.json"));
        assert_eq!(paths.backups_dir(), root.join("backups"));
        assert_eq!(paths.folder_icons_dir(), root.join("folder-icons"));
        assert_eq!(paths.item_icons_dir(), root.join("item-icons"));
        assert_eq!(paths.logs_dir(), root.join("local").join("logs"));
        assert_eq!(paths.icon_cache_dir(), root.join("local").join("IconCache"));
        assert_eq!(paths.updates_dir(), root.join("local").join("Updates"));
    }
}
