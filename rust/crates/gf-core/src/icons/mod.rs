//! Icon handling (port of `Core/Icons`).
//!
//! `IconAnalysis` measures what a shell icon really contains, `IconCacheFiles`
//! names the saved icon copies so they stay stable across releases, and
//! `ItemIconFiles` stores the app's own copies of chosen item pictures.

mod icon_analysis;
mod icon_cache_files;
mod item_icon_files;

pub use icon_analysis::IconAnalysis;
pub use icon_cache_files::IconCacheFiles;
pub use item_icon_files::{ItemIconFiles, ItemIconStoreError};
