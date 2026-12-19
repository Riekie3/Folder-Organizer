//! Data models shared by storage, layout, UI and backup.
//!
//! Port of `src/GlassFolders.Core/Models/*.cs`. JSON follows plan section 5.2:
//! camelCase property names, enums written as numbers, missing properties take
//! the C# defaults, and unknown properties are kept in an `extra` map so a load
//! and save never drops them.

mod animation_settings;
mod app_settings;
mod folder_def;
mod folder_item;
mod folder_palette;
mod glass_appearance;
mod log_level_setting;

pub use animation_settings::{AnimationCategory, AnimationSettings};
pub use app_settings::{AppSettings, AppTheme, PopupIconSize};
pub use folder_def::{FolderDef, FolderSize, FolderStyle};
pub use folder_item::{FolderItem, FolderItemType};
pub use folder_palette::{FolderColor, FolderPalette};
pub use glass_appearance::GlassAppearance;
pub use log_level_setting::LogLevelSetting;

/// A new identifier in the same shape as C# `Guid.NewGuid().ToString("N")`:
/// 32 lowercase hexadecimal digits without dashes.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
