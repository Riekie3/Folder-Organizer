//! Port of `Config/ConfigurationManager.cs`.
//!
//! Loads and atomically saves settings and folder definitions. Missing files
//! are seeded with defaults, corrupt files fall back to `.bak`, and older
//! schema versions are migrated once and saved.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::Serialize;

use crate::config::{AppPaths, FoldersConfiguration, parse_folders, parse_settings};
use crate::model::{
    AppSettings, FolderColor, FolderDef, FolderItem, FolderItemType, FolderPalette, FolderSize,
};
use crate::storage::{self, FileReplacer, StdFileReplacer};

pub struct ConfigurationManager {
    folders_path: PathBuf,
    settings_path: PathBuf,
    replacer: Box<dyn FileReplacer>,
    lock: Mutex<()>,
}

impl ConfigurationManager {
    /// Uses `base_dir`, or the roaming data folder of the running build's
    /// identity when `None`, and the `std::fs` file replacer.
    pub fn new(base_dir: Option<&Path>) -> Self {
        Self::with_replacer(base_dir, Box::new(StdFileReplacer))
    }

    /// Like [`ConfigurationManager::new`] but with an explicit atomic-swap
    /// implementation (the app passes `gf-win`'s `ReplaceFileW` replacer).
    pub fn with_replacer(base_dir: Option<&Path>, replacer: Box<dyn FileReplacer>) -> Self {
        let dir = match base_dir {
            Some(dir) => dir.to_path_buf(),
            None => AppPaths::resolve().base_app_data_dir().to_path_buf(),
        };
        let _ = fs::create_dir_all(&dir);
        Self {
            folders_path: dir.join("folders.json"),
            settings_path: dir.join("settings.json"),
            replacer,
            lock: Mutex::new(()),
        }
    }

    pub fn folders_path(&self) -> &Path {
        &self.folders_path
    }

    pub fn settings_path(&self) -> &Path {
        &self.settings_path
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn load_folders(&self) -> FoldersConfiguration {
        let _guard = self.lock();
        let text = storage::read_with_fallback(&self.folders_path, is_valid_folders_json)
            .filter(|text| !text.trim().is_empty());
        let Some(text) = text else {
            self.keep_unreadable_folders();
            let seeded = Self::create_default_folders();
            let _ = self.write_folders(&seeded);
            return seeded;
        };

        match parse_folders(&text) {
            Ok(mut config) if config.schema_version >= 1 => {
                if config.schema_version < 2 {
                    self.migrate_folders_to_v2(&mut config);
                }
                config
            }
            _ => Self::create_default_folders(),
        }
    }

    /// Copies a folders file nothing could be read from to
    /// `folders.json.unreadable` before the defaults replace it, so the user's
    /// folders can still be rescued by hand.
    fn keep_unreadable_folders(&self) {
        if fs::metadata(&self.folders_path).is_ok_and(|file| file.len() > 0) {
            let copy = self.folders_path.with_extension("json.unreadable");
            let _ = fs::copy(&self.folders_path, copy);
        }
    }

    pub fn save_folders(&self, config: &FoldersConfiguration) -> io::Result<()> {
        let _guard = self.lock();
        self.write_folders(config)
    }

    fn write_folders(&self, config: &FoldersConfiguration) -> io::Result<()> {
        let json = to_json(config)?;
        storage::write_all_text_with(&self.folders_path, &json, self.replacer.as_ref())
    }

    /// Version 1's presets were guesses. Folders still on one of them move to
    /// the colour of the same name measured from the reference; any other
    /// colour was chosen by hand and is kept.
    fn migrate_folders_to_v2(&self, config: &mut FoldersConfiguration) {
        for folder in &mut config.folders {
            if let Some(color) = v1_preset(&folder.color_a, &folder.color_b) {
                folder.color_a = color.front.to_owned();
                folder.color_b = color.back.to_owned();
            }
        }
        config.schema_version = FoldersConfiguration::CURRENT_SCHEMA_VERSION;
        let _ = self.write_folders(config);
    }

    pub fn load_settings(&self) -> AppSettings {
        let _guard = self.lock();
        let text = storage::read_with_fallback(&self.settings_path, is_valid_settings_json)
            .filter(|text| !text.trim().is_empty());
        let Some(text) = text else {
            let defaults = AppSettings::default();
            let _ = self.write_settings(&defaults);
            return defaults;
        };

        match parse_settings(&text) {
            Ok(mut settings) if settings.schema_version >= 1 => {
                if settings.schema_version < 2 {
                    self.migrate_settings_to_v2(&mut settings);
                }
                settings
            }
            _ => AppSettings::default(),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> io::Result<()> {
        let _guard = self.lock();
        self.write_settings(settings)
    }

    fn write_settings(&self, settings: &AppSettings) -> io::Result<()> {
        let json = to_json(settings)?;
        storage::write_all_text_with(&self.settings_path, &json, self.replacer.as_ref())
    }

    /// Version 1 saved 3 rows as the default, so a 3 in a version 1 file does
    /// not mean the user chose it. From version 2 on, 3 rows is a real choice.
    fn migrate_settings_to_v2(&self, settings: &mut AppSettings) {
        if settings.popup_rows == 3 {
            settings.popup_rows = 2;
        }
        settings.schema_version = AppSettings::CURRENT_SCHEMA_VERSION;
        let _ = self.write_settings(settings);
    }

    /// The four sample folders shown on first run.
    pub fn create_default_folders() -> FoldersConfiguration {
        let explorer = FolderItem {
            display_name: "File Explorer".to_owned(),
            target_path: "explorer.exe".to_owned(),
            item_type: FolderItemType::Executable,
            ..FolderItem::default()
        };
        let notepad = FolderItem {
            display_name: "Notepad".to_owned(),
            target_path: "notepad.exe".to_owned(),
            item_type: FolderItemType::Executable,
            ..FolderItem::default()
        };
        let calculator = FolderItem {
            display_name: "Calculator".to_owned(),
            target_path: "calc.exe".to_owned(),
            item_type: FolderItemType::Executable,
            ..FolderItem::default()
        };

        let folder =
            |id: &str, name: &str, color: FolderColor, glyph: &str, items: Vec<FolderItem>| {
                FolderDef {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    color_a: color.front.to_owned(),
                    color_b: color.back.to_owned(),
                    glyph: glyph.to_owned(),
                    size: FolderSize::Medium,
                    items,
                    ..FolderDef::default()
                }
            };

        FoldersConfiguration {
            schema_version: FoldersConfiguration::CURRENT_SCHEMA_VERSION,
            folders: vec![
                folder(
                    "work",
                    "Work",
                    FolderPalette::BLUE,
                    "Briefcase",
                    vec![explorer, notepad, calculator],
                ),
                folder(
                    "games",
                    "Games",
                    FolderPalette::PURPLE,
                    "Gamepad",
                    Vec::new(),
                ),
                folder("media", "Media", FolderPalette::CORAL, "Play", Vec::new()),
                folder(
                    "utilities",
                    "Utilities",
                    FolderPalette::GREEN,
                    "Gear",
                    Vec::new(),
                ),
            ],
            ..FoldersConfiguration::default()
        }
    }
}

fn to_json<T: Serialize>(value: &T) -> io::Result<String> {
    serde_json::to_string_pretty(value)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

fn v1_preset(color_a: &str, color_b: &str) -> Option<FolderColor> {
    match (
        color_a.to_uppercase().as_str(),
        color_b.to_uppercase().as_str(),
    ) {
        ("#7FB2FF", "#5B5CF2") => Some(FolderPalette::BLUE),
        ("#C38BFF", "#7B3FE8") => Some(FolderPalette::PURPLE),
        ("#FF9A9A", "#E8455A") => Some(FolderPalette::CORAL),
        ("#6EE7B7", "#059669") => Some(FolderPalette::GREEN),
        _ => None,
    }
}

fn is_valid_folders_json(text: &str) -> bool {
    parse_folders(text).is_ok_and(|doc| doc.schema_version >= 1)
}

fn is_valid_settings_json(text: &str) -> bool {
    parse_settings(text).is_ok_and(|doc| doc.schema_version >= 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppTheme, FolderStyle, GlassAppearance, PopupIconSize};

    fn temp_manager() -> (tempfile::TempDir, ConfigurationManager) {
        let temp = tempfile::tempdir().unwrap();
        let manager = ConfigurationManager::new(Some(temp.path()));
        (temp, manager)
    }

    #[test]
    fn load_folders_creates_folders_json_if_missing() {
        let (_temp, manager) = temp_manager();
        assert!(!manager.folders_path().exists());
        let config = manager.load_folders();
        assert!(!config.folders.is_empty());
        assert!(manager.folders_path().exists());
    }

    #[test]
    fn save_folders_and_load_folders_round_trip() {
        let (_temp, manager) = temp_manager();
        let custom = FoldersConfiguration {
            schema_version: 1,
            folders: vec![FolderDef {
                id: "custom1".to_owned(),
                name: "My Folder".to_owned(),
                color_a: "#112233".to_owned(),
                color_b: "#445566".to_owned(),
                glyph: "Gear".to_owned(),
                items: vec![FolderItem {
                    display_name: "Item 1".to_owned(),
                    target_path: "C:\\test.txt".to_owned(),
                    ..FolderItem::default()
                }],
                ..FolderDef::default()
            }],
            ..FoldersConfiguration::default()
        };

        manager.save_folders(&custom).unwrap();
        let loaded = manager.load_folders();

        assert_eq!(loaded.folders.len(), 1);
        assert_eq!(loaded.folders[0].id, "custom1");
        assert_eq!(loaded.folders[0].name, "My Folder");
        assert_eq!(loaded.folders[0].items.len(), 1);
        assert_eq!(loaded.folders[0].items[0].display_name, "Item 1");
    }

    #[test]
    fn load_settings_creates_defaults_if_missing() {
        let (_temp, manager) = temp_manager();
        assert!(!manager.settings_path().exists());
        let settings = manager.load_settings();
        assert_eq!(settings.popup_columns, 4);
        assert_eq!(settings.popup_rows, 2);
        assert!(manager.settings_path().exists());
    }

    #[test]
    fn load_settings_moves_the_old_default_of_3_rows_to_the_new_default() {
        let (_temp, manager) = temp_manager();
        fs::write(
            manager.settings_path(),
            r#"{"schemaVersion":1,"popupColumns":5,"popupRows":3}"#,
        )
        .unwrap();

        let settings = manager.load_settings();

        assert_eq!(settings.popup_rows, 2);
        assert_eq!(settings.popup_columns, 5);
        assert_eq!(settings.schema_version, AppSettings::CURRENT_SCHEMA_VERSION);
        assert_eq!(manager.load_settings().popup_rows, 2);
    }

    #[test]
    fn load_settings_keeps_rows_the_user_chose() {
        let (_temp, manager) = temp_manager();
        fs::write(
            manager.settings_path(),
            r#"{"schemaVersion":1,"popupRows":4}"#,
        )
        .unwrap();
        assert_eq!(manager.load_settings().popup_rows, 4);

        // From version 2 on, 3 rows is a real choice and stays.
        manager
            .save_settings(&AppSettings {
                popup_rows: 3,
                ..AppSettings::default()
            })
            .unwrap();
        assert_eq!(manager.load_settings().popup_rows, 3);
    }

    #[test]
    fn save_settings_and_load_settings_round_trip() {
        let (_temp, manager) = temp_manager();
        let settings = AppSettings {
            popup_columns: 5,
            popup_rows: 2,
            snap_to_grid: false,
            grid_size: 32,
            ..AppSettings::default()
        };

        manager.save_settings(&settings).unwrap();
        let loaded = manager.load_settings();

        assert_eq!(loaded.popup_columns, 5);
        assert_eq!(loaded.popup_rows, 2);
        assert!(!loaded.snap_to_grid);
        assert_eq!(loaded.grid_size, 32);
    }

    #[test]
    fn app_settings_supports_startup_and_logging_options() {
        let (_temp, manager) = temp_manager();
        manager
            .save_settings(&AppSettings {
                start_with_windows: true,
                startup_delay_seconds: 10,
                log_level: "Debug".to_owned(),
                check_missing_targets: false,
                ..AppSettings::default()
            })
            .unwrap();
        let loaded = manager.load_settings();

        assert!(loaded.start_with_windows);
        assert_eq!(loaded.startup_delay_seconds, 10);
        assert_eq!(loaded.log_level, "Debug");
        assert!(!loaded.check_missing_targets);
    }

    #[test]
    fn corrupted_folders_json_falls_back_to_bak() {
        let (_temp, manager) = temp_manager();
        let config1 = ConfigurationManager::create_default_folders();
        manager.save_folders(&config1).unwrap();

        let mut config2 = ConfigurationManager::create_default_folders();
        config2.folders[0].name = "Updated Work".to_owned();
        manager.save_folders(&config2).unwrap(); // Previous version is now in .bak

        // Corrupt main folders.json
        fs::write(manager.folders_path(), "{ corrupted json !!!").unwrap();

        let recovered = manager.load_folders();
        assert_eq!(recovered.folders[0].name, "Work");
    }

    #[test]
    fn completely_broken_config_recovers_with_defaults() {
        let (_temp, manager) = temp_manager();
        fs::write(manager.folders_path(), "{ completely broken").unwrap();
        fs::write(
            format!("{}.bak", manager.folders_path().display()),
            "{ also broken",
        )
        .unwrap();

        let config = manager.load_folders();
        assert_eq!(config.folders.len(), 4);
        assert!(config.folders.iter().any(|folder| folder.id == "work"));
        // The defaults replaced the file, but what it held is not gone.
        let kept = manager.folders_path().with_extension("json.unreadable");
        assert_eq!(fs::read_to_string(kept).unwrap(), "{ completely broken");
    }

    #[test]
    fn a_null_value_does_not_replace_the_users_folders() {
        let (_temp, manager) = temp_manager();
        let text = r#"{"schemaVersion":2,"folders":[{"id":"mine","name":"My own","glyph":null}]}"#;
        fs::write(manager.folders_path(), text).unwrap();
        let config = manager.load_folders();
        assert_eq!(config.folders.len(), 1);
        assert_eq!(config.folders[0].name, "My own");
    }

    #[test]
    fn default_folders_use_the_reference_palette() {
        let config = ConfigurationManager::create_default_folders();
        assert_eq!(
            config.schema_version,
            FoldersConfiguration::CURRENT_SCHEMA_VERSION
        );
        let names: Vec<&str> = config.folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Work", "Games", "Media", "Utilities"]);
        assert_eq!(config.folders[0].color_a, FolderPalette::BLUE.front);
        assert_eq!(config.folders[3].color_b, FolderPalette::GREEN.back);
        assert!(config.folders.iter().all(|f| f.style == FolderStyle::Solid));
        let work_items: Vec<(&str, &str, FolderItemType)> = config.folders[0]
            .items
            .iter()
            .map(|i| (i.display_name.as_str(), i.target_path.as_str(), i.item_type))
            .collect();
        assert_eq!(
            work_items,
            [
                ("File Explorer", "explorer.exe", FolderItemType::Executable),
                ("Notepad", "notepad.exe", FolderItemType::Executable),
                ("Calculator", "calc.exe", FolderItemType::Executable),
            ]
        );
        assert_eq!(config.folders[0].glyph, "Briefcase");
        assert_eq!(config.folders[1].glyph, "Gamepad");
        assert_eq!(config.folders[2].glyph, "Play");
        assert_eq!(config.folders[3].glyph, "Gear");
        assert!(config.folders.iter().all(|f| f.size == FolderSize::Medium));
    }

    #[test]
    fn load_folders_moves_old_preset_colours_to_the_reference_palette_once() {
        let (_temp, manager) = temp_manager();
        fs::write(
            manager.folders_path(),
            r##"{"schemaVersion":1,"folders":[
              {"id":"a","name":"A","colorA":"#7FB2FF","colorB":"#5B5CF2"},
              {"id":"b","name":"B","colorA":"#ff9a9a","colorB":"#e8455a"},
              {"id":"c","name":"C","colorA":"#112233","colorB":"#445566"}]}"##,
        )
        .unwrap();

        let mut config = manager.load_folders();

        assert_eq!(
            config.schema_version,
            FoldersConfiguration::CURRENT_SCHEMA_VERSION
        );
        assert_eq!(
            (
                config.folders[0].color_a.as_str(),
                config.folders[0].color_b.as_str()
            ),
            (FolderPalette::BLUE.front, FolderPalette::BLUE.back)
        );
        assert_eq!(
            (
                config.folders[1].color_a.as_str(),
                config.folders[1].color_b.as_str()
            ),
            (FolderPalette::CORAL.front, FolderPalette::CORAL.back)
        );
        assert_eq!(
            (
                config.folders[2].color_a.as_str(),
                config.folders[2].color_b.as_str()
            ),
            ("#112233", "#445566")
        );

        // Saved, so it runs once: from version 2 on, the old Blue values are the Violet preset and stay.
        assert_eq!(
            manager.load_folders().schema_version,
            FoldersConfiguration::CURRENT_SCHEMA_VERSION
        );
        config.folders[2].color_a = "#7FB2FF".to_owned();
        config.folders[2].color_b = "#5B5CF2".to_owned();
        manager.save_folders(&config).unwrap();
        assert_eq!(manager.load_folders().folders[2].color_a, "#7FB2FF");
    }

    #[test]
    fn load_folders_maps_every_v1_preset_and_keeps_unknown_colours() {
        let (_temp, manager) = temp_manager();
        fs::write(
            manager.folders_path(),
            r##"{"schemaVersion":1,"folders":[
              {"id":"p","colorA":"#c38bff","colorB":"#7B3FE8"},
              {"id":"g","colorA":"#6EE7B7","colorB":"#059669"},
              {"id":"v","colorA":"#7FB2FF","colorB":"#5B5CF2"}]}"##,
        )
        .unwrap();

        let config = manager.load_folders();
        let colors: Vec<(&str, &str)> = config
            .folders
            .iter()
            .map(|f| (f.color_a.as_str(), f.color_b.as_str()))
            .collect();
        assert_eq!(
            colors[0],
            (FolderPalette::PURPLE.front, FolderPalette::PURPLE.back)
        );
        assert_eq!(
            colors[1],
            (FolderPalette::GREEN.front, FolderPalette::GREEN.back)
        );
        // #7FB2FF/#5B5CF2 is the old Blue preset in v1, remapped to the new Blue.
        assert_eq!(
            colors[2],
            (FolderPalette::BLUE.front, FolderPalette::BLUE.back)
        );
    }

    #[test]
    fn folder_style_size_and_custom_icon_round_trip() {
        let (_temp, manager) = temp_manager();
        let mut config = ConfigurationManager::create_default_folders();
        config.folders[0].style = FolderStyle::Glass;
        config.folders[0].size = FolderSize::Large;
        config.folders[0].custom_icon_path = Some("C:\\icons\\work.png".to_owned());
        manager.save_folders(&config).unwrap();

        let loaded = manager.load_folders();
        let work = &loaded.folders[0];
        assert_eq!(work.style, FolderStyle::Glass);
        assert_eq!(work.size, FolderSize::Large);
        assert_eq!(
            work.custom_icon_path.as_deref(),
            Some("C:\\icons\\work.png")
        );
    }

    #[test]
    fn item_count_badge_is_off_by_default() {
        let (_temp, manager) = temp_manager();
        assert!(!AppSettings::default().show_item_count);
        manager
            .save_settings(&AppSettings {
                show_item_count: true,
                ..AppSettings::default()
            })
            .unwrap();
        assert!(manager.load_settings().show_item_count);
    }

    #[test]
    fn appearance_settings_default_to_the_tuned_look() {
        let s = AppSettings::default();
        assert_eq!(s.theme, AppTheme::System);
        assert_eq!(s.glass_transparency, GlassAppearance::DEFAULT_TRANSPARENCY);
        assert_eq!(s.glass_blur, GlassAppearance::DEFAULT_BLUR);
        assert_eq!(s.glass_border, GlassAppearance::DEFAULT_BORDER);
        assert_eq!(s.glass_shadow, GlassAppearance::DEFAULT_SHADOW);
        assert_eq!(s.corner_radius, GlassAppearance::DEFAULT_CORNER_RADIUS);
        assert_eq!(s.popup_icon_size, PopupIconSize::Medium);
    }

    #[test]
    fn appearance_settings_round_trip() {
        let (_temp, manager) = temp_manager();
        manager
            .save_settings(&AppSettings {
                theme: AppTheme::Light,
                glass_transparency: 80,
                glass_blur: 20,
                glass_border: 0,
                glass_shadow: 100,
                corner_radius: 24,
                popup_icon_size: PopupIconSize::Large,
                log_level: "Debug".to_owned(),
                ..AppSettings::default()
            })
            .unwrap();

        let loaded = manager.load_settings();
        assert_eq!(loaded.theme, AppTheme::Light);
        assert_eq!(loaded.glass_transparency, 80);
        assert_eq!(loaded.glass_blur, 20);
        assert_eq!(loaded.glass_border, 0);
        assert_eq!(loaded.glass_shadow, 100);
        assert_eq!(loaded.corner_radius, 24);
        assert_eq!(loaded.popup_icon_size, PopupIconSize::Large);
        assert_eq!(loaded.log_level, "Debug");
    }

    #[test]
    fn a_settings_file_from_before_the_appearance_options_gets_the_defaults() {
        let (_temp, manager) = temp_manager();
        fs::write(
            manager.settings_path(),
            r#"{"schemaVersion":2,"popupColumns":5,"popupRows":2}"#,
        )
        .unwrap();
        let loaded = manager.load_settings();
        assert_eq!(loaded.popup_columns, 5);
        assert_eq!(loaded.theme, AppTheme::System);
        assert_eq!(loaded.glass_blur, GlassAppearance::DEFAULT_BLUR);
        assert_eq!(loaded.corner_radius, GlassAppearance::DEFAULT_CORNER_RADIUS);
    }

    #[test]
    fn data_dir_override_keeps_all_data_under_the_override_dir() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("override");
        let paths = AppPaths::with_data_dir(&root);

        let manager = ConfigurationManager::new(Some(paths.base_app_data_dir()));
        manager.load_folders();
        manager.load_settings();

        assert!(paths.folders_path().is_file());
        assert!(paths.settings_path().is_file());
        assert_eq!(manager.folders_path(), paths.folders_path());
        assert_eq!(manager.settings_path(), paths.settings_path());
        assert!(
            paths
                .logs_dir()
                .starts_with(paths.base_local_app_data_dir())
        );
        assert!(!temp.path().join("folders.json").exists());
    }
}
