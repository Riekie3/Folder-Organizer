//! Port of `Backup/BackupManifest.cs`.

use serde::{Deserialize, Serialize};

use super::CaseInsensitiveMap;
use super::clock::utc_now_iso8601;

/// The manifest inside a backup ZIP: what made it, what schema it uses, the
/// monitors it was exported from, checksums of every file, and which archive
/// entry holds each folder picture / item icon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupManifest {
    pub app_version: String,
    pub schema_version: i32,
    /// `DateTime.UtcNow` as an ISO 8601 UTC string (kept as text so any
    /// timestamp written by C# or another tool survives a round trip).
    pub created_at: String,
    pub machine_name: String,
    pub monitors: Vec<String>,
    pub file_checksums: CaseInsensitiveMap<String>,
    /// Folder id → archive entry holding the picture the folder shows. Empty
    /// for drawn folders.
    pub folder_icons: CaseInsensitiveMap<String>,
    /// Item id → archive entry holding the icon the user chose for that item.
    /// Empty when no item has one.
    pub item_icons: CaseInsensitiveMap<String>,
}

impl BackupManifest {
    /// The newest schema this version reads. A backup is written as version 1
    /// unless it holds item icons (version 2), so a backup without them still
    /// opens in earlier releases.
    pub const CURRENT_SCHEMA_VERSION: i32 = 2;

    /// Schema of a backup that carries item icons.
    pub const ITEM_ICONS_SCHEMA_VERSION: i32 = 2;
}

impl Default for BackupManifest {
    fn default() -> Self {
        Self {
            app_version: "0.6.0".to_owned(),
            schema_version: Self::CURRENT_SCHEMA_VERSION,
            created_at: utc_now_iso8601(),
            machine_name: machine_name(),
            monitors: Vec::new(),
            file_checksums: CaseInsensitiveMap::new(),
            folder_icons: CaseInsensitiveMap::new(),
            item_icons: CaseInsensitiveMap::new(),
        }
    }
}

/// C# `Environment.MachineName`.
pub(crate) fn machine_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_csharp_initializers() {
        let manifest = BackupManifest::default();
        assert_eq!(manifest.app_version, "0.6.0");
        assert_eq!(
            manifest.schema_version,
            BackupManifest::CURRENT_SCHEMA_VERSION
        );
        assert_eq!(manifest.schema_version, 2);
        assert_eq!(manifest.item_icons.len(), 0);
        assert_eq!(manifest.created_at.len(), 28);
        assert!(manifest.created_at.ends_with('Z'));
        assert_eq!(manifest.machine_name, machine_name());
    }

    #[test]
    fn missing_properties_take_defaults_and_unknown_ones_are_ignored() {
        let manifest: BackupManifest =
            serde_json::from_str(r#"{"appVersion":"1.4.0","schemaVersion":2,"unknown":true}"#)
                .unwrap();
        assert_eq!(manifest.app_version, "1.4.0");
        assert_eq!(manifest.schema_version, 2);
        assert!(manifest.monitors.is_empty());
        assert!(manifest.file_checksums.is_empty());
        assert!(manifest.folder_icons.is_empty());
        assert!(manifest.item_icons.is_empty());
    }
}
