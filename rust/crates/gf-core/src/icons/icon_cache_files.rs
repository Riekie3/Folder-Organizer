//! Port of `Icons/IconCacheFiles.cs`.
//!
//! Names of the icons saved on disk. A saved icon can be the only copy left,
//! for example when the shortcut it was read from has been deleted, so the
//! name of an item's icon must not change between releases.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::model::{FolderItem, FolderItemType};

/// Names of the icons saved on disk.
pub struct IconCacheFiles;

impl IconCacheFiles {
    pub const PREFIX: &str = "v2-";
    const LOW_RESOLUTION_SUFFIX: &str = "-low";

    /// The name an item's saved icon goes by. A chosen picture is added only
    /// when there is one.
    pub fn key(item: &FolderItem) -> String {
        let source = source(item);
        match item.custom_icon_path.as_deref() {
            Some(path) if !path.is_empty() => hash(&format!("{source}:{path}")),
            _ => hash(&source),
        }
    }

    pub fn path_for(cache_dir: &Path, key: &str, low_resolution: bool) -> PathBuf {
        let suffix = if low_resolution {
            Self::LOW_RESOLUTION_SUFFIX
        } else {
            ""
        };
        cache_dir.join(format!("{}{key}{suffix}.png", Self::PREFIX))
    }

    /// Version 1.3.0 saved icons of items without a chosen picture under a
    /// different name. This moves such a file to the current name, unless the
    /// item's shortcut has gone and an earlier icon is still there: 1.3.0 could
    /// then only save a lesser one, so the earlier icon is kept.
    pub fn adopt_version_130_icon(item: &FolderItem, cache_dir: &Path) {
        // Same name in 1.3.0.
        if item
            .custom_icon_path
            .as_deref()
            .is_some_and(|path| !path.is_empty())
        {
            return;
        }

        let old_key = hash(&format!("{}:", source(item)));
        let key = Self::key(item);
        // The file stays where it is and is looked at again next time on any
        // filesystem error.
        let _ = (|| -> io::Result<()> {
            for low_resolution in [false, true] {
                let from = Self::path_for(cache_dir, &old_key, low_resolution);
                if !from.is_file() {
                    continue;
                }

                let has_earlier = Self::path_for(cache_dir, &key, false).is_file()
                    || Self::path_for(cache_dir, &key, true).is_file();
                let shortcut_gone = item
                    .shortcut_path
                    .as_deref()
                    .is_some_and(|path| !path.is_empty() && !Path::new(path).is_file());
                if has_earlier && shortcut_gone {
                    fs::remove_file(&from)?;
                    continue;
                }

                // Only one of the two sizes may remain, or the older one could be picked up first.
                match fs::remove_file(Self::path_for(cache_dir, &key, !low_resolution)) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
                fs::rename(&from, Self::path_for(cache_dir, &key, low_resolution))?;
            }
            Ok(())
        })();
    }
}

fn source(item: &FolderItem) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}",
        type_name(item.item_type),
        item.target_path,
        item.shortcut_path.as_deref().unwrap_or(""),
        item.aumid.as_deref().unwrap_or(""),
        item.icon_location.as_deref().unwrap_or(""),
        item.icon_index,
    )
}

/// C# `item.Type.ToString()`: the enum name, or the number for a value a newer
/// build wrote.
fn type_name(item_type: FolderItemType) -> String {
    match item_type {
        FolderItemType::Shortcut => "Shortcut".to_owned(),
        FolderItemType::Executable => "Executable".to_owned(),
        FolderItemType::StoreApp => "StoreApp".to_owned(),
        FolderItemType::File => "File".to_owned(),
        FolderItemType::Folder => "Folder".to_owned(),
        FolderItemType::Url => "Url".to_owned(),
        FolderItemType::Unknown(number) => number.to_string(),
    }
}

/// First 16 characters of the uppercase hex SHA-256 of the UTF-8 source.
fn hash(source: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let digest = Sha256::digest(source.as_bytes());
    let mut key = String::with_capacity(16);
    for &byte in &digest[..8] {
        key.push(HEX[(byte >> 4) as usize] as char);
        key.push(HEX[(byte & 0x0f) as usize] as char);
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _temp: tempfile::TempDir,
        dir: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let dir = temp.path().to_path_buf();
            Self { _temp: temp, dir }
        }

        fn item(&self, shortcut_exists: bool) -> FolderItem {
            let shortcut = self.dir.join("Game.url");
            if shortcut_exists {
                fs::write(&shortcut, "x").unwrap();
            }
            FolderItem {
                item_type: FolderItemType::Url,
                target_path: "steam://rungameid/1".to_owned(),
                shortcut_path: Some(shortcut.to_string_lossy().into_owned()),
                ..FolderItem::default()
            }
        }

        fn save(&self, key: &str, low_resolution: bool, content: &str) {
            fs::write(
                IconCacheFiles::path_for(&self.dir, key, low_resolution),
                content,
            )
            .unwrap();
        }

        fn saved(&self, item: &FolderItem) -> Option<String> {
            let key = IconCacheFiles::key(item);
            let existing: Vec<String> = [false, true]
                .into_iter()
                .map(|low| IconCacheFiles::path_for(&self.dir, &key, low))
                .filter(|path| path.is_file())
                .map(|path| fs::read_to_string(path).unwrap())
                .collect();
            assert!(existing.len() <= 1, "both sizes of {key} are saved");
            existing.into_iter().next()
        }
    }

    fn version_130_key(item: &FolderItem) -> String {
        hash(&format!("{}:", source(item)))
    }

    // ----- IconCacheFilesTests -----

    // Saved icons may be the only copy left, so this naming must not change. If this fails, do not just update it.
    #[test]
    fn key_without_a_chosen_picture_keeps_the_naming_used_before_130() {
        let item = FolderItem {
            item_type: FolderItemType::Url,
            target_path: "steam://rungameid/1".to_owned(),
            shortcut_path: Some(r"C:\Desktop\Game.url".to_owned()),
            ..FolderItem::default()
        };

        assert_eq!(IconCacheFiles::key(&item), "4600D49FA70EF154");
        assert_eq!(
            hash(r"Url:steam://rungameid/1:C:\Desktop\Game.url:::0"),
            "4600D49FA70EF154"
        );
    }

    #[test]
    fn key_changes_with_the_chosen_picture() {
        let mut item = FolderItem {
            target_path: "a.exe".to_owned(),
            ..FolderItem::default()
        };
        let plain = IconCacheFiles::key(&item);

        item.custom_icon_path = Some("picture.png".to_owned());

        assert_ne!(plain, IconCacheFiles::key(&item));
    }

    #[test]
    fn adopt_shortcut_gone_keeps_the_earlier_icon() {
        let fixture = Fixture::new();
        let item = fixture.item(false);
        fixture.save(&IconCacheFiles::key(&item), false, "real");
        fixture.save(&version_130_key(&item), true, "blank");

        IconCacheFiles::adopt_version_130_icon(&item, &fixture.dir);

        assert_eq!(fixture.saved(&item).as_deref(), Some("real"));
        assert!(!IconCacheFiles::path_for(&fixture.dir, &version_130_key(&item), true).exists());
    }

    #[test]
    fn adopt_shortcut_present_takes_the_newer_icon_even_in_the_other_size() {
        let fixture = Fixture::new();
        let item = fixture.item(true);
        fixture.save(&IconCacheFiles::key(&item), false, "older");
        fixture.save(&version_130_key(&item), true, "newer");

        IconCacheFiles::adopt_version_130_icon(&item, &fixture.dir);

        assert_eq!(fixture.saved(&item).as_deref(), Some("newer"));
    }

    #[test]
    fn adopt_only_a_version_130_icon_keeps_it_even_with_the_shortcut_gone() {
        let fixture = Fixture::new();
        let item = fixture.item(false);
        fixture.save(&version_130_key(&item), false, "only");

        IconCacheFiles::adopt_version_130_icon(&item, &fixture.dir);

        assert_eq!(fixture.saved(&item).as_deref(), Some("only"));
    }

    #[test]
    fn adopt_nothing_from_130_leaves_the_earlier_icon() {
        let fixture = Fixture::new();
        let item = fixture.item(true);
        fixture.save(&IconCacheFiles::key(&item), false, "real");

        IconCacheFiles::adopt_version_130_icon(&item, &fixture.dir);

        assert_eq!(fixture.saved(&item).as_deref(), Some("real"));
    }

    // ----- Extras -----

    #[test]
    fn path_for_uses_the_v2_prefix_and_low_suffix() {
        let dir = Path::new(r"C:\cache");
        assert_eq!(
            IconCacheFiles::path_for(dir, "abc123", false),
            PathBuf::from(r"C:\cache\v2-abc123.png")
        );
        assert_eq!(
            IconCacheFiles::path_for(dir, "abc123", true),
            PathBuf::from(r"C:\cache\v2-abc123-low.png")
        );
    }

    #[test]
    fn empty_or_missing_chosen_picture_uses_the_plain_source() {
        let plain = FolderItem {
            target_path: "a.exe".to_owned(),
            ..FolderItem::default()
        };
        let empty = FolderItem {
            custom_icon_path: Some(String::new()),
            ..plain.clone()
        };
        assert_eq!(IconCacheFiles::key(&plain), IconCacheFiles::key(&empty));
    }

    #[test]
    fn adopt_with_a_chosen_picture_leaves_version_130_files_alone() {
        let fixture = Fixture::new();
        let mut item = fixture.item(true);
        item.custom_icon_path = Some("picture.png".to_owned());
        fixture.save(&version_130_key(&item), false, "old");

        IconCacheFiles::adopt_version_130_icon(&item, &fixture.dir);

        assert!(IconCacheFiles::path_for(&fixture.dir, &version_130_key(&item), false).is_file());
        assert!(
            !IconCacheFiles::path_for(&fixture.dir, &IconCacheFiles::key(&item), false).exists()
        );
    }

    #[test]
    fn unknown_item_type_uses_its_number_like_csharp_tostring() {
        let item = FolderItem {
            item_type: FolderItemType::Unknown(42),
            target_path: "x".to_owned(),
            ..FolderItem::default()
        };
        assert_eq!(IconCacheFiles::key(&item), hash("42:x::::0"));
    }
}
