//! Pure logic for the Rust rebuild: models, storage, layout, glass maths, backup and updates.
//!
//! This crate never depends on Windows APIs or the other workspace crates.

pub mod backup;
pub mod config;
pub mod folders;
pub mod glass;
pub mod icons;
pub mod identity;
pub mod launch;
pub mod layout;
pub mod log;
pub mod model;
pub mod popup;
pub mod recovery;
pub mod storage;
pub mod updates;
