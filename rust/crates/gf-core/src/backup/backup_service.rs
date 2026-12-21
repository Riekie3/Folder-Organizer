//! Port of `Backup/BackupService.cs`.

use std::fs::{self, File};
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::clock::{self, utc_now_ticks};
use super::import_planner::{FolderPicture, ImportMode, ImportPlan};
use super::manifest::BackupManifest;
use super::zip_safety::{ZipSafety, extension_of};
use super::{BackupError, CaseInsensitiveMap, eq_ignore_case};
use crate::config::{AppPaths, ConfigurationManager};
use crate::folders::FolderManager;
use crate::icons::ItemIconFiles;
use crate::model::{AppSettings, FolderItem, new_id};
use crate::storage;

/// Automatic pre-import/pre-reset backups beyond this many are pruned.
const MAX_AUTO_BACKUPS: usize = 10;

/// Portable ZIP backup creation, checksum verification, rolling automatic
/// backups and archive restoration.
pub struct BackupService {
    backups_directory: PathBuf,
    folder_icons_directory: PathBuf,
    item_icons_directory: PathBuf,
}

impl BackupService {
    /// Uses `base_dir`, or the roaming data folder of the running build's
    /// identity when `None`.
    pub fn new(base_dir: Option<&Path>) -> Self {
        let root = match base_dir {
            Some(dir) => dir.to_path_buf(),
            None => AppPaths::resolve().base_app_data_dir().to_path_buf(),
        };
        let service = Self {
            backups_directory: root.join("Backups"),
            folder_icons_directory: root.join("folder-icons"),
            item_icons_directory: root.join("item-icons"),
        };
        let _ = fs::create_dir_all(&service.backups_directory);
        service
    }

    pub fn backups_directory(&self) -> &Path {
        &self.backups_directory
    }

    /// Where imported folder pictures are written. The app reads folder
    /// pictures from the same folder.
    pub fn folder_icons_directory(&self) -> &Path {
        &self.folder_icons_directory
    }

    /// Where imported item icons are written. The app reads item icons from
    /// the same folder.
    pub fn item_icons_directory(&self) -> &Path {
        &self.item_icons_directory
    }

    /// Exports current configuration, folder definitions, icons and manifest
    /// into a portable ZIP archive.
    pub fn export(
        &self,
        zip_file_path: &Path,
        config_manager: &ConfigurationManager,
        monitor_keys: Option<&[String]>,
        icon_cache_dir: Option<&Path>,
    ) -> Result<(), BackupError> {
        let folders_config = config_manager.load_folders();
        let settings = config_manager.load_settings();

        let folders_bytes = serialize_json(&folders_config)?;
        let settings_bytes = serialize_json(&settings)?;

        let mut manifest = BackupManifest {
            app_version: current_app_version(),
            schema_version: 1,
            monitors: monitor_keys.map(<[String]>::to_vec).unwrap_or_default(),
            ..BackupManifest::default()
        };

        manifest
            .file_checksums
            .insert("folders.json", ZipSafety::compute_sha256(&folders_bytes));
        manifest
            .file_checksums
            .insert("settings.json", ZipSafety::compute_sha256(&settings_bytes));

        // Delete target if already exists
        if zip_file_path.exists() {
            fs::remove_file(zip_file_path)?;
        }

        let mut zip = ZipWriter::new(File::create(zip_file_path)?);

        // 1. Write folders.json
        write_zip_entry(&mut zip, "folders.json", &folders_bytes)?;

        // 2. Write settings.json
        write_zip_entry(&mut zip, "settings.json", &settings_bytes)?;

        // 3. Write icons if present
        if let Some(icon_cache_dir) =
            icon_cache_dir.filter(|dir| !dir.as_os_str().is_empty() && dir.is_dir())
        {
            for file in png_files(icon_cache_dir)? {
                let Some(file_name) = file.file_name() else {
                    continue;
                };
                let icon_bytes = fs::read(&file)?;
                let entry_name = format!("icons/{}", file_name.to_string_lossy());
                manifest
                    .file_checksums
                    .insert(entry_name.clone(), ZipSafety::compute_sha256(&icon_bytes));
                write_zip_entry(&mut zip, &entry_name, &icon_bytes)?;
            }
        }

        // 4. Write the pictures folders show instead of the drawn folder. The
        // manifest maps folder id → entry, because the original path only
        // makes sense on this PC. A picture that is missing, empty, too large
        // or not an image type is skipped; a locked or unreadable picture
        // should not fail the whole backup.
        for folder in &folders_config.folders {
            let Some(picture_path) = folder
                .custom_icon_path
                .as_deref()
                .filter(|path| !path.trim().is_empty())
            else {
                continue;
            };
            let Some((picture_bytes, extension)) =
                read_picture_file(Path::new(picture_path), ZipSafety::MAX_PICTURE_BYTES)
            else {
                continue;
            };

            let entry_name = format!("folder-icons/{}{}", picture_key(&folder.id), extension);
            if !manifest.file_checksums.try_add(
                entry_name.clone(),
                ZipSafety::compute_sha256(&picture_bytes),
            ) {
                continue;
            }
            manifest
                .folder_icons
                .insert(folder.id.clone(), entry_name.clone());
            write_zip_entry(&mut zip, &entry_name, &picture_bytes)?;
        }

        // 5. Write the icons chosen for items. Same idea: the manifest maps
        // item id → entry, because the original path only makes sense on this
        // PC. A picture that is missing, empty, too large or not an image type
        // is skipped.
        for item in folders_config
            .folders
            .iter()
            .flat_map(|folder| folder.items.iter())
        {
            let Some(picture_path) = item
                .custom_icon_path
                .as_deref()
                .filter(|path| !path.trim().is_empty())
            else {
                continue;
            };
            let Some((picture_bytes, extension)) =
                read_picture_file(Path::new(picture_path), ItemIconFiles::MAX_BYTES)
            else {
                continue;
            };

            let entry_name = format!("item-icons/{}{}", picture_key(&item.id), extension);
            if !manifest.file_checksums.try_add(
                entry_name.clone(),
                ZipSafety::compute_sha256(&picture_bytes),
            ) {
                continue;
            }
            manifest
                .item_icons
                .insert(item.id.clone(), entry_name.clone());
            write_zip_entry(&mut zip, &entry_name, &picture_bytes)?;
        }

        // Older releases only know schema 1, so a backup without item icons
        // keeps that number and still opens there.
        if !manifest.item_icons.is_empty() {
            manifest.schema_version = BackupManifest::ITEM_ICONS_SCHEMA_VERSION;
        }

        // 6. Write manifest.json
        let manifest_bytes = serialize_json(&manifest)?;
        write_zip_entry(&mut zip, "manifest.json", &manifest_bytes)?;
        zip.finish()?;
        Ok(())
    }

    /// Puts folders and settings back to the defaults after a safety backup.
    /// Nothing is changed if that backup cannot be made. `start_with_windows`
    /// is carried over, because the startup entry itself is not touched.
    pub fn reset_to_defaults(
        &self,
        config_manager: &ConfigurationManager,
        start_with_windows: bool,
    ) -> Result<AppSettings, BackupError> {
        self.create_auto_backup(config_manager, "reset")?;
        config_manager.save_folders(&ConfigurationManager::create_default_folders())?;
        let settings = AppSettings {
            start_with_windows,
            ..AppSettings::default()
        };
        config_manager.save_settings(&settings)?;
        Ok(settings)
    }

    /// Creates an automatic pre-import/pre-reset backup and prunes old backups
    /// beyond the 10 most recent. C# defaults `reason` to `"auto"`; Rust
    /// callers pass it explicitly.
    pub fn create_auto_backup(
        &self,
        config_manager: &ConfigurationManager,
        reason: &str,
    ) -> Result<PathBuf, BackupError> {
        let timestamp = clock::utc_now_file_timestamp();
        let file_name = format!("pre-{reason}-{timestamp}.zip");
        let target_path = self.backups_directory.join(file_name);

        self.export(&target_path, config_manager, None, None)?;
        self.prune_old_auto_backups();
        Ok(target_path)
    }

    fn prune_old_auto_backups(&self) {
        let Ok(entries) = fs::read_dir(&self.backups_directory) else {
            return;
        };
        let mut files: Vec<(PathBuf, std::time::SystemTime)> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let lower = file_name.to_lowercase();
            if !(lower.starts_with("pre-") && lower.ends_with(".zip")) {
                continue;
            }
            if !path.is_file() {
                continue;
            }
            let created = fs::metadata(&path)
                .and_then(|metadata| metadata.created())
                .unwrap_or(UNIX_EPOCH);
            files.push((path, created));
        }
        // Stable descending order like C#'s OrderByDescending.
        files.sort_by_key(|entry| std::cmp::Reverse(entry.1));
        for (path, _) in files.iter().skip(MAX_AUTO_BACKUPS) {
            let _ = fs::remove_file(path);
        }
    }

    /// Applies an import plan using either Replace or Merge mode. Always
    /// creates an automatic backup before modifying configuration.
    pub fn apply_import(
        &self,
        plan: &mut ImportPlan,
        mode: ImportMode,
        config_manager: &ConfigurationManager,
        folder_manager: &mut FolderManager,
    ) -> Result<(), BackupError> {
        // 1. Safety auto-backup before modifying state
        self.create_auto_backup(
            config_manager,
            if mode == ImportMode::Replace {
                "replace"
            } else {
                "merge"
            },
        )?;

        let ImportPlan {
            folders_config,
            settings,
            folder_pictures,
            item_pictures,
            ..
        } = plan;

        // 2. Restore any folder pictures into the app's own folder and point
        // the imported folders at them. This happens before the configuration
        // is saved, so a failed write leaves the old setup untouched.
        for folder in &mut folders_config.folders {
            if let Some(picture) = folder_pictures.get(&folder.id) {
                let path = self.save_picture(&folder.id, picture)?;
                folder.custom_icon_path = Some(path);
            }
        }

        if mode == ImportMode::Replace {
            for folder in &mut folders_config.folders {
                for item in &mut folder.items {
                    self.restore_item_icon(item_pictures, item)?;
                }
            }
            config_manager.save_folders(folders_config)?;
            config_manager.save_settings(settings)?;
            folder_manager.reload();
            return Ok(());
        }

        // 3. Merge mode: union folders and unique items
        let mut current_config = config_manager.load_folders();
        for imported_folder in &mut folders_config.folders {
            let Some(existing_index) = current_config
                .folders
                .iter()
                .position(|folder| folder.id == imported_folder.id)
            else {
                for item in &mut imported_folder.items {
                    self.restore_item_icon(item_pictures, item)?;
                }
                current_config.folders.push(imported_folder.clone());
                continue;
            };

            let same_name = eq_ignore_case(
                &current_config.folders[existing_index].name,
                &imported_folder.name,
            );
            // Restore the imported picture too; a folder without one keeps the
            // picture it already shows.
            if imported_folder
                .custom_icon_path
                .as_deref()
                .is_some_and(|path| !path.is_empty())
            {
                current_config.folders[existing_index].custom_icon_path =
                    imported_folder.custom_icon_path.clone();
            }

            if same_name {
                // Same ID and same name: merge items
                for item in &mut imported_folder.items {
                    let match_index = current_config.folders[existing_index]
                        .items
                        .iter()
                        .position(|existing| {
                            eq_ignore_case(&existing.target_path, &item.target_path)
                        });
                    if let Some(match_index) = match_index {
                        // The archive supplies an icon for an item that is already here,
                        // so it takes the archive's. An item the archive has no icon for
                        // keeps the one it already shows.
                        if item_pictures.contains_key(&item.id) {
                            let old = current_config.folders[existing_index].items[match_index]
                                .custom_icon_path
                                .clone();
                            self.restore_item_icon(item_pictures, item)?;
                            let new_path = item.custom_icon_path.clone();
                            current_config.folders[existing_index].items[match_index]
                                .custom_icon_path = new_path.clone();
                            if !optional_eq_ignore_case(old.as_deref(), new_path.as_deref()) {
                                ItemIconFiles::delete_copy(
                                    old.as_deref(),
                                    &self.item_icons_directory,
                                );
                            }
                        }
                    } else {
                        self.restore_item_icon(item_pictures, item)?;
                        current_config.folders[existing_index]
                            .items
                            .push(item.clone());
                    }
                }
            } else {
                // Same ID but different name: regenerate ID
                imported_folder.id = new_id()[..8].to_owned();
                for item in &mut imported_folder.items {
                    self.restore_item_icon(item_pictures, item)?;
                }
                current_config.folders.push(imported_folder.clone());
            }
        }

        config_manager.save_folders(&current_config)?;
        folder_manager.reload();
        Ok(())
    }

    /// Writes the icon the archive holds for this item into the app's own
    /// folder and points the item at it. Without an archive icon the item's
    /// path is cleared: a path from the exporting PC means nothing here.
    fn restore_item_icon(
        &self,
        item_pictures: &CaseInsensitiveMap<FolderPicture>,
        item: &mut FolderItem,
    ) -> Result<(), BackupError> {
        let Some(picture) = item_pictures.get(&item.id) else {
            item.custom_icon_path = None;
            return Ok(());
        };

        fs::create_dir_all(&self.item_icons_directory)?;
        let extension = if ZipSafety::is_picture_extension(&picture.extension) {
            picture.extension.clone()
        } else {
            ".png".to_owned()
        };
        let file_name = format!("{}-{}{}", picture_key(&item.id), utc_now_ticks(), extension);
        let path = self.item_icons_directory.join(file_name);
        storage::write_all_bytes(&path, &picture.bytes)?;
        item.custom_icon_path = Some(path.to_string_lossy().into_owned());
        Ok(())
    }

    fn save_picture(
        &self,
        folder_id: &str,
        picture: &FolderPicture,
    ) -> Result<String, BackupError> {
        fs::create_dir_all(&self.folder_icons_directory)?;
        let extension = if ZipSafety::is_picture_extension(&picture.extension) {
            picture.extension.clone()
        } else {
            ".png".to_owned()
        };
        let file_name = format!(
            "{}-{}{}",
            picture_key(folder_id),
            utc_now_ticks(),
            extension
        );
        let path = self.folder_icons_directory.join(file_name);
        storage::write_all_bytes(&path, &picture.bytes)?;
        Ok(path.to_string_lossy().into_owned())
    }
}

/// A short, filesystem-safe name derived from the folder or item id. Keeps
/// archive entries independent of the user's own file names and safe even if
/// an imported id contains path characters.
pub(crate) fn picture_key(id: &str) -> String {
    ZipSafety::compute_sha256(id.as_bytes())[..16].to_owned()
}

fn current_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

fn serialize_json<T: Serialize>(value: &T) -> Result<Vec<u8>, BackupError> {
    serde_json::to_string_pretty(value)
        .map(String::into_bytes)
        .map_err(|error| {
            BackupError::invalid_operation(format!("Failed to serialize backup data: {error}"))
        })
}

fn entry_options() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)
}

fn write_zip_entry<W: Write + Seek>(
    zip: &mut ZipWriter<W>,
    name: &str,
    bytes: &[u8],
) -> Result<(), BackupError> {
    zip.start_file(name, entry_options())?;
    zip.write_all(bytes)?;
    Ok(())
}

fn png_files(directory: &Path) -> Result<Vec<PathBuf>, BackupError> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name.to_lowercase().ends_with(".png") && path.is_file() {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// Reads a picture file the way C# does through `FileInfo`: missing or
/// directory, empty, oversized, non-picture extensions and read errors all
/// yield `None` (the backup skips it). The extension comes back lowercased.
fn read_picture_file(path: &Path, max_bytes: u64) -> Option<(Vec<u8>, String)> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let length = metadata.len();
    if length == 0 || length > max_bytes {
        return None;
    }
    let extension = extension_of(&path.to_string_lossy()).to_lowercase();
    if !ZipSafety::is_picture_extension(&extension) {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some((bytes, extension))
}

fn optional_eq_ignore_case(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => eq_ignore_case(a, b),
        _ => false,
    }
}
