//! Ports of `BackupRestoreTests` and `ItemIconBackupTests`, plus fixture
//! archives and C#-compatibility checks (plan R1.8).

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::backup_service::picture_key;
use super::*;
use crate::config::{ConfigurationManager, FoldersConfiguration};
use crate::folders::FolderManager;
use crate::icons::ItemIconFiles;
use crate::model::{AppSettings, FolderDef, FolderItem};

struct Setup {
    dir: PathBuf,
    config: Arc<ConfigurationManager>,
    folders: FolderManager,
    backup: BackupService,
}

fn new_setup(root: &Path, name: &str) -> Setup {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    let config = Arc::new(ConfigurationManager::new(Some(&dir)));
    let mut folders = FolderManager::new(Arc::clone(&config));
    folders.set_item_icons_directory(dir.join("item-icons"));
    let backup = BackupService::new(Some(&dir));
    Setup {
        dir,
        config,
        folders,
        backup,
    }
}

fn write_zip_entries(path: &Path, entries: &[(String, Vec<u8>)]) {
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    for (name, bytes) in entries {
        zip.start_file(
            name.as_str(),
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

fn entry(name: &str, bytes: impl Into<Vec<u8>>) -> (String, Vec<u8>) {
    (name.to_owned(), bytes.into())
}

fn starts_with_path_ignore_case(path: &str, prefix: &Path) -> bool {
    path.to_lowercase()
        .starts_with(&prefix.to_string_lossy().to_lowercase())
}

// ---------------------------------------------------------------------------
// BackupRestoreTests (12 tests)
// ---------------------------------------------------------------------------

#[test]
fn export_and_import_round_trip_restores_configuration() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = new_setup(temp.path(), "main");

    s.folders.create_folder(
        "Development",
        Some("#123456"),
        Some("#654321"),
        "Code",
        250,
        350,
    );
    let folder = s
        .folders
        .folders()
        .iter()
        .find(|folder| folder.name == "Development")
        .unwrap()
        .clone();
    s.folders.add_item(
        &folder.id,
        FolderItem {
            display_name: "VS Code".to_owned(),
            target_path: r"C:\Tools\code.exe".to_owned(),
            ..FolderItem::default()
        },
    );

    let zip_path = s.dir.join("test-backup.zip");
    s.backup
        .export(&zip_path, &s.config, Some(&["DISPLAY1".to_owned()]), None)
        .unwrap();
    assert!(zip_path.exists());

    let fresh_temp = tempfile::tempdir().unwrap();
    let mut fresh = new_setup(fresh_temp.path(), "fresh");
    let mut plan = ImportPlanner::create_plan(&zip_path, &fresh.folders).unwrap();
    assert!(
        plan.folders_config
            .folders
            .iter()
            .any(|folder| folder.name == "Development")
    );

    // The original C# test uses its single BackupService for both sides.
    s.backup
        .apply_import(
            &mut plan,
            ImportMode::Replace,
            &fresh.config,
            &mut fresh.folders,
        )
        .unwrap();

    assert!(
        fresh
            .folders
            .folders()
            .iter()
            .any(|folder| folder.name == "Development")
    );
    let restored = fresh
        .folders
        .folders()
        .iter()
        .find(|folder| folder.name == "Development")
        .unwrap();
    assert_eq!(restored.items.len(), 1);
    assert_eq!(restored.items[0].display_name, "VS Code");
}

#[test]
fn zip_safety_rejects_path_traversal() {
    let temp = tempfile::tempdir().unwrap();
    let malicious = temp.path().join("traversal.zip");
    write_zip_entries(
        &malicious,
        &[entry("../evil.txt", b"malicious payload".to_vec())],
    );

    let mut archive = ZipArchive::new(File::open(&malicious).unwrap()).unwrap();
    let error = ZipSafety::validate_archive(&mut archive).unwrap_err();
    assert!(matches!(error, BackupError::InvalidOperation(_)));
    assert!(error.to_string().contains("path traversal"));
}

#[test]
fn zip_safety_rejects_executable_files() {
    let temp = tempfile::tempdir().unwrap();
    let malicious = temp.path().join("malware.zip");
    write_zip_entries(
        &malicious,
        &[entry("payload.exe", b"binary payload".to_vec())],
    );

    let mut archive = ZipArchive::new(File::open(&malicious).unwrap()).unwrap();
    let error = ZipSafety::validate_archive(&mut archive).unwrap_err();
    assert!(matches!(error, BackupError::InvalidOperation(_)));
    assert!(error.to_string().contains("Executable or script file type"));
}

#[test]
fn zip_safety_rejects_unexpected_file_types() {
    let temp = tempfile::tempdir().unwrap();
    let archive_path = temp.path().join("notes.zip");
    write_zip_entries(
        &archive_path,
        &[entry("readme.txt", b"not part of a backup".to_vec())],
    );

    let mut archive = ZipArchive::new(File::open(&archive_path).unwrap()).unwrap();
    let error = ZipSafety::validate_archive(&mut archive).unwrap_err();
    assert!(matches!(error, BackupError::InvalidOperation(_)));
    assert!(error.to_string().contains("Unexpected file 'readme.txt'"));
}

#[test]
fn zip_safety_rejects_a_decompression_bomb() {
    let temp = tempfile::tempdir().unwrap();
    let archive_path = temp.path().join("bomb.zip");
    // A highly compressible "picture" that expands far beyond the allowed ratio.
    write_zip_entries(
        &archive_path,
        &[entry("folder-icons/ratio.png", vec![0u8; 1024 * 1024])],
    );

    let mut archive = ZipArchive::new(File::open(&archive_path).unwrap()).unwrap();
    let error = ZipSafety::validate_archive(&mut archive).unwrap_err();
    assert!(matches!(error, BackupError::InvalidOperation(_)));
    assert!(error.to_string().contains("decompression bomb"));
}

#[test]
fn folder_picture_is_exported_and_restored_into_the_new_app_folder() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = new_setup(temp.path(), "main");
    let folder = s.folders.create_folder(
        "Pictures",
        Some("#123456"),
        Some("#654321"),
        "Palette",
        250,
        350,
    );
    let original: Vec<u8> = vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
    let picture_path = s.dir.join("folder-picture.png");
    fs::write(&picture_path, &original).unwrap();
    assert!(
        s.folders
            .set_custom_icon(&folder.id, Some(picture_path.to_str().unwrap()))
    );

    let zip_path = s.dir.join("with-picture.zip");
    s.backup.export(&zip_path, &s.config, None, None).unwrap();

    let fresh_temp = tempfile::tempdir().unwrap();
    let mut fresh = new_setup(fresh_temp.path(), "fresh");
    let import_service = BackupService::new(Some(&fresh.dir));

    let mut plan = ImportPlanner::create_plan(&zip_path, &fresh.folders).unwrap();
    assert!(plan.folder_pictures.contains_key(&folder.id));
    assert!(plan.manifest.folder_icons.contains_key(&folder.id));

    import_service
        .apply_import(
            &mut plan,
            ImportMode::Replace,
            &fresh.config,
            &mut fresh.folders,
        )
        .unwrap();

    let restored = fresh
        .folders
        .folders()
        .iter()
        .find(|restored| restored.id == folder.id)
        .unwrap();
    let restored_path = restored
        .custom_icon_path
        .clone()
        .expect("restored folder should show its picture");
    assert!(starts_with_path_ignore_case(
        &restored_path,
        &fresh.dir.join("folder-icons")
    ));
    assert!(Path::new(&restored_path).exists());
    assert_eq!(fs::read(&restored_path).unwrap(), original);
}

#[test]
fn folder_without_a_picture_still_restores_drawn() {
    let temp = tempfile::tempdir().unwrap();
    let s = new_setup(temp.path(), "main");

    let zip_path = s.dir.join("no-picture.zip");
    s.backup.export(&zip_path, &s.config, None, None).unwrap();

    let plan = ImportPlanner::create_plan(&zip_path, &s.folders).unwrap();
    assert!(plan.folder_pictures.is_empty());
    assert!(
        plan.folders_config
            .folders
            .iter()
            .all(|folder| folder.custom_icon_path.is_none())
    );
}

#[test]
fn a_missing_picture_is_not_imported_as_a_dead_path() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = new_setup(temp.path(), "main");
    let folder = s.folders.create_folder(
        "Pictures",
        Some("#123456"),
        Some("#654321"),
        "Palette",
        250,
        350,
    );
    let picture_path = s.dir.join("folder-picture.png");
    fs::write(&picture_path, [1u8, 2, 3, 4]).unwrap();
    assert!(
        s.folders
            .set_custom_icon(&folder.id, Some(picture_path.to_str().unwrap()))
    );

    let copied = s
        .folders
        .get_folder(&folder.id)
        .unwrap()
        .custom_icon_path
        .clone()
        .expect("custom icon path set");
    fs::remove_file(&copied).unwrap();

    let zip_path = s.dir.join("missing-picture.zip");
    s.backup.export(&zip_path, &s.config, None, None).unwrap();

    let plan = ImportPlanner::create_plan(&zip_path, &s.folders).unwrap();
    assert!(plan.folder_pictures.is_empty());
    assert!(
        plan.folders_config
            .folders
            .iter()
            .find(|f| f.id == folder.id)
            .unwrap()
            .custom_icon_path
            .is_none()
    );
}

#[test]
fn auto_backup_rotation_keeps_max_10_backups() {
    let temp = tempfile::tempdir().unwrap();
    let s = new_setup(temp.path(), "main");
    let backups_dir = s.dir.join("Backups");
    assert_eq!(s.backup.backups_directory(), backups_dir);

    for i in 0..15 {
        s.backup
            .create_auto_backup(&s.config, &format!("test-{i}"))
            .unwrap();
        thread::sleep(Duration::from_millis(20)); // ensure distinct timestamps
    }

    let backup_files: Vec<PathBuf> = fs::read_dir(&backups_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    let lower = name.to_lowercase();
                    lower.starts_with("pre-") && lower.ends_with(".zip")
                })
        })
        .collect();
    assert!(
        backup_files.len() <= 10,
        "Expected <= 10 backups, found {}",
        backup_files.len()
    );
    assert!(!backup_files.is_empty());
}

#[test]
fn reset_puts_the_defaults_back_after_a_safety_backup() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = new_setup(temp.path(), "main");
    let folder = s.folders.folders()[0].id.clone();
    assert!(s.folders.rename_folder(&folder, "Mine"));

    let settings = s.backup.reset_to_defaults(&s.config, true).unwrap();

    assert!(settings.start_with_windows);
    let names =
        |folders: &[FolderDef]| -> Vec<String> { folders.iter().map(|f| f.name.clone()).collect() };
    assert_eq!(
        names(&s.config.load_folders().folders),
        names(&ConfigurationManager::create_default_folders().folders)
    );
    let backups = fs::read_dir(s.backup.backups_directory()).unwrap().count();
    assert_eq!(backups, 1);
}

#[test]
fn reset_changes_nothing_when_the_safety_backup_fails() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = new_setup(temp.path(), "main");
    let folder = s.folders.folders()[0].id.clone();
    assert!(s.folders.rename_folder(&folder, "Mine"));
    // A file where the backups folder belongs, so no backup can be written.
    let backups = s.backup.backups_directory().to_path_buf();
    let _ = fs::remove_dir_all(&backups);
    fs::write(&backups, b"in the way").unwrap();

    assert!(s.backup.reset_to_defaults(&s.config, false).is_err());

    assert!(
        s.config
            .load_folders()
            .folders
            .iter()
            .any(|f| f.name == "Mine")
    );
}

#[test]
fn merge_mode_unions_items_and_resolves_collisions() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = new_setup(temp.path(), "main");

    let mut plan = ImportPlan {
        folders_config: FoldersConfiguration {
            folders: vec![
                FolderDef {
                    id: "work".to_owned(),
                    name: "Work".to_owned(),
                    items: vec![FolderItem {
                        display_name: "New Work App".to_owned(),
                        target_path: r"C:\newapp.exe".to_owned(),
                        ..FolderItem::default()
                    }],
                    ..FolderDef::default()
                },
                FolderDef {
                    id: "games".to_owned(),
                    name: "Retro Gaming".to_owned(), // Different name for same ID
                    items: vec![FolderItem {
                        display_name: "Emulator".to_owned(),
                        target_path: r"C:\emu.exe".to_owned(),
                        ..FolderItem::default()
                    }],
                    ..FolderDef::default()
                },
            ],
            ..FoldersConfiguration::default()
        },
        ..ImportPlan::default()
    };

    s.backup
        .apply_import(&mut plan, ImportMode::Merge, &s.config, &mut s.folders)
        .unwrap();

    let work = s.folders.get_folder("work").unwrap();
    assert!(
        work.items
            .iter()
            .any(|item| item.display_name == "New Work App")
    );

    // The colliding 'games' id with a different name should have been added as
    // a separate folder with a regenerated ID.
    assert!(
        s.folders
            .folders()
            .iter()
            .any(|folder| folder.name == "Retro Gaming")
    );
}

#[test]
fn import_rejects_a_newer_schema_version() {
    let temp = tempfile::tempdir().unwrap();
    let s = new_setup(temp.path(), "main");
    let archive_path = s.dir.join("newer-schema.zip");
    write_zip_entries(
        &archive_path,
        &[
            entry(
                "manifest.json",
                br#"{"appVersion":"9.0.0","schemaVersion":99,"machineName":"TEST","monitors":[],"fileChecksums":{},"folderIcons":{}}"#.to_vec(),
            ),
            entry("folders.json", br#"{"schemaVersion":2,"folders":[]}"#.to_vec()),
        ],
    );

    let error = ImportPlanner::create_plan(&archive_path, &s.folders).unwrap_err();
    assert!(matches!(error, BackupError::InvalidOperation(_)));
    assert!(error.to_string().contains("not supported"));
}

#[test]
fn path_relinker_suggests_environment_variable_expansion() {
    let local_app_data = std::env::var("LOCALAPPDATA").unwrap();
    let unresolved = "%LOCALAPPDATA%";

    let relinked = PathRelinker::try_relink(unresolved);
    assert_eq!(relinked.as_deref(), Some(local_app_data.as_str()));
}

// ---------------------------------------------------------------------------
// ItemIconBackupTests (10 tests)
// ---------------------------------------------------------------------------

fn add_item_with_icon(
    setup: &mut Setup,
    folder_name: &str,
    target: &str,
    picture: &[u8],
) -> (FolderDef, FolderItem) {
    let folder = setup
        .folders
        .create_folder(folder_name, None, None, "Folder", 100, 100);
    let item = FolderItem {
        display_name: Path::new(target)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        target_path: target.to_owned(),
        ..FolderItem::default()
    };
    assert!(setup.folders.add_item(&folder.id, item.clone()));
    let source = setup.dir.join(format!("{}.png", item.id));
    fs::write(&source, picture).unwrap();
    let stored =
        ItemIconFiles::store(&source, &item.id, setup.folders.item_icons_directory()).unwrap();
    assert!(
        setup
            .folders
            .set_item_icon(&folder.id, &item.id, Some(stored.to_str().unwrap()))
    );
    (folder, item)
}

#[test]
fn export_writes_item_icons_with_checksums_and_marks_the_backup_schema_2() {
    let temp = tempfile::tempdir().unwrap();
    let mut a = new_setup(temp.path(), "a");
    let (_, item) = add_item_with_icon(&mut a, "Tools", r"C:\Tools\one.exe", &[1, 2, 3, 4, 5]);
    let zip = a.dir.join("out.zip");

    a.backup.export(&zip, &a.config, None, None).unwrap();

    {
        let mut archive = ZipArchive::new(File::open(&zip).unwrap()).unwrap();
        ZipSafety::validate_archive(&mut archive).unwrap();
    }
    let plan = ImportPlanner::create_plan(&zip, &a.folders).unwrap();
    assert_eq!(plan.manifest.schema_version, 2);
    let entry_name = plan
        .manifest
        .item_icons
        .get(&item.id)
        .expect("item icon entry");
    assert!(entry_name.starts_with("item-icons/"));
    assert!(plan.manifest.file_checksums.contains_key(entry_name));
    assert_eq!(
        plan.item_pictures[item.id.as_str()].bytes,
        vec![1, 2, 3, 4, 5]
    );
}

#[test]
fn a_backup_without_item_icons_stays_schema_1_so_older_releases_still_open_it() {
    let temp = tempfile::tempdir().unwrap();
    let a = new_setup(temp.path(), "a");
    let zip = a.dir.join("plain.zip");

    a.backup.export(&zip, &a.config, None, None).unwrap();

    let plan = ImportPlanner::create_plan(&zip, &a.folders).unwrap();
    assert_eq!(plan.manifest.schema_version, 1);
    assert!(plan.manifest.item_icons.is_empty());
    assert!(plan.item_pictures.is_empty());
}

#[test]
fn replace_restores_the_icon_into_the_new_app_folder_and_drops_the_old_pcs_path() {
    let temp = tempfile::tempdir().unwrap();
    let mut a = new_setup(temp.path(), "a");
    let (folder, item) = add_item_with_icon(&mut a, "Tools", r"C:\Tools\one.exe", &[9, 8, 7, 6]);
    let original_path = a
        .folders
        .get_folder(&folder.id)
        .unwrap()
        .find_item(&item.id)
        .unwrap()
        .custom_icon_path
        .clone()
        .expect("source icon stored");
    let zip = a.dir.join("out.zip");
    a.backup.export(&zip, &a.config, None, None).unwrap();

    let mut b = new_setup(temp.path(), "b");
    let mut plan = ImportPlanner::create_plan(&zip, &b.folders).unwrap();
    b.backup
        .apply_import(&mut plan, ImportMode::Replace, &b.config, &mut b.folders)
        .unwrap();

    let restored = b
        .folders
        .get_folder(&folder.id)
        .unwrap()
        .find_item(&item.id)
        .unwrap();
    let restored_path = restored
        .custom_icon_path
        .clone()
        .expect("restored item should have an icon");
    assert!(starts_with_path_ignore_case(
        &restored_path,
        &b.dir.join("item-icons")
    ));
    assert_ne!(
        restored.custom_icon_path.as_deref(),
        Some(original_path.as_str())
    );
    assert_eq!(fs::read(&restored_path).unwrap(), vec![9, 8, 7, 6]);
}

#[test]
fn merge_adds_a_new_item_with_its_icon() {
    let temp = tempfile::tempdir().unwrap();
    let mut a = new_setup(temp.path(), "a");
    let (_, item) = add_item_with_icon(&mut a, "Tools", r"C:\Tools\new.exe", &[1, 1, 1]);
    let zip = a.dir.join("out.zip");
    a.backup.export(&zip, &a.config, None, None).unwrap();

    let mut b = new_setup(temp.path(), "b");
    // Different id, so the folder arrives as its own folder.
    b.folders
        .create_folder("Tools", None, None, "Folder", 100, 100);
    let mut plan = ImportPlanner::create_plan(&zip, &b.folders).unwrap();
    b.backup
        .apply_import(&mut plan, ImportMode::Merge, &b.config, &mut b.folders)
        .unwrap();

    let imported = b
        .folders
        .folders()
        .iter()
        .flat_map(|folder| folder.items.iter())
        .find(|imported| imported.id == item.id)
        .unwrap();
    let imported_path = imported
        .custom_icon_path
        .clone()
        .expect("imported item has an icon");
    assert!(Path::new(&imported_path).exists());
    assert!(starts_with_path_ignore_case(
        &imported_path,
        &b.dir.join("item-icons")
    ));
}

#[test]
fn merge_gives_an_existing_item_the_archives_icon_and_removes_the_copy_it_replaces() {
    let temp = tempfile::tempdir().unwrap();
    let mut a = new_setup(temp.path(), "a");
    let (folder, _item) = add_item_with_icon(&mut a, "Tools", r"C:\Tools\same.exe", &[4, 4, 4, 4]);
    let zip = a.dir.join("out.zip");
    a.backup.export(&zip, &a.config, None, None).unwrap();

    let mut b = new_setup(temp.path(), "b");
    let local = b
        .folders
        .create_folder("Tools", None, None, "Folder", 100, 100);
    assert!(b.folders.delete_folder(&local.id));
    let existing = FolderItem {
        display_name: "same".to_owned(),
        target_path: r"C:\Tools\same.exe".to_owned(),
        ..FolderItem::default()
    };
    let same_folder = FolderDef {
        id: folder.id.clone(),
        name: "Tools".to_owned(),
        items: vec![existing.clone()],
        ..FolderDef::default()
    };
    let mut cfg = b.config.load_folders();
    cfg.folders.push(same_folder);
    b.config.save_folders(&cfg).unwrap();
    b.folders.reload();
    let old_source = b.dir.join("old.png");
    fs::write(&old_source, [0u8, 0]).unwrap();
    let old_copy =
        ItemIconFiles::store(&old_source, &existing.id, b.folders.item_icons_directory()).unwrap();
    assert!(
        b.folders
            .set_item_icon(&folder.id, &existing.id, Some(old_copy.to_str().unwrap()))
    );

    let mut plan = ImportPlanner::create_plan(&zip, &b.folders).unwrap();
    b.backup
        .apply_import(&mut plan, ImportMode::Merge, &b.config, &mut b.folders)
        .unwrap();

    let after_folder = b.folders.get_folder(&folder.id).unwrap();
    assert_eq!(after_folder.items.len(), 1);
    let after = &after_folder.items[0];
    let after_path = after
        .custom_icon_path
        .clone()
        .expect("merged item has the archive icon");
    assert_eq!(fs::read(&after_path).unwrap(), vec![4, 4, 4, 4]);
    assert!(!old_copy.exists());
}

#[test]
fn merge_keeps_the_icon_an_existing_item_has_when_the_archive_supplies_none() {
    let temp = tempfile::tempdir().unwrap();
    let mut a = new_setup(temp.path(), "a");
    let folder = a
        .folders
        .create_folder("Tools", None, None, "Folder", 100, 100);
    assert!(a.folders.add_item(
        &folder.id,
        FolderItem {
            display_name: "same".to_owned(),
            target_path: r"C:\Tools\same.exe".to_owned(),
            ..FolderItem::default()
        }
    ));
    let zip = a.dir.join("out.zip");
    a.backup.export(&zip, &a.config, None, None).unwrap();

    let mut b = new_setup(temp.path(), "b");
    let existing = FolderItem {
        display_name: "same".to_owned(),
        target_path: r"C:\Tools\same.exe".to_owned(),
        ..FolderItem::default()
    };
    let mut cfg = b.config.load_folders();
    cfg.folders.push(FolderDef {
        id: folder.id.clone(),
        name: "Tools".to_owned(),
        items: vec![existing.clone()],
        ..FolderDef::default()
    });
    b.config.save_folders(&cfg).unwrap();
    b.folders.reload();
    let source = b.dir.join("mine.png");
    fs::write(&source, [3u8, 3]).unwrap();
    let mine =
        ItemIconFiles::store(&source, &existing.id, b.folders.item_icons_directory()).unwrap();
    assert!(
        b.folders
            .set_item_icon(&folder.id, &existing.id, Some(mine.to_str().unwrap()))
    );

    let mut plan = ImportPlanner::create_plan(&zip, &b.folders).unwrap();
    b.backup
        .apply_import(&mut plan, ImportMode::Merge, &b.config, &mut b.folders)
        .unwrap();

    let kept_folder = b.folders.get_folder(&folder.id).unwrap();
    assert_eq!(kept_folder.items.len(), 1);
    assert_eq!(
        kept_folder.items[0].custom_icon_path.as_deref(),
        Some(mine.to_str().unwrap())
    );
    assert!(mine.exists());
}

#[test]
fn an_item_whose_icon_file_is_gone_is_exported_without_a_dead_path() {
    let temp = tempfile::tempdir().unwrap();
    let mut a = new_setup(temp.path(), "a");
    let (folder, item) = add_item_with_icon(&mut a, "Tools", r"C:\Tools\one.exe", &[1, 2, 3]);
    let stored = a
        .folders
        .get_folder(&folder.id)
        .unwrap()
        .find_item(&item.id)
        .unwrap()
        .custom_icon_path
        .clone()
        .unwrap();
    fs::remove_file(stored).unwrap();
    let zip = a.dir.join("out.zip");

    a.backup.export(&zip, &a.config, None, None).unwrap();

    let plan = ImportPlanner::create_plan(&zip, &a.folders).unwrap();
    assert!(plan.item_pictures.is_empty());
    let planned_item = plan
        .folders_config
        .folders
        .iter()
        .find(|planned| planned.id == folder.id)
        .unwrap()
        .items
        .iter()
        .find(|planned| planned.id == item.id)
        .unwrap();
    assert!(planned_item.custom_icon_path.is_none());
}

#[test]
fn zip_safety_allows_item_icon_pictures_and_refuses_other_files_in_that_folder() {
    let temp = tempfile::tempdir().unwrap();
    let good = temp.path().join("good.zip");
    write_zip_entries(
        &good,
        &[entry("item-icons/abc.png", vec![1u8, 2, 3, 4, 5, 6, 7, 8])],
    );
    {
        let mut read = ZipArchive::new(File::open(&good).unwrap()).unwrap();
        ZipSafety::validate_archive(&mut read).unwrap();
    }

    for (index, bad) in [
        "item-icons/abc.txt",
        "item-icons/sub/abc.png",
        "item-icons/abc.exe",
    ]
    .into_iter()
    .enumerate()
    {
        let path = temp.path().join(format!("bad-{index}.zip"));
        write_zip_entries(&path, &[entry(bad, vec![1u8, 2, 3, 4])]);
        let mut read = ZipArchive::new(File::open(&path).unwrap()).unwrap();
        let error = ZipSafety::validate_archive(&mut read).unwrap_err();
        assert!(
            matches!(error, BackupError::InvalidOperation(_)),
            "{bad} should be rejected"
        );
    }
}

#[test]
fn an_oversized_item_icon_in_an_archive_is_skipped_not_loaded() {
    let temp = tempfile::tempdir().unwrap();
    let mut a = new_setup(temp.path(), "a");
    let (_, item) = add_item_with_icon(&mut a, "Tools", r"C:\Tools\one.exe", &[1, 2, 3]);
    let zip = a.dir.join("tampered.zip");

    // Deterministic, incompressible bytes so archive validation sees a normal
    // compression ratio and the planner's size rule is what skips the file.
    let mut big = vec![0u8; ItemIconFiles::MAX_BYTES as usize + 1024];
    let mut state: u64 = 7;
    for byte in &mut big {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = (state >> 24) as u8;
    }

    let folders_json = fs::read_to_string(a.dir.join("folders.json")).unwrap();
    let manifest_json = format!(
        r#"{{"appVersion":"1.2.2","schemaVersion":2,"machineName":"T","monitors":[],"fileChecksums":{{}},"folderIcons":{{}},"itemIcons":{{"{}":"item-icons/big.png"}}}}"#,
        item.id
    );
    write_zip_entries(
        &zip,
        &[
            entry("manifest.json", manifest_json.into_bytes()),
            entry("folders.json", folders_json.into_bytes()),
            entry("item-icons/big.png", big),
        ],
    );

    let plan = ImportPlanner::create_plan(&zip, &a.folders).unwrap();

    assert!(plan.item_pictures.is_empty());
    let planned_item = plan
        .folders_config
        .folders
        .iter()
        .flat_map(|folder| folder.items.iter())
        .find(|planned| planned.id == item.id)
        .unwrap();
    assert!(planned_item.custom_icon_path.is_none());
}

#[test]
fn a_corrupted_item_icon_fails_the_checksum() {
    let temp = tempfile::tempdir().unwrap();
    let mut a = new_setup(temp.path(), "a");
    add_item_with_icon(&mut a, "Tools", r"C:\Tools\one.exe", &[1, 2, 3, 4, 5, 6]);
    let zip = a.dir.join("out.zip");
    a.backup.export(&zip, &a.config, None, None).unwrap();

    let tampered = a.dir.join("tampered.zip");
    let mut source = ZipArchive::new(File::open(&zip).unwrap()).unwrap();
    let mut destination = ZipWriter::new(File::create(&tampered).unwrap());
    for index in 0..source.len() {
        let mut input = source.by_index(index).unwrap();
        let name = input.name().unwrap().into_owned();
        destination
            .start_file(
                name.as_str(),
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )
            .unwrap();
        if name.starts_with("item-icons/") {
            destination.write_all(&[9u8; 6]).unwrap();
        } else {
            std::io::copy(&mut input, &mut destination).unwrap();
        }
    }
    destination.finish().unwrap();
    drop(source);

    let error = ImportPlanner::create_plan(&tampered, &a.folders).unwrap_err();
    assert!(matches!(error, BackupError::InvalidOperation(_)));
    assert!(error.to_string().contains("Checksum mismatch"));
}

// ---------------------------------------------------------------------------
// Extra R1.8 tests: hand-built fixture archives and C# compatibility
// ---------------------------------------------------------------------------

#[test]
fn schema_1_fixture_zip_restores_folders_settings_and_folder_picture() {
    let temp = tempfile::tempdir().unwrap();
    let folders_json = r##"{
  "schemaVersion": 2,
  "folders": [
    {
      "id": "abcd1234",
      "name": "Pics",
      "colorA": "#123456",
      "colorB": "#654321",
      "glyph": "Palette",
      "size": 1,
      "style": 0,
      "customIconPath": "C:\\OldPC\\pic.png",
      "x": 10,
      "y": 20,
      "isVisible": true,
      "items": [
        { "id": "item0001", "type": 1, "displayName": "Tool", "targetPath": "C:\\GlassFoldersMissingTargetXYZ\\gf-missing-target-9f3a7c.exe" }
      ]
    },
    {
      "id": "nopicture",
      "name": "Plain",
      "customIconPath": "C:\\OldPC\\gone.png"
    }
  ]
}"##;
    let settings_json = r#"{"schemaVersion":2,"popupColumns":5}"#;
    let picture: Vec<u8> = vec![137, 80, 78, 71, 1, 2, 3];
    let manifest_json = format!(
        r#"{{"appVersion":"1.4.0","schemaVersion":1,"createdAt":"2026-12-20T10:11:12.1234567Z","machineName":"OTHERPC","monitors":["DISPLAY1"],"fileChecksums":{{"folders.json":"{}","settings.json":"{}","folder-icons/pic.png":"{}"}},"folderIcons":{{"abcd1234":"folder-icons/pic.png"}}}}"#,
        ZipSafety::compute_sha256(folders_json.as_bytes()),
        ZipSafety::compute_sha256(settings_json.as_bytes()),
        ZipSafety::compute_sha256(&picture),
    );
    let zip_path = temp.path().join("schema1.zip");
    write_zip_entries(
        &zip_path,
        &[
            entry("manifest.json", manifest_json.into_bytes()),
            entry("folders.json", folders_json.as_bytes().to_vec()),
            entry("settings.json", settings_json.as_bytes().to_vec()),
            entry("folder-icons/pic.png", picture.clone()),
        ],
    );

    let mut fresh = new_setup(temp.path(), "fresh");
    let mut plan = ImportPlanner::create_plan(&zip_path, &fresh.folders).unwrap();

    assert_eq!(plan.manifest.app_version, "1.4.0");
    assert_eq!(plan.manifest.schema_version, 1);
    assert_eq!(plan.manifest.created_at, "2026-12-20T10:11:12.1234567Z");
    assert_eq!(plan.manifest.machine_name, "OTHERPC");
    assert_eq!(plan.manifest.monitors, vec!["DISPLAY1"]);
    assert_eq!(
        plan.manifest.folder_icons["abcd1234"],
        "folder-icons/pic.png"
    );
    assert!(plan.manifest.item_icons.is_empty());
    assert_eq!(plan.total_folders(), 2);
    assert_eq!(plan.total_items(), 1);
    assert_eq!(plan.missing_targets_count, 1);
    assert_eq!(plan.colliding_folders_count, 0);
    assert!(plan.colliding_folder_names.is_empty());
    assert!(plan.folder_pictures.contains_key("ABCD1234"));
    assert_eq!(plan.folder_pictures["abcd1234"].bytes, picture);
    assert_eq!(plan.folder_pictures["abcd1234"].extension, ".png");
    let planned_pics = plan
        .folders_config
        .folders
        .iter()
        .find(|folder| folder.id == "abcd1234")
        .unwrap();
    assert_eq!(
        planned_pics.custom_icon_path.as_deref(),
        Some(r"C:\OldPC\pic.png")
    );
    let planned_plain = plan
        .folders_config
        .folders
        .iter()
        .find(|folder| folder.id == "nopicture")
        .unwrap();
    assert!(planned_plain.custom_icon_path.is_none());
    assert!(planned_pics.items[0].custom_icon_path.is_none());

    fresh
        .backup
        .apply_import(
            &mut plan,
            ImportMode::Replace,
            &fresh.config,
            &mut fresh.folders,
        )
        .unwrap();

    let restored = fresh.folders.get_folder("abcd1234").unwrap();
    let restored_path = restored.custom_icon_path.clone().unwrap();
    assert!(starts_with_path_ignore_case(
        &restored_path,
        &fresh.dir.join("folder-icons")
    ));
    assert_eq!(fs::read(&restored_path).unwrap(), picture);
    assert!(
        fresh
            .folders
            .get_folder("nopicture")
            .unwrap()
            .custom_icon_path
            .is_none()
    );
    assert_eq!(fresh.folders.get_folder("abcd1234").unwrap().items.len(), 1);
    assert_eq!(fresh.config.load_settings().popup_columns, 5);
}

#[test]
fn schema_2_fixture_zip_restores_item_icon_and_allows_missing_settings() {
    let temp = tempfile::tempdir().unwrap();
    let folders_json = r#"{"schemaVersion":2,"folders":[{"id":"folder02","name":"Code","customIconPath":"C:\\OldPC\\chosen.png","items":[{"id":"item0002","type":1,"displayName":"Editor","targetPath":"C:\\Apps\\editor.exe","customIconPath":"C:\\OldPC\\icon.png"}]}]}"#;
    let icon: Vec<u8> = vec![9, 8, 7];
    // Checksum comparison is case-insensitive; an upper-case hex digest is valid.
    let icon_hash = ZipSafety::compute_sha256(&icon).to_uppercase();
    let manifest_json = format!(
        r#"{{"appVersion":"1.4.0","schemaVersion":2,"createdAt":"2026-12-20T10:11:12.0000000Z","machineName":"OTHERPC","monitors":[],"fileChecksums":{{"folders.json":"{}","item-icons/itempic.png":"{}"}},"folderIcons":{{}},"itemIcons":{{"item0002":"item-icons/itempic.png"}}}}"#,
        ZipSafety::compute_sha256(folders_json.as_bytes()),
        icon_hash,
    );
    let zip_path = temp.path().join("schema2.zip");
    write_zip_entries(
        &zip_path,
        &[
            entry("manifest.json", manifest_json.into_bytes()),
            entry("folders.json", folders_json.as_bytes().to_vec()),
            entry("item-icons/itempic.png", icon.clone()),
        ],
    );

    let mut fresh = new_setup(temp.path(), "fresh");
    let mut plan = ImportPlanner::create_plan(&zip_path, &fresh.folders).unwrap();

    assert_eq!(plan.manifest.schema_version, 2);
    assert_eq!(plan.settings, AppSettings::default());
    assert_eq!(
        plan.manifest.item_icons["item0002"],
        "item-icons/itempic.png"
    );
    assert_eq!(plan.item_pictures["ITEM0002"].bytes, icon);
    assert_eq!(plan.item_pictures["item0002"].extension, ".png");
    let planned_folder = plan
        .folders_config
        .folders
        .iter()
        .find(|folder| folder.id == "folder02")
        .unwrap();
    assert!(
        planned_folder.custom_icon_path.is_none(),
        "a folder icon from the exporting PC is cleared when no picture came with the archive"
    );

    fresh
        .backup
        .apply_import(
            &mut plan,
            ImportMode::Replace,
            &fresh.config,
            &mut fresh.folders,
        )
        .unwrap();

    let restored_folder = fresh.folders.get_folder("folder02").unwrap();
    assert!(restored_folder.custom_icon_path.is_none());
    let restored_item = restored_folder.find_item("item0002").unwrap();
    let restored_path = restored_item.custom_icon_path.clone().unwrap();
    assert!(starts_with_path_ignore_case(
        &restored_path,
        &fresh.dir.join("item-icons")
    ));
    assert_eq!(fs::read(&restored_path).unwrap(), icon);
}

#[test]
fn a_rust_made_zip_uses_the_csharp_entry_names_and_manifest_keys() {
    let temp = tempfile::tempdir().unwrap();
    let mut s = new_setup(temp.path(), "main");

    // Icon cache png for the optional icons/ entries.
    let icon_cache = s.dir.join("IconCache");
    fs::create_dir_all(&icon_cache).unwrap();
    let cached_icon: Vec<u8> = vec![10, 20, 30, 40];
    fs::write(icon_cache.join("v2-ABC.png"), &cached_icon).unwrap();

    // Folder picture with an upper-case source extension (stored lower-case).
    let folder = s.folders.create_folder(
        "Pictures",
        Some("#123456"),
        Some("#654321"),
        "Palette",
        250,
        350,
    );
    let folder_picture: Vec<u8> = vec![7, 7, 7];
    let folder_picture_path = s.dir.join("FolderPic.PNG");
    fs::write(&folder_picture_path, &folder_picture).unwrap();
    assert!(
        s.folders
            .set_custom_icon(&folder.id, Some(folder_picture_path.to_str().unwrap()))
    );

    // Item icon with an upper-case source extension.
    let item = FolderItem {
        display_name: "Tool".to_owned(),
        target_path: r"C:\Tools\tool.exe".to_owned(),
        ..FolderItem::default()
    };
    assert!(s.folders.add_item(&folder.id, item.clone()));
    let item_picture: Vec<u8> = vec![8, 8, 8];
    let item_picture_path = s.dir.join("ItemPic.PNG");
    fs::write(&item_picture_path, &item_picture).unwrap();
    assert!(s.folders.set_item_icon(
        &folder.id,
        &item.id,
        Some(item_picture_path.to_str().unwrap())
    ));

    let zip_path = s.dir.join("rust-made.zip");
    s.backup
        .export(
            &zip_path,
            &s.config,
            Some(&["DISPLAY1".to_owned()]),
            Some(&icon_cache),
        )
        .unwrap();

    let folder_entry = format!("folder-icons/{}.png", picture_key(&folder.id));
    let item_entry = format!("item-icons/{}.png", picture_key(&item.id));
    let expected_names = vec![
        "folders.json".to_owned(),
        "settings.json".to_owned(),
        "icons/v2-ABC.png".to_owned(),
        folder_entry.clone(),
        item_entry.clone(),
        "manifest.json".to_owned(),
    ];

    let mut archive = ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();
    ZipSafety::validate_archive(&mut archive).unwrap();
    let names: Vec<String> = (0..archive.len())
        .map(|index| archive.name_for_index(index).unwrap().unwrap().into_owned())
        .collect();
    assert_eq!(names, expected_names);

    let mut manifest_text = String::new();
    archive
        .by_name("manifest.json")
        .unwrap()
        .read_to_string(&mut manifest_text)
        .unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&manifest_text).unwrap();
    let object = manifest.as_object().unwrap();
    let keys: BTreeSet<&str> = object.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        BTreeSet::from([
            "appVersion",
            "schemaVersion",
            "createdAt",
            "machineName",
            "monitors",
            "fileChecksums",
            "folderIcons",
            "itemIcons",
        ])
    );
    assert_eq!(object["appVersion"], env!("CARGO_PKG_VERSION"));
    assert_eq!(object["schemaVersion"], 2);
    let created_at = object["createdAt"].as_str().unwrap();
    assert_eq!(created_at.len(), 28);
    assert!(created_at.ends_with('Z'));
    assert_eq!(created_at.as_bytes()[10], b'T');
    assert_eq!(created_at.as_bytes()[19], b'.');
    assert_eq!(
        object["machineName"],
        std::env::var("COMPUTERNAME").unwrap_or_default()
    );
    assert_eq!(object["monitors"], serde_json::json!(["DISPLAY1"]));
    assert_eq!(
        object["folderIcons"],
        serde_json::json!({ folder.id.clone(): folder_entry.clone() })
    );
    assert_eq!(
        object["itemIcons"],
        serde_json::json!({ item.id.clone(): item_entry.clone() })
    );

    let checksums = object["fileChecksums"].as_object().unwrap();
    let checksum_keys: BTreeSet<&str> = checksums.keys().map(String::as_str).collect();
    assert_eq!(
        checksum_keys,
        BTreeSet::from([
            "folders.json",
            "settings.json",
            "icons/v2-ABC.png",
            folder_entry.as_str(),
            item_entry.as_str(),
        ])
    );
    for (entry_name, expected_hash) in checksums {
        let mut bytes = Vec::new();
        archive
            .by_name(entry_name)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(
            expected_hash.as_str().unwrap(),
            ZipSafety::compute_sha256(&bytes),
            "checksum for {entry_name}"
        );
    }

    let mut folder_icon_bytes = Vec::new();
    archive
        .by_name(&folder_entry)
        .unwrap()
        .read_to_end(&mut folder_icon_bytes)
        .unwrap();
    assert_eq!(folder_icon_bytes, folder_picture);
    let mut item_icon_bytes = Vec::new();
    archive
        .by_name(&item_entry)
        .unwrap()
        .read_to_end(&mut item_icon_bytes)
        .unwrap();
    assert_eq!(item_icon_bytes, item_picture);
    let mut cached_bytes = Vec::new();
    archive
        .by_name("icons/v2-ABC.png")
        .unwrap()
        .read_to_end(&mut cached_bytes)
        .unwrap();
    assert_eq!(cached_bytes, cached_icon);
    drop(archive);

    // The same archive imports cleanly with every picture restored.
    let mut fresh = new_setup(temp.path(), "fresh");
    let mut plan = ImportPlanner::create_plan(&zip_path, &fresh.folders).unwrap();
    assert_eq!(plan.folder_pictures[&folder.id].bytes, folder_picture);
    assert_eq!(plan.item_pictures[&item.id].bytes, item_picture);
    fresh
        .backup
        .apply_import(
            &mut plan,
            ImportMode::Replace,
            &fresh.config,
            &mut fresh.folders,
        )
        .unwrap();
    assert!(
        fresh
            .folders
            .get_folder(&folder.id)
            .unwrap()
            .custom_icon_path
            .is_some()
    );
    assert!(
        fresh
            .folders
            .get_folder(&folder.id)
            .unwrap()
            .find_item(&item.id)
            .unwrap()
            .custom_icon_path
            .is_some()
    );
}

#[test]
fn missing_parts_bad_json_and_schema_zero_report_csharp_messages() {
    let temp = tempfile::tempdir().unwrap();
    let s = new_setup(temp.path(), "main");
    let valid_manifest = br#"{"appVersion":"1.4.0","schemaVersion":1,"machineName":"M","monitors":[],"fileChecksums":{},"folderIcons":{}}"#;
    let empty_folders = br#"{"schemaVersion":2,"folders":[]}"#;

    let missing_manifest = temp.path().join("missing-manifest.zip");
    write_zip_entries(
        &missing_manifest,
        &[entry("folders.json", empty_folders.to_vec())],
    );
    assert_eq!(
        ImportPlanner::create_plan(&missing_manifest, &s.folders)
            .unwrap_err()
            .to_string(),
        "Backup archive is missing 'manifest.json'."
    );

    let missing_folders = temp.path().join("missing-folders.zip");
    write_zip_entries(
        &missing_folders,
        &[entry("manifest.json", valid_manifest.to_vec())],
    );
    assert_eq!(
        ImportPlanner::create_plan(&missing_folders, &s.folders)
            .unwrap_err()
            .to_string(),
        "Backup archive is missing 'folders.json'."
    );

    let bad_manifest = temp.path().join("bad-manifest.zip");
    write_zip_entries(
        &bad_manifest,
        &[
            entry("manifest.json", b"not json".to_vec()),
            entry("folders.json", empty_folders.to_vec()),
        ],
    );
    assert_eq!(
        ImportPlanner::create_plan(&bad_manifest, &s.folders)
            .unwrap_err()
            .to_string(),
        "Failed to parse 'manifest.json' from backup archive."
    );

    let bad_folders = temp.path().join("bad-folders.zip");
    write_zip_entries(
        &bad_folders,
        &[
            entry("manifest.json", valid_manifest.to_vec()),
            entry("folders.json", b"not json".to_vec()),
        ],
    );
    assert_eq!(
        ImportPlanner::create_plan(&bad_folders, &s.folders)
            .unwrap_err()
            .to_string(),
        "Failed to parse 'folders.json' from backup archive."
    );

    let schema_zero = temp.path().join("schema-zero.zip");
    let zero_manifest = br#"{"appVersion":"0.1.0","schemaVersion":0,"machineName":"M","monitors":[],"fileChecksums":{},"folderIcons":{}}"#;
    write_zip_entries(
        &schema_zero,
        &[
            entry("manifest.json", zero_manifest.to_vec()),
            entry("folders.json", empty_folders.to_vec()),
        ],
    );
    assert_eq!(
        ImportPlanner::create_plan(&schema_zero, &s.folders)
            .unwrap_err()
            .to_string(),
        "Backup schema version 0 is not supported by this version of GlassFolders."
    );
}
