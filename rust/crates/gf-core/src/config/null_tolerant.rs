//! Parsing that accepts `null` where a value is expected.
//!
//! C# reads `"glyph": null` without complaint, but serde rejects the whole
//! document. Losing every folder over one empty value is far worse than using
//! that property's default, so a document that fails to parse is tried again
//! with those nulls treated as missing. Unknown properties are left alone.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::FoldersConfiguration;
use crate::layout::TileLayout;
use crate::layout::TilePlacement;
use crate::model::{AnimationSettings, AppSettings, FolderDef, FolderItem};

pub fn parse_folders(text: &str) -> serde_json::Result<FoldersConfiguration> {
    parse(text, |root| {
        drop_known_nulls::<FoldersConfiguration>(root);
        for_each_entry(root, "folders", |folder| {
            drop_known_nulls::<FolderDef>(folder);
            for_each_entry(folder, "items", drop_known_nulls::<FolderItem>);
        });
    })
}

pub fn parse_settings(text: &str) -> serde_json::Result<AppSettings> {
    parse(text, |root| {
        drop_known_nulls::<AppSettings>(root);
        if let Some(Value::Object(animation)) = root.get_mut("animation") {
            drop_known_nulls::<AnimationSettings>(animation);
        }
    })
}

pub fn parse_layout(text: &str) -> serde_json::Result<TileLayout> {
    parse(text, |root| {
        drop_known_nulls::<TileLayout>(root);
        for_each_entry(root, "tiles", drop_known_nulls::<TilePlacement>);
    })
}

fn parse<T: DeserializeOwned>(
    text: &str,
    clean: impl FnOnce(&mut Map<String, Value>),
) -> serde_json::Result<T> {
    let error = match serde_json::from_str(text) {
        Ok(parsed) => return Ok(parsed),
        Err(error) => error,
    };
    let Ok(Value::Object(mut root)) = serde_json::from_str(text) else {
        return Err(error);
    };
    clean(&mut root);
    serde_json::from_value(Value::Object(root))
}

/// Removes the null properties of `object` that `T` knows by name.
fn drop_known_nulls<T: Default + Serialize>(object: &mut Map<String, Value>) {
    let Ok(Value::Object(known)) = serde_json::to_value(T::default()) else {
        return;
    };
    object.retain(|name, value| !(value.is_null() && known.contains_key(name)));
}

/// Runs `visit` on every object in the array `name`, dropping null entries.
fn for_each_entry(
    object: &mut Map<String, Value>,
    name: &str,
    mut visit: impl FnMut(&mut Map<String, Value>),
) {
    if let Some(Value::Array(entries)) = object.get_mut(name) {
        entries.retain(|entry| !entry.is_null());
        for entry in entries.iter_mut().filter_map(Value::as_object_mut) {
            visit(entry);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_values_use_defaults_and_keep_everything_else() {
        let config = parse_folders(
            r#"{"schemaVersion":2,"folders":[
                {"id":"mine","name":"My own folder","glyph":null,"future":null,
                 "items":[{"id":"a","displayName":null,"targetPath":"notepad.exe","arguments":null},null]},
                {"id":"empty","name":null,"items":null},
                null
            ]}"#,
        )
        .unwrap();

        assert_eq!(config.folders.len(), 2);
        let mine = &config.folders[0];
        assert_eq!(mine.id, "mine");
        assert_eq!(mine.name, "My own folder");
        assert_eq!(mine.glyph, "Folder");
        assert_eq!(mine.extra.get("future"), Some(&Value::Null));
        assert_eq!(mine.items.len(), 1);
        assert_eq!(mine.items[0].target_path, "notepad.exe");
        assert_eq!(mine.items[0].display_name, "");
        assert_eq!(config.folders[1].name, "New Folder");
        assert!(config.folders[1].items.is_empty());
    }

    #[test]
    fn null_settings_and_layout_values_use_defaults() {
        let settings = parse_settings(
            r#"{"schemaVersion":2,"popupColumns":5,"logLevel":null,"animation":{"tileHover":false,"shimmer":null}}"#,
        )
        .unwrap();
        assert_eq!(settings.popup_columns, 5);
        assert_eq!(settings.log_level, AppSettings::default().log_level);
        assert!(!settings.animation.tile_hover);
        assert!(parse_settings(r#"{"animation":null}"#).is_ok());

        let layout =
            parse_layout(r#"{"schemaVersion":2,"tiles":[{"id":"a","x":5,"y":null},null]}"#)
                .unwrap();
        assert_eq!((layout.tiles.len(), layout.tiles[0].x), (1, 5));
    }

    #[test]
    fn text_that_is_not_a_document_is_still_rejected() {
        for text in ["", "null", "[]", "{ broken", r#"{"folders":"x"}"#] {
            assert!(parse_folders(text).is_err(), "{text}");
        }
    }
}
