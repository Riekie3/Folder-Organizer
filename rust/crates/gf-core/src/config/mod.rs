//! Configuration structures, paths and file handling.
//!
//! Port of `GlassFolders.Core.Config` (`AppPaths.cs`, `ConfigurationManager.cs`,
//! `FoldersConfiguration.cs`).

mod app_paths;
mod configuration_manager;
mod null_tolerant;

pub use app_paths::AppPaths;
pub use configuration_manager::ConfigurationManager;
pub(crate) use null_tolerant::{parse_folders, parse_layout, parse_settings};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::model::FolderDef;

/// Top-level serialized structure for folders storage.
///
/// Schema 2 replaced the old preset colours with the reference palette.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FoldersConfiguration {
    pub schema_version: i32,
    pub folders: Vec<FolderDef>,
    /// Unknown properties kept from a loaded file so a save does not drop them.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl FoldersConfiguration {
    pub const CURRENT_SCHEMA_VERSION: i32 = 2;
}

impl Default for FoldersConfiguration {
    fn default() -> Self {
        Self {
            schema_version: Self::CURRENT_SCHEMA_VERSION,
            folders: Vec::new(),
            extra: Map::new(),
        }
    }
}
