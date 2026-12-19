//! R1.2 acceptance: migration of the hand-written fixtures through the manager.

use std::fs;
use std::path::PathBuf;

use gf_core::config::{ConfigurationManager, FoldersConfiguration};
use gf_core::model::{AppSettings, AppTheme, FolderPalette, FolderSize, FolderStyle};

fn fixture(name: &str) -> String {
    let path: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", name]
        .iter()
        .collect();
    fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

#[test]
fn folders_v1_fixture_is_migrated_to_v2_and_saved() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("folders.json"), fixture("folders_v1.json")).unwrap();
    let manager = ConfigurationManager::new(Some(temp.path()));

    let config = manager.load_folders();

    assert_eq!(
        config.schema_version,
        FoldersConfiguration::CURRENT_SCHEMA_VERSION
    );
    assert_eq!(config.folders.len(), 2);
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
        ("#112233", "#445566")
    );
    assert_eq!(config.folders[1].items.len(), 1);

    // The migrated file is written back, with the old file kept as .bak.
    let on_disk: FoldersConfiguration =
        serde_json::from_str(&fs::read_to_string(manager.folders_path()).unwrap()).unwrap();
    assert_eq!(on_disk.schema_version, 2);
    assert_eq!(on_disk, {
        let mut expected = config.clone();
        expected.schema_version = 2;
        expected
    });
    assert!(temp.path().join("folders.json.bak").is_file());

    // Migration runs once: these Blue values in a version 2 file are now Violet and stay.
    let mut changed = config;
    changed.folders[1].color_a = "#7FB2FF".to_owned();
    changed.folders[1].color_b = "#5B5CF2".to_owned();
    manager.save_folders(&changed).unwrap();
    let reloaded = manager.load_folders();
    assert_eq!(reloaded.folders[1].color_a, "#7FB2FF");
    assert_eq!(reloaded.folders[1].color_b, "#5B5CF2");
}

#[test]
fn settings_v1_fixture_is_migrated_to_v2_and_saved() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(
        temp.path().join("settings.json"),
        fixture("settings_v1.json"),
    )
    .unwrap();
    let manager = ConfigurationManager::new(Some(temp.path()));

    let settings = manager.load_settings();

    assert_eq!(settings.schema_version, AppSettings::CURRENT_SCHEMA_VERSION);
    assert_eq!(settings.popup_rows, 2); // version 1's 3 was the old default
    assert_eq!(settings.popup_columns, 5);
    assert_eq!(settings.log_level, "Warning");
    assert_eq!(settings.theme, AppTheme::System);
    assert_eq!(settings.glass_transparency, 50);
    assert_eq!(settings.glass_blur, 50);
    assert_eq!(settings.glass_border, 70);
    assert_eq!(settings.glass_shadow, 60);
    assert_eq!(settings.corner_radius, 40);

    let on_disk: AppSettings =
        serde_json::from_str(&fs::read_to_string(manager.settings_path()).unwrap()).unwrap();
    assert_eq!(on_disk.schema_version, 2);
    assert_eq!(on_disk.popup_rows, 2);
    assert_eq!(on_disk, settings);

    // Saved as version 2, 3 rows is a real choice again and survives a reload.
    manager
        .save_settings(&AppSettings {
            popup_rows: 3,
            ..settings
        })
        .unwrap();
    assert_eq!(manager.load_settings().popup_rows, 3);
}

#[test]
fn folders_v2_fixture_is_not_rewritten_by_loading() {
    let temp = tempfile::tempdir().unwrap();
    let original = fixture("folders_v2.json");
    fs::write(temp.path().join("folders.json"), &original).unwrap();
    let manager = ConfigurationManager::new(Some(temp.path()));

    let config = manager.load_folders();

    assert_eq!(config.schema_version, 2);
    assert_eq!(config.folders.len(), 2);
    assert_eq!(config.folders[0].size, FolderSize::Large);
    assert_eq!(config.folders[0].style, FolderStyle::Glass);
    assert_eq!(
        fs::read_to_string(manager.folders_path()).unwrap(),
        original
    );
    assert!(!temp.path().join("folders.json.bak").exists());
}

#[test]
fn settings_v2_fixture_is_not_rewritten_by_loading() {
    let temp = tempfile::tempdir().unwrap();
    let original = fixture("settings_v2.json");
    fs::write(temp.path().join("settings.json"), &original).unwrap();
    let manager = ConfigurationManager::new(Some(temp.path()));

    let settings = manager.load_settings();

    assert_eq!(settings.schema_version, 2);
    assert_eq!(settings.popup_rows, 3);
    assert_eq!(settings.popup_columns, 5);
    assert_eq!(
        fs::read_to_string(manager.settings_path()).unwrap(),
        original
    );
    assert!(!temp.path().join("settings.json.bak").exists());
}
