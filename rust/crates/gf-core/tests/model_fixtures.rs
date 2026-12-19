//! R1.1 acceptance: fixture files and JSON-shape contract from plan section 5.2.

use std::path::PathBuf;

use gf_core::config::FoldersConfiguration;
use gf_core::model::{
    AnimationSettings, AppSettings, AppTheme, FolderDef, FolderItem, FolderItemType, FolderSize,
    FolderStyle, PopupIconSize,
};
use serde_json::{Value, json};

fn fixture(name: &str) -> String {
    let path: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", name]
        .iter()
        .collect();
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

fn json_value(text: &str) -> Value {
    serde_json::from_str(text).expect("valid JSON")
}

#[test]
fn folders_v2_fixture_round_trips_through_save_and_load() {
    let text = fixture("folders_v2.json");
    let config: FoldersConfiguration = serde_json::from_str(&text).unwrap();

    assert_eq!(config.schema_version, 2);
    assert_eq!(config.folders.len(), 2);
    let work = &config.folders[0];
    assert_eq!(work.id, "0a1b2c3d4e5f60718293a4b5c6d7e8f9");
    assert_eq!(work.name, "Sample Work");
    assert_eq!(work.color_a, "#64D5FD");
    assert_eq!(work.color_b, "#1F9DFB");
    assert_eq!(work.glyph, "Briefcase");
    assert_eq!(work.size, FolderSize::Large);
    assert_eq!(work.style, FolderStyle::Glass);
    assert_eq!(
        work.custom_icon_path.as_deref(),
        Some("C:\\Example\\Pictures\\sample-work.png")
    );
    assert_eq!((work.x, work.y), (40, 24));
    assert!(work.is_visible);
    assert_eq!(work.items.len(), 6);
    assert!(work.extra.is_empty());

    let shortcut = &work.items[0];
    assert_eq!(shortcut.id, "11111111111111111111111111111111");
    assert_eq!(shortcut.item_type, FolderItemType::Shortcut);
    assert_eq!(shortcut.display_name, "Sample Shortcut");
    assert_eq!(shortcut.target_path, "C:\\Example\\Apps\\sample.exe");
    assert_eq!(
        shortcut.shortcut_path.as_deref(),
        Some("C:\\Example\\Links\\Sample Shortcut.lnk")
    );
    assert_eq!(shortcut.arguments.as_deref(), Some("--demo"));
    assert_eq!(
        shortcut.working_directory.as_deref(),
        Some("C:\\Example\\Apps")
    );
    assert_eq!(
        shortcut.icon_location.as_deref(),
        Some("C:\\Example\\Apps\\sample.exe")
    );
    assert_eq!(shortcut.icon_index, 2);
    assert_eq!(shortcut.aumid, None);
    assert_eq!(shortcut.custom_icon_path, None);

    let types: Vec<FolderItemType> = work.items.iter().map(|item| item.item_type).collect();
    assert_eq!(
        types,
        [
            FolderItemType::Shortcut,
            FolderItemType::Executable,
            FolderItemType::StoreApp,
            FolderItemType::File,
            FolderItemType::Folder,
            FolderItemType::Url,
        ]
    );
    assert_eq!(
        work.items[1].custom_icon_path.as_deref(),
        Some("C:\\Example\\ItemPictures\\sample-tool.png")
    );
    assert_eq!(
        work.items[2].aumid.as_deref(),
        Some("Contoso.SampleApp_1234567890abc!App")
    );
    assert_eq!(work.items[2].target_path, "");
    assert_eq!(work.items[4].target_path, "C:\\Example\\Projects");
    assert_eq!(work.items[5].target_path, "https://example.com/");
    assert_eq!(
        work.find_item("55555555555555555555555555555555"),
        Some(&work.items[4])
    );
    assert_eq!(work.find_item("missing"), None);

    let games = &config.folders[1];
    assert_eq!(games.id, "games");
    assert_eq!(games.size, FolderSize::Small);
    assert_eq!(games.style, FolderStyle::Solid);
    assert_eq!(games.custom_icon_path, None);
    assert!(!games.is_visible);
    assert!(games.items.is_empty());

    // Load -> save -> load gives equal values...
    let saved = serde_json::to_string_pretty(&config).unwrap();
    let reloaded: FoldersConfiguration = serde_json::from_str(&saved).unwrap();
    assert_eq!(reloaded, config);

    // ...and the saved JSON carries exactly the C# model's fields, with enums as numbers.
    let saved_value = json_value(&saved);
    assert_eq!(saved_value, json_value(&text));
    assert_eq!(saved_value["folders"][0]["size"], json!(2));
    assert_eq!(saved_value["folders"][0]["style"], json!(1));
    assert_eq!(saved_value["folders"][1]["size"], json!(0));
    assert_eq!(saved_value["folders"][1]["style"], json!(0));
    assert_eq!(saved_value["folders"][0]["items"][0]["type"], json!(0));
    assert_eq!(saved_value["folders"][0]["items"][5]["type"], json!(5));
    assert!(saved_value["folders"][0]["customIconPath"].is_string());
    assert!(saved_value["folders"][1]["customIconPath"].is_null());
    assert!(saved_value["folders"][0]["items"][0]["aumid"].is_null());
}

#[test]
fn settings_v2_fixture_round_trips_through_save_and_load() {
    let text = fixture("settings_v2.json");
    let settings: AppSettings = serde_json::from_str(&text).unwrap();

    assert_eq!(settings.schema_version, 2);
    assert_eq!(settings.popup_columns, 5);
    assert_eq!(settings.popup_rows, 3);
    assert!(!settings.snap_to_grid);
    assert_eq!(settings.grid_size, 24);
    assert!(!settings.start_with_windows);
    assert_eq!(settings.startup_delay_seconds, 7);
    assert_eq!(settings.log_level, "Debug");
    assert!(!settings.check_missing_targets);
    assert!(!settings.check_for_updates);
    assert!(settings.show_item_count);
    assert_eq!(settings.theme, AppTheme::Light);
    assert_eq!(settings.glass_transparency, 65);
    assert_eq!(settings.glass_blur, 35);
    assert_eq!(settings.glass_border, 45);
    assert_eq!(settings.glass_shadow, 55);
    assert_eq!(settings.corner_radius, 24);
    assert_eq!(settings.popup_icon_size, PopupIconSize::Large);
    assert!(settings.extra.is_empty());

    let animation = &settings.animation;
    assert!(animation.global_enabled);
    assert!(!animation.follow_windows);
    assert_eq!(animation.speed_multiplier, 1.25);
    assert!(!animation.folder_open_close);
    assert!(animation.tile_hover);
    assert!(!animation.item_press);
    assert!(!animation.page_transition);
    assert!(animation.window_transition);
    assert!(!animation.drag_ghost);
    assert!(!animation.shimmer);
    assert!(animation.settings_nav);
    assert!(animation.extra.is_empty());

    let saved = serde_json::to_string_pretty(&settings).unwrap();
    let reloaded: AppSettings = serde_json::from_str(&saved).unwrap();
    assert_eq!(reloaded, settings);

    let saved_value = json_value(&saved);
    assert_eq!(saved_value, json_value(&text));
    assert_eq!(saved_value["theme"], json!(1));
    assert_eq!(saved_value["popupIconSize"], json!(2));
}

#[test]
fn folders_v1_fixture_round_trips_unchanged() {
    let text = fixture("folders_v1.json");
    let config: FoldersConfiguration = serde_json::from_str(&text).unwrap();

    // The v1 -> v2 colour migration belongs to ConfigurationManager (R1.2);
    // the model itself loads and saves the file unchanged.
    assert_eq!(config.schema_version, 1);
    assert_eq!(config.folders.len(), 2);
    assert_eq!(config.folders[0].color_a, "#7FB2FF");
    assert_eq!(config.folders[0].color_b, "#5B5CF2");
    assert_eq!(config.folders[0].size, FolderSize::Small);
    assert_eq!((config.folders[0].x, config.folders[0].y), (12, 34));
    assert_eq!(config.folders[1].color_a, "#112233");
    assert_eq!(config.folders[1].color_b, "#445566");
    assert_eq!(config.folders[1].items.len(), 1);
    assert_eq!(
        config.folders[1].items[0].item_type,
        FolderItemType::Executable
    );

    let saved = serde_json::to_string_pretty(&config).unwrap();
    let reloaded: FoldersConfiguration = serde_json::from_str(&saved).unwrap();
    assert_eq!(reloaded, config);
    assert_eq!(json_value(&saved), json_value(&text));
}

#[test]
fn settings_v1_fixture_round_trips_and_missing_properties_take_csharp_defaults() {
    let text = fixture("settings_v1.json");
    let settings: AppSettings = serde_json::from_str(&text).unwrap();

    assert_eq!(settings.schema_version, 1);
    assert_eq!(settings.popup_columns, 5);
    assert_eq!(settings.popup_rows, 3);
    assert_eq!(settings.log_level, "Warning");

    // Properties that did not exist when this file was written come from the C# initializers.
    let defaults = AppSettings::default();
    assert_eq!(settings.snap_to_grid, defaults.snap_to_grid);
    assert_eq!(settings.grid_size, defaults.grid_size);
    assert!(settings.check_for_updates);
    assert!(!settings.show_item_count);
    assert_eq!(settings.theme, AppTheme::System);
    assert_eq!(settings.glass_transparency, 50);
    assert_eq!(settings.glass_blur, 50);
    assert_eq!(settings.glass_border, 70);
    assert_eq!(settings.glass_shadow, 60);
    assert_eq!(settings.corner_radius, 40);
    assert_eq!(settings.popup_icon_size, PopupIconSize::Medium);
    assert_eq!(settings.animation, AnimationSettings::default());
    assert!(settings.extra.is_empty());

    let saved = serde_json::to_string_pretty(&settings).unwrap();
    let reloaded: AppSettings = serde_json::from_str(&saved).unwrap();
    assert_eq!(reloaded, settings);
    assert_eq!(reloaded.schema_version, 1);

    let saved_value = json_value(&saved);
    assert!(saved_value["animation"].is_object());
    assert_eq!(saved_value["theme"], json!(0));
    assert_eq!(saved_value["popupIconSize"], json!(1));
}

#[test]
fn unknown_properties_survive_load_and_save_at_every_level() {
    let folders_text = r#"{
        "schemaVersion": 2,
        "futureTop": {"nested": [1, 2, 3]},
        "folders": [
            {
                "id": "f1",
                "name": "Folder",
                "futureFolder": "keep me",
                "items": [
                    {"id": "i1", "displayName": "Item", "futureItem": 42}
                ]
            }
        ]
    }"#;
    let config: FoldersConfiguration = serde_json::from_str(folders_text).unwrap();
    assert_eq!(config.folders[0].name, "Folder");
    assert_eq!(config.folders[0].items[0].display_name, "Item");
    assert_eq!(config.extra["futureTop"], json!({"nested": [1, 2, 3]}));
    assert_eq!(config.folders[0].extra["futureFolder"], json!("keep me"));
    assert_eq!(config.folders[0].items[0].extra["futureItem"], json!(42));

    let saved = serde_json::to_string(&config).unwrap();
    let value = json_value(&saved);
    assert_eq!(value["futureTop"], json!({"nested": [1, 2, 3]}));
    assert_eq!(value["folders"][0]["futureFolder"], json!("keep me"));
    assert_eq!(value["folders"][0]["items"][0]["futureItem"], json!(42));
    assert_eq!(value["folders"][0]["name"], json!("Folder"));
    let reloaded: FoldersConfiguration = serde_json::from_str(&saved).unwrap();
    assert_eq!(reloaded, config);

    let settings_text = r#"{
        "schemaVersion": 2,
        "popupColumns": 4,
        "futureSetting": true,
        "animation": {"futureAnimation": ["x"], "shimmer": false}
    }"#;
    let settings: AppSettings = serde_json::from_str(settings_text).unwrap();
    assert_eq!(settings.extra["futureSetting"], json!(true));
    assert_eq!(settings.animation.extra["futureAnimation"], json!(["x"]));
    assert!(!settings.animation.shimmer);

    let saved = serde_json::to_string(&settings).unwrap();
    let value = json_value(&saved);
    assert_eq!(value["futureSetting"], json!(true));
    assert_eq!(value["animation"]["futureAnimation"], json!(["x"]));
    assert_eq!(value["animation"]["shimmer"], json!(false));
    let reloaded: AppSettings = serde_json::from_str(&saved).unwrap();
    assert_eq!(reloaded, settings);
}

#[test]
fn unknown_numeric_enum_values_are_kept() {
    let folders_text = r#"{
        "schemaVersion": 2,
        "folders": [
            {
                "id": "f1",
                "size": 9,
                "style": 4,
                "items": [{"id": "i1", "type": 77}]
            }
        ]
    }"#;
    let config: FoldersConfiguration = serde_json::from_str(folders_text).unwrap();
    assert_eq!(config.folders[0].size, FolderSize::Unknown(9));
    assert_eq!(config.folders[0].style, FolderStyle::Unknown(4));
    assert_eq!(
        config.folders[0].items[0].item_type,
        FolderItemType::Unknown(77)
    );

    let saved = serde_json::to_string(&config).unwrap();
    let value = json_value(&saved);
    assert_eq!(value["folders"][0]["size"], json!(9));
    assert_eq!(value["folders"][0]["style"], json!(4));
    assert_eq!(value["folders"][0]["items"][0]["type"], json!(77));
    let reloaded: FoldersConfiguration = serde_json::from_str(&saved).unwrap();
    assert_eq!(reloaded, config);

    let settings_text = r#"{"schemaVersion": 2, "theme": 8, "popupIconSize": 5}"#;
    let settings: AppSettings = serde_json::from_str(settings_text).unwrap();
    assert_eq!(settings.theme, AppTheme::Unknown(8));
    assert_eq!(settings.popup_icon_size, PopupIconSize::Unknown(5));
    let saved = serde_json::to_string(&settings).unwrap();
    let value = json_value(&saved);
    assert_eq!(value["theme"], json!(8));
    assert_eq!(value["popupIconSize"], json!(5));
    let reloaded: AppSettings = serde_json::from_str(&saved).unwrap();
    assert_eq!(reloaded, settings);
}

#[test]
fn empty_objects_take_csharp_defaults() {
    let config: FoldersConfiguration = serde_json::from_str("{}").unwrap();
    assert_eq!(config.schema_version, 2);
    assert!(config.folders.is_empty());

    let folder: FolderDef = serde_json::from_str(r#"{"name": "Only A Name"}"#).unwrap();
    assert_eq!(folder.name, "Only A Name");
    assert_eq!(folder.id.len(), 32);
    assert!(
        folder
            .id
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    assert_eq!(folder.color_a, "#64D5FD");
    assert_eq!(folder.color_b, "#1F9DFB");
    assert_eq!(folder.glyph, "Folder");
    assert_eq!(folder.size, FolderSize::Medium);
    assert_eq!(folder.style, FolderStyle::Solid);
    assert_eq!(folder.custom_icon_path, None);
    assert_eq!((folder.x, folder.y), (0, 0));
    assert!(folder.is_visible);
    assert!(folder.items.is_empty());

    let other: FolderDef = serde_json::from_str("{}").unwrap();
    assert_ne!(folder.id, other.id);

    let item: FolderItem = serde_json::from_str("{}").unwrap();
    assert_eq!(item.id.len(), 32);
    assert_eq!(item.item_type, FolderItemType::Shortcut);
    assert_eq!(item.display_name, "");
    assert_eq!(item.target_path, "");
    assert_eq!(item.shortcut_path, None);
    assert_eq!(item.arguments, None);
    assert_eq!(item.working_directory, None);
    assert_eq!(item.icon_location, None);
    assert_eq!(item.icon_index, 0);
    assert_eq!(item.aumid, None);
    assert_eq!(item.custom_icon_path, None);

    let settings: AppSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(settings, AppSettings::default());
    assert_eq!(settings.schema_version, AppSettings::CURRENT_SCHEMA_VERSION);
}
