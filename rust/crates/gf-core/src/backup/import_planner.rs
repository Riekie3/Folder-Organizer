//! Port of `Backup/ImportPlanner.cs`.
//!
//! Reads and validates a backup archive without changing anything, and builds
//! an [`ImportPlan`] the user can apply with Replace or Merge.

use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;

use zip::ZipArchive;

use super::manifest::BackupManifest;
use super::path_relinker::PathRelinker;
use super::zip_safety::{ZipSafety, extension_of};
use super::{BackupError, CaseInsensitiveMap, eq_ignore_case};
use crate::config::{FoldersConfiguration, parse_folders, parse_settings};
use crate::folders::FolderManager;
use crate::icons::ItemIconFiles;
use crate::model::AppSettings;

/// How an import plan is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportMode {
    Replace,
    Merge,
}

/// A folder or item picture from a backup, with the image extension it was
/// stored under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderPicture {
    pub bytes: Vec<u8>,
    pub extension: String,
}

/// What an import will change: the parsed configuration, counts for the UI
/// and the pictures read from the archive.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportPlan {
    pub manifest: BackupManifest,
    pub folders_config: FoldersConfiguration,
    pub settings: AppSettings,
    pub missing_targets_count: i32,
    pub colliding_folders_count: i32,
    pub colliding_folder_names: Vec<String>,
    /// Folder id â†’ picture bytes read from the archive. Applied by
    /// [`super::BackupService::apply_import`].
    pub folder_pictures: CaseInsensitiveMap<FolderPicture>,
    /// Item id â†’ icon bytes read from the archive. Applied by
    /// [`super::BackupService::apply_import`].
    pub item_pictures: CaseInsensitiveMap<FolderPicture>,
}

impl ImportPlan {
    pub fn total_folders(&self) -> usize {
        self.folders_config.folders.len()
    }

    pub fn total_items(&self) -> usize {
        self.folders_config
            .folders
            .iter()
            .map(|folder| folder.items.len())
            .sum()
    }
}

/// Reads a backup archive into an [`ImportPlan`].
pub struct ImportPlanner;

impl ImportPlanner {
    pub fn create_plan(
        zip_path: &Path,
        current_folders: &FolderManager,
    ) -> Result<ImportPlan, BackupError> {
        let file = File::open(zip_path)?;
        Self::create_plan_from_reader(file, current_folders)
    }

    /// Stream form of [`ImportPlanner::create_plan`] (C#'s `Stream` overload).
    /// The stream must be seekable; the C# overload also accepts any stream.
    pub fn create_plan_from_reader<R: Read + Seek>(
        reader: R,
        current_folders: &FolderManager,
    ) -> Result<ImportPlan, BackupError> {
        let mut archive = ZipArchive::new(reader)?;
        ZipSafety::validate_archive(&mut archive)?;

        // 1. Read manifest.json
        let manifest_index = find_entry(&archive, "manifest.json")?.ok_or_else(|| {
            BackupError::invalid_operation("Backup archive is missing 'manifest.json'.")
        })?;
        let manifest_bytes = read_entry_bytes(
            &mut archive,
            manifest_index,
            ZipSafety::MAX_TOTAL_SIZE_BYTES,
        )?;
        let manifest_json = String::from_utf8_lossy(&manifest_bytes);
        let manifest: BackupManifest = serde_json::from_str(&manifest_json).map_err(|_| {
            BackupError::invalid_operation("Failed to parse 'manifest.json' from backup archive.")
        })?;

        if manifest.schema_version < 1
            || manifest.schema_version > BackupManifest::CURRENT_SCHEMA_VERSION
        {
            return Err(BackupError::invalid_operation(format!(
                "Backup schema version {} is not supported by this version of GlassFolders.",
                manifest.schema_version
            )));
        }

        // 2. Read folders.json
        let folders_index = find_entry(&archive, "folders.json")?.ok_or_else(|| {
            BackupError::invalid_operation("Backup archive is missing 'folders.json'.")
        })?;
        let folders_bytes =
            read_entry_bytes(&mut archive, folders_index, ZipSafety::MAX_TOTAL_SIZE_BYTES)?;
        let folders_json = String::from_utf8_lossy(&folders_bytes);
        let mut folders_config: FoldersConfiguration =
            parse_folders(&folders_json).map_err(|_| {
                BackupError::invalid_operation(
                    "Failed to parse 'folders.json' from backup archive.",
                )
            })?;

        // 3. Read settings.json (optional)
        let mut settings = AppSettings::default();
        if let Some(settings_index) = find_entry(&archive, "settings.json")? {
            let settings_bytes = read_entry_bytes(
                &mut archive,
                settings_index,
                ZipSafety::MAX_TOTAL_SIZE_BYTES,
            )?;
            let settings_json = String::from_utf8_lossy(&settings_bytes);
            settings = match parse_settings(&settings_json) {
                Ok(parsed) => parsed,
                Err(_) if settings_json.trim() == "null" => AppSettings::default(),
                Err(_) => {
                    return Err(BackupError::invalid_operation(
                        "Failed to parse 'settings.json' from backup archive.",
                    ));
                }
            };
        }

        // 4. Verify file checksums from manifest
        for (file_name, expected_hash) in manifest.file_checksums.iter() {
            if let Some(index) = find_entry(&archive, file_name)? {
                let actual_hash = hash_entry(&mut archive, index)?;
                if !eq_ignore_case(expected_hash, &actual_hash) {
                    return Err(BackupError::invalid_operation(format!(
                        "Checksum mismatch for entry '{file_name}': expected {expected_hash}, got {actual_hash}. Archive may be corrupted or tampered."
                    )));
                }
            }
        }

        // 5. Read folder pictures. Their paths are remapped when the plan is
        // applied, so a backup restores the pictures even when the app folder
        // is on another PC.
        let mut folder_pictures: CaseInsensitiveMap<FolderPicture> = CaseInsensitiveMap::new();
        for (folder_id, entry_name) in manifest.folder_icons.iter() {
            let Some(index) = find_entry(&archive, entry_name)? else {
                continue;
            };
            let extension = extension_of(entry_name).to_lowercase();
            if !ZipSafety::is_picture_extension(&extension) {
                continue;
            }
            let Some(bytes) =
                read_limited_picture(&mut archive, index, ZipSafety::MAX_PICTURE_BYTES)?
            else {
                continue;
            };
            if bytes.is_empty() {
                continue;
            }
            folder_pictures.insert(folder_id.to_owned(), FolderPicture { bytes, extension });
        }

        // A CustomIconPath from the exporting PC means nothing here. Only a
        // picture that actually came with the archive can be restored; the
        // rest fall back to the drawn folder (or, in Merge, keep theirs).
        for folder in &mut folders_config.folders {
            if !folder_pictures.contains_key(&folder.id) {
                folder.custom_icon_path = None;
            }
        }

        // Item icons work the same way, with the smaller limit that applies to
        // them.
        let mut item_pictures: CaseInsensitiveMap<FolderPicture> = CaseInsensitiveMap::new();
        for (item_id, entry_name) in manifest.item_icons.iter() {
            let Some(index) = find_entry(&archive, entry_name)? else {
                continue;
            };
            let extension = extension_of(entry_name).to_lowercase();
            if !ZipSafety::is_picture_extension(&extension) {
                continue;
            }
            let Some(bytes) = read_limited_picture(&mut archive, index, ItemIconFiles::MAX_BYTES)?
            else {
                continue;
            };
            if bytes.is_empty() {
                continue;
            }
            item_pictures.insert(item_id.to_owned(), FolderPicture { bytes, extension });
        }

        for folder in &mut folders_config.folders {
            for item in &mut folder.items {
                if !item_pictures.contains_key(&item.id) {
                    item.custom_icon_path = None;
                }
            }
        }

        // 6. Evaluate missing targets and ID collisions
        let mut missing_count = 0;
        for folder in &folders_config.folders {
            for item in &folder.items {
                if !Path::new(&item.target_path).exists()
                    && PathRelinker::try_relink(&item.target_path).is_none()
                {
                    missing_count += 1;
                }
            }
        }

        let mut colliding_names = Vec::new();
        for folder in &folders_config.folders {
            if current_folders.get_folder(&folder.id).is_some() {
                colliding_names.push(folder.name.clone());
            }
        }

        Ok(ImportPlan {
            manifest,
            folders_config,
            settings,
            missing_targets_count: missing_count,
            colliding_folders_count: colliding_names.len() as i32,
            colliding_folder_names: colliding_names,
            folder_pictures,
            item_pictures,
        })
    }
}

/// C# `ZipArchive.GetEntry`: an exact name match wins; otherwise the first
/// match ignoring case is used.
fn find_entry<R: Read + Seek>(
    archive: &ZipArchive<R>,
    name: &str,
) -> Result<Option<usize>, BackupError> {
    let mut case_insensitive_match = None;
    for index in 0..archive.len() {
        let Some(entry_name) = archive.name_for_index(index) else {
            continue;
        };
        let entry_name = entry_name?;
        if entry_name == name {
            return Ok(Some(index));
        }
        if case_insensitive_match.is_none() && eq_ignore_case(&entry_name, name) {
            case_insensitive_match = Some(index);
        }
    }
    Ok(case_insensitive_match)
}

fn read_entry_bytes<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
    max_bytes: u64,
) -> Result<Vec<u8>, BackupError> {
    let mut entry = archive.by_index(index)?;
    let entry_name = entry.name()?.into_owned();
    let declared_length = entry.size();
    ZipSafety::read_all_bytes(&entry_name, declared_length, &mut entry, max_bytes)
}

fn hash_entry<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
) -> Result<String, BackupError> {
    let mut entry = archive.by_index(index)?;
    Ok(ZipSafety::compute_sha256_stream(&mut entry)?)
}

/// Reads a picture entry when its declared length is within `max_bytes` and
/// above zero; entries outside that are skipped (`None`), as in C#. Runtime
/// expansion past the limit is an error, thrown by `read_all_bytes`.
fn read_limited_picture<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
    max_bytes: u64,
) -> Result<Option<Vec<u8>>, BackupError> {
    let mut entry = archive.by_index(index)?;
    let declared_length = entry.size();
    if declared_length == 0 || declared_length > max_bytes {
        return Ok(None);
    }
    let entry_name = entry.name()?.into_owned();
    Ok(Some(ZipSafety::read_all_bytes(
        &entry_name,
        declared_length,
        &mut entry,
        max_bytes,
    )?))
}
