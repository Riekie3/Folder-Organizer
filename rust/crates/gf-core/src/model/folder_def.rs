//! Port of `Models/FolderDef.cs`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::folder_item::FolderItem;
use super::folder_palette::FolderPalette;
use super::new_id;

/// Tile size of a desktop folder (`FolderSize`). Written as a number in JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(into = "i32", from = "i32")]
#[repr(i32)]
pub enum FolderSize {
    Small = 0,
    #[default]
    Medium = 1,
    Large = 2,
    /// A number written by a newer build or by hand; kept as-is so a save never changes it.
    Unknown(i32),
}

impl From<FolderSize> for i32 {
    fn from(value: FolderSize) -> Self {
        match value {
            FolderSize::Small => 0,
            FolderSize::Medium => 1,
            FolderSize::Large => 2,
            FolderSize::Unknown(number) => number,
        }
    }
}

impl From<i32> for FolderSize {
    fn from(number: i32) -> Self {
        match number {
            0 => Self::Small,
            1 => Self::Medium,
            2 => Self::Large,
            other => Self::Unknown(other),
        }
    }
}

/// How the folder art is drawn (`FolderStyle`). Written as a number in JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(into = "i32", from = "i32")]
#[repr(i32)]
pub enum FolderStyle {
    /// Solid coloured folder with a white glyph (reference 1). The default.
    #[default]
    Solid = 0,
    /// Coloured back with a frosted front flap and a soft glow (reference 4).
    Glass = 1,
    /// A number written by a newer build or by hand; kept as-is so a save never changes it.
    Unknown(i32),
}

impl From<FolderStyle> for i32 {
    fn from(value: FolderStyle) -> Self {
        match value {
            FolderStyle::Solid => 0,
            FolderStyle::Glass => 1,
            FolderStyle::Unknown(number) => number,
        }
    }
}

impl From<i32> for FolderStyle {
    fn from(number: i32) -> Self {
        match number {
            0 => Self::Solid,
            1 => Self::Glass,
            other => Self::Unknown(other),
        }
    }
}

/// A folder tile on the desktop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FolderDef {
    pub id: String,
    pub name: String,
    pub color_a: String,
    pub color_b: String,
    pub glyph: String,
    pub size: FolderSize,
    pub style: FolderStyle,
    /// A picture the user chose to show instead of the drawn folder: the app's
    /// own copy of it, never the original file. `None` draws the folder.
    pub custom_icon_path: Option<String>,
    pub x: i32,
    pub y: i32,
    pub is_visible: bool,
    pub items: Vec<FolderItem>,
    /// Unknown properties from a loaded file, written back unchanged.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for FolderDef {
    fn default() -> Self {
        Self {
            id: new_id(),
            name: "New Folder".to_owned(),
            color_a: FolderPalette::DEFAULT.front.to_owned(),
            color_b: FolderPalette::DEFAULT.back.to_owned(),
            glyph: "Folder".to_owned(),
            size: FolderSize::Medium,
            style: FolderStyle::Solid,
            custom_icon_path: None,
            x: 0,
            y: 0,
            is_visible: true,
            items: Vec::new(),
            extra: Map::new(),
        }
    }
}

impl FolderDef {
    pub fn find_item(&self, item_id: &str) -> Option<&FolderItem> {
        self.items.iter().find(|item| item.id == item_id)
    }

    pub fn find_item_mut(&mut self, item_id: &str) -> Option<&mut FolderItem> {
        self.items.iter_mut().find(|item| item.id == item_id)
    }
}
