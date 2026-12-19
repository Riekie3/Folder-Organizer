//! Port of `Models/FolderItem.cs`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::new_id;

/// What a folder item points at (`FolderItemType`). Written as a number in JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(into = "i32", from = "i32")]
#[repr(i32)]
pub enum FolderItemType {
    #[default]
    Shortcut = 0,
    Executable = 1,
    StoreApp = 2,
    File = 3,
    Folder = 4,
    Url = 5,
    /// A number written by a newer build or by hand; kept as-is so a save never changes it.
    Unknown(i32),
}

impl From<FolderItemType> for i32 {
    fn from(value: FolderItemType) -> Self {
        match value {
            FolderItemType::Shortcut => 0,
            FolderItemType::Executable => 1,
            FolderItemType::StoreApp => 2,
            FolderItemType::File => 3,
            FolderItemType::Folder => 4,
            FolderItemType::Url => 5,
            FolderItemType::Unknown(number) => number,
        }
    }
}

impl From<i32> for FolderItemType {
    fn from(number: i32) -> Self {
        match number {
            0 => Self::Shortcut,
            1 => Self::Executable,
            2 => Self::StoreApp,
            3 => Self::File,
            4 => Self::Folder,
            5 => Self::Url,
            other => Self::Unknown(other),
        }
    }
}

/// One item (app, shortcut, file, folder, URL) stored inside a GlassFolders folder.
///
/// Removing an item from a folder never deletes the underlying file or application.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FolderItem {
    pub id: String,
    #[serde(rename = "type")]
    pub item_type: FolderItemType,
    pub display_name: String,
    pub target_path: String,
    pub shortcut_path: Option<String>,
    pub arguments: Option<String>,
    pub working_directory: Option<String>,
    pub icon_location: Option<String>,
    pub icon_index: i32,
    pub aumid: Option<String>,
    /// A copy of a picture the user chose for this item, kept in the app's own
    /// folder. `None` means the Windows icon.
    pub custom_icon_path: Option<String>,
    /// Unknown properties from a loaded file, written back unchanged.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for FolderItem {
    fn default() -> Self {
        Self {
            id: new_id(),
            item_type: FolderItemType::Shortcut,
            display_name: String::new(),
            target_path: String::new(),
            shortcut_path: None,
            arguments: None,
            working_directory: None,
            icon_location: None,
            icon_index: 0,
            aumid: None,
            custom_icon_path: None,
            extra: Map::new(),
        }
    }
}
