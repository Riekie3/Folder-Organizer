//! Port of `Poc/TileLayout.cs`.
//!
//! Saved desktop positions in physical screen pixels (`poc-layout-{hostKind}.json`):
//! `{ "schemaVersion": 2, "tiles": [ { "id", "x", "y" } ] }`.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::parse_layout;
use crate::storage::{self, FileReplacer, StdFileReplacer};

/// Schema 2: a position is the top-left of the folder window drawn since Stage 3,
/// which is larger than before. Version 1 positions are moved once so each
/// folder keeps its centre (that move lives in `PocController::migrate_layout_to_v2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TileLayout {
    pub schema_version: i32,
    pub tiles: Vec<TilePlacement>,
    /// Unknown properties from a loaded file, written back unchanged.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl TileLayout {
    pub const CURRENT_SCHEMA_VERSION: i32 = 2;

    pub fn find(&self, id: &str) -> Option<&TilePlacement> {
        self.tiles.iter().find(|tile| tile.id == id)
    }

    pub fn set(&mut self, id: &str, x: i32, y: i32) {
        match self.tiles.iter_mut().find(|tile| tile.id == id) {
            Some(tile) => {
                tile.x = x;
                tile.y = y;
            }
            None => self.tiles.push(TilePlacement {
                id: id.to_owned(),
                x,
                y,
                ..TilePlacement::default()
            }),
        }
    }

    /// Forgets a folder's saved position, so deleting a folder doesn't leave a
    /// stale entry behind.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.tiles.len();
        self.tiles.retain(|tile| tile.id != id);
        self.tiles.len() != before
    }
}

impl Default for TileLayout {
    fn default() -> Self {
        Self {
            schema_version: Self::CURRENT_SCHEMA_VERSION,
            tiles: Vec::new(),
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TilePlacement {
    pub id: String,
    pub x: i32,
    pub y: i32,
    /// Unknown properties from a loaded file, written back unchanged.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for TilePlacement {
    fn default() -> Self {
        Self {
            id: String::new(),
            x: 0,
            y: 0,
            extra: Map::new(),
        }
    }
}

pub struct TileLayoutStore {
    path: PathBuf,
    replacer: Box<dyn FileReplacer>,
}

impl TileLayoutStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self::with_replacer(path, Box::new(StdFileReplacer))
    }

    /// Like [`TileLayoutStore::new`] but with an explicit atomic-swap
    /// implementation (the app passes `gf-win`'s `ReplaceFileW` replacer).
    pub fn with_replacer(path: impl Into<PathBuf>, replacer: Box<dyn FileReplacer>) -> Self {
        Self {
            path: path.into(),
            replacer,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> TileLayout {
        match storage::read_with_fallback(&self.path, is_valid_layout_json) {
            Some(text) => parse_layout(&text).unwrap_or_default(),
            None => TileLayout::default(),
        }
    }

    pub fn save(&self, layout: &TileLayout) -> io::Result<()> {
        let json = serde_json::to_string_pretty(layout)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        storage::write_all_text_with(&self.path, &json, self.replacer.as_ref())
    }
}

fn is_valid_layout_json(text: &str) -> bool {
    parse_layout(text).is_ok_and(|layout| layout.schema_version >= 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn set_adds_then_updates_one_placement() {
        let mut layout = TileLayout::default();

        layout.set("work", 100, 200);
        layout.set("work", 300, 400);

        assert_eq!(layout.tiles.len(), 1);
        let placement = &layout.tiles[0];
        assert_eq!(placement.id, "work");
        assert_eq!((placement.x, placement.y), (300, 400));
    }

    #[test]
    fn remove_forgets_only_the_deleted_folder() {
        let mut layout = TileLayout::default();
        layout.set("work", 100, 200);
        layout.set("games", 300, 400);

        assert!(layout.remove("work"));

        assert!(layout.find("work").is_none());
        assert!(layout.find("games").is_some());
        assert!(!layout.remove("work"));
    }

    // The five TileLayoutStore tests from C# StorageTests.

    #[test]
    fn layout_round_trips() {
        let temp = tempfile::tempdir().unwrap();
        let store = TileLayoutStore::new(temp.path().join("layout.json"));
        let mut layout = TileLayout::default();
        layout.set("work", 100, 200);
        layout.set("games", -1500, 40);
        layout.set("work", 110, 210);
        store.save(&layout).unwrap();

        let loaded = store.load();
        assert_eq!(loaded.tiles.len(), 2);
        let work = loaded.find("work").unwrap();
        assert_eq!((work.x, work.y), (110, 210));
        assert_eq!(loaded.find("games").unwrap().x, -1500);
    }

    #[test]
    fn corrupt_layout_recovers_from_backup() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("layout.json");
        let store = TileLayoutStore::new(&path);
        let mut layout = TileLayout::default();
        layout.set("work", 1, 2);
        store.save(&layout).unwrap();
        layout.set("work", 3, 4);
        store.save(&layout).unwrap();
        fs::write(&path, "{ not json").unwrap();

        assert_eq!(store.load().find("work").unwrap().x, 1);
    }

    #[test]
    fn corrupt_layout_without_valid_backup_returns_empty_layout() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("layout.json");
        let store = TileLayoutStore::new(&path);
        fs::write(&path, "{ invalid json").unwrap();
        fs::write(temp.path().join("layout.json.bak"), "{ also invalid").unwrap();

        let loaded = store.load();
        assert!(loaded.tiles.is_empty());
        assert_eq!(loaded.schema_version, TileLayout::CURRENT_SCHEMA_VERSION);
    }

    #[test]
    fn layout_with_zero_schema_version_is_rejected_and_falls_back() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("layout.json");
        let store = TileLayoutStore::new(&path);
        let mut layout = TileLayout::default();
        layout.set("work", 42, 84);
        store.save(&layout).unwrap();
        layout.set("work", 43, 85);
        store.save(&layout).unwrap(); // now .bak has work at (42, 84)

        // Overwrite main with invalid schemaVersion 0.
        fs::write(&path, r#"{"schemaVersion": 0, "tiles": []}"#).unwrap();

        let loaded = store.load();
        assert_eq!(loaded.tiles.len(), 1);
        assert_eq!(loaded.find("work").unwrap().x, 42);
    }

    #[test]
    fn missing_layout_gives_empty() {
        let temp = tempfile::tempdir().unwrap();
        assert!(
            TileLayoutStore::new(temp.path().join("none.json"))
                .load()
                .tiles
                .is_empty()
        );
    }

    #[test]
    fn saved_layout_json_has_the_csharp_shape_and_no_bom() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("layout.json");
        let store = TileLayoutStore::new(&path);
        let mut layout = TileLayout::default();
        layout.set("work", 100, 200);
        layout.set("games", -1500, 40);
        store.save(&layout).unwrap();

        let bytes = fs::read(&path).unwrap();
        assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["schemaVersion"], 2);
        let tiles = value["tiles"].as_array().unwrap();
        assert_eq!(tiles.len(), 2);
        let keys: Vec<&str> = tiles[0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["id", "x", "y"]);
        assert_eq!(tiles[0]["id"], "work");
        assert_eq!(tiles[0]["x"], 100);
        assert_eq!(tiles[0]["y"], 200);
        assert_eq!(tiles[1]["x"], -1500);
        // Written indented, not on one line.
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("\n  \"schemaVersion\": 2"));
    }

    #[test]
    fn missing_schema_version_takes_the_current_default_on_load() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("layout.json");
        fs::write(&path, r#"{"tiles":[{"id":"work","x":1,"y":2}]}"#).unwrap();

        let loaded = TileLayoutStore::new(&path).load();

        assert_eq!(loaded.schema_version, TileLayout::CURRENT_SCHEMA_VERSION);
        assert_eq!(loaded.find("work").unwrap().x, 1);
    }

    #[test]
    fn unknown_layout_properties_survive_a_load_and_save() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("layout.json");
        fs::write(
            &path,
            r#"{"schemaVersion":2,"futureSetting":true,"tiles":[{"id":"work","x":1,"y":2,"pinned":1}]}"#,
        )
        .unwrap();
        let store = TileLayoutStore::new(&path);

        let layout = store.load();
        store.save(&layout).unwrap();

        let value: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["futureSetting"], true);
        assert_eq!(value["tiles"][0]["pinned"], 1);
        assert_eq!(value["tiles"][0]["id"], "work");
    }

    #[test]
    fn store_reports_its_path() {
        let store = TileLayoutStore::new(r"C:\Temp\poc-layout-owned.json");
        assert_eq!(store.path(), Path::new(r"C:\Temp\poc-layout-owned.json"));
    }
}
