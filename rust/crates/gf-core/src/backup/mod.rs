//! Backup and restore (port of `Core/Backup/*.cs`).
//!
//! Portable ZIP backups hold `folders.json`, `settings.json`, optional icon
//! cache files (`icons/*`), folder pictures (`folder-icons/<key><ext>`), item
//! icons (`item-icons/<key><ext>`) and a `manifest.json` with schema version
//! and SHA-256 checksums. Schema 1 is written unless item icons are present
//! (then schema 2), so older releases can open backups without item icons.

pub(crate) mod clock;

mod backup_service;
mod case_insensitive_map;
mod import_planner;
mod manifest;
mod path_relinker;
mod zip_safety;

#[cfg(test)]
mod tests;

pub use backup_service::BackupService;
pub use case_insensitive_map::CaseInsensitiveMap;
pub use import_planner::{FolderPicture, ImportMode, ImportPlan, ImportPlanner};
pub use manifest::BackupManifest;
pub use path_relinker::PathRelinker;
pub use zip_safety::ZipSafety;

use std::fmt;
use std::io;

/// Why a backup, import or restore step failed.
#[derive(Debug)]
pub enum BackupError {
    /// C#'s `InvalidOperationException`: a rejected archive, unsupported
    /// schema, checksum mismatch, or a file whose contents cannot be parsed.
    InvalidOperation(String),
    /// A file system or compressed-stream error (C#'s IO exceptions).
    Io(io::Error),
}

impl BackupError {
    pub(crate) fn invalid_operation(message: impl Into<String>) -> Self {
        Self::InvalidOperation(message.into())
    }
}

impl fmt::Display for BackupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidOperation(message) => f.write_str(message),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for BackupError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidOperation(_) => None,
            Self::Io(error) => Some(error),
        }
    }
}

impl From<io::Error> for BackupError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<zip::result::ZipError> for BackupError {
    fn from(error: zip::result::ZipError) -> Self {
        match error {
            zip::result::ZipError::Io(error) => Self::Io(error),
            other => Self::InvalidOperation(format!("Invalid backup archive: {other}")),
        }
    }
}

/// `StringComparison.OrdinalIgnoreCase` for the identifiers and archive names
/// this module compares (ASCII hex ids and file names, plus folder names).
pub(crate) fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}
