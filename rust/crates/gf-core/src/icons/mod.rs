//! Icon handling (port of `Core/Icons`).
//!
//! R1.3 brings `ItemIconFiles::delete_copy`, which `FolderManager` calls when
//! removing items or folders. The rest of the module (`ItemIconFiles::store`,
//! `IconAnalysis`, `IconCacheFiles`) is filled in R1.7.

mod item_icon_files;

pub use item_icon_files::ItemIconFiles;
