//! Port of `Icons/ItemIconFiles.cs`.
//!
//! The app's own copies of pictures chosen as item icons. A picture is only
//! ever copied and decoded as an image; nothing the user picks is run. Only
//! files inside the app's item-icons folder are ever deleted.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The app's own copies of pictures chosen as item icons.
pub struct ItemIconFiles;

impl ItemIconFiles {
    /// The largest picture accepted for an item icon. A 256 x 256 PNG is a few
    /// tens of kilobytes.
    pub const MAX_BYTES: u64 = 2 * 1024 * 1024;

    /// Below this size (in pixels, the longer side) a picture is likely to look
    /// soft and the user is warned.
    pub const MIN_RECOMMENDED_PIXELS: i32 = 128;

    /// The size the dialog recommends.
    pub const RECOMMENDED_PIXELS: i32 = 256;

    /// Shown wherever a picture is chosen.
    pub const RECOMMENDATION_TEXT: &str =
        "Recommended: a square PNG, 256 x 256 px, with a transparent background.";

    /// Copies `source_path` into `directory` under a name made from the item
    /// id. Refuses a missing, empty, oversized or unsupported file with
    /// [`ItemIconStoreError::InvalidData`], mirrors C#'s `InvalidDataException`.
    pub fn store(
        source_path: &Path,
        item_id: &str,
        directory: &Path,
    ) -> Result<PathBuf, ItemIconStoreError> {
        let metadata = fs::metadata(source_path)
            .ok()
            .filter(|metadata| metadata.is_file());
        let Some(metadata) = metadata else {
            return Err(ItemIconStoreError::invalid("The file does not exist."));
        };

        let extension = dotnet_extension(source_path);
        if !is_picture_extension(&extension) {
            return Err(ItemIconStoreError::invalid(format!(
                "'{extension}' is not a supported picture type. Use PNG, JPG, BMP, GIF, ICO or TIFF."
            )));
        }
        if metadata.len() == 0 {
            return Err(ItemIconStoreError::invalid("The file is empty."));
        }
        if metadata.len() > Self::MAX_BYTES {
            return Err(ItemIconStoreError::invalid(format!(
                "The picture is {} KB; the limit for an icon is {} MB.",
                metadata.len() / 1024,
                Self::MAX_BYTES / (1024 * 1024)
            )));
        }

        fs::create_dir_all(directory)?;
        let copy = directory.join(format!(
            "{}-{}{}",
            safe_name(item_id),
            utc_now_ticks(),
            extension
        ));
        let mut source = fs::File::open(source_path)?;
        let mut destination = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&copy)?;
        if let Err(error) = io::copy(&mut source, &mut destination) {
            drop(destination);
            let _ = fs::remove_file(&copy);
            return Err(error.into());
        }
        Ok(copy)
    }

    /// Removes the app's copy of an icon. Files outside `directory` are never
    /// touched. A copy that cannot be removed is harmless; it only takes a
    /// little disk space.
    pub fn delete_copy(path: Option<&str>, directory: &Path) {
        let Some(path) = path.filter(|path| !path.is_empty()) else {
            return;
        };
        let Ok(directory) = full_path(directory) else {
            return;
        };
        let full = match full_path(Path::new(path)) {
            Ok(full) => full,
            Err(_) => return,
        };

        let mut root = directory.into_os_string();
        root.push(std::path::MAIN_SEPARATOR_STR);

        let root = root.to_string_lossy().to_lowercase();
        let full_text = full.to_string_lossy().to_lowercase();
        if full_text.starts_with(&root) && full.is_file() {
            let _ = fs::remove_file(&full);
        }
    }
}

/// Why [`ItemIconFiles::store`] refused or failed to copy a picture.
#[derive(Debug)]
pub enum ItemIconStoreError {
    /// The chosen file is missing, empty, too large or not a supported picture
    /// (C#'s `InvalidDataException`).
    InvalidData(String),
    /// The directory or copy could not be written (C#'s IO exceptions).
    Io(io::Error),
}

impl ItemIconStoreError {
    fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidData(message.into())
    }
}

impl fmt::Display for ItemIconStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidData(message) => f.write_str(message),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ItemIconStoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidData(_) => None,
            Self::Io(error) => Some(error),
        }
    }
}

impl From<io::Error> for ItemIconStoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// The extensions `ZipSafety.IsPictureExtension` accepts, lowercase with the
/// leading dot.
pub(crate) fn is_picture_extension(extension: &str) -> bool {
    matches!(
        extension,
        ".png" | ".jpg" | ".jpeg" | ".bmp" | ".gif" | ".ico" | ".tif" | ".tiff"
    )
}

/// .NET `Path.GetExtension(path).ToLowerInvariant()`: the extension of the last
/// path segment including its dot, or empty when there is none or the dot is
/// the last character.
fn dotnet_extension(path: &Path) -> String {
    let chars: Vec<char> = path.to_string_lossy().chars().collect();
    let length = chars.len();
    for i in (0..length).rev() {
        let ch = chars[i];
        if ch == '.' {
            if i != length - 1 {
                return chars[i..].iter().collect::<String>().to_lowercase();
            }
            return String::new();
        }
        if ch == '\\' || ch == '/' || ch == ':' {
            break;
        }
    }
    String::new()
}

/// Only ASCII letters and digits from the item id, at most 32 characters, so a
/// strange id can never leave the directory.
fn safe_name(id: &str) -> String {
    let name: String = id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(32)
        .collect();
    if name.is_empty() {
        "item".to_owned()
    } else {
        name
    }
}

/// C# `DateTime.UtcNow.Ticks`: 100 ns intervals since 0001-01-01.
fn utc_now_ticks() -> u64 {
    const TICKS_AT_UNIX_EPOCH: u64 = 621_355_968_000_000_000;
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    TICKS_AT_UNIX_EPOCH + since.as_secs() * 10_000_000 + u64::from(since.subsec_nanos()) / 100
}

/// `Path.GetFullPath`: makes `path` absolute against the current directory and
/// resolves `.` and `..` lexically (without touching the file system).
fn full_path(path: &Path) -> io::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    Ok(normalize(&absolute))
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    // ----- ItemIconFilesTests -----

    #[test]
    fn store_copies_the_picture_into_the_directory_and_leaves_the_original() {
        let temp = tempfile::tempdir().unwrap();
        let source_path = source(temp.path(), "logo.PNG", &[1, 2, 3, 4]);
        let target = temp.path().join("icons");

        let copy = ItemIconFiles::store(&source_path, "abc123", &target).unwrap();

        assert!(copy.starts_with(&target));
        assert_eq!(copy.extension().and_then(|e| e.to_str()), Some("png"));
        let file_name = copy.file_name().unwrap().to_string_lossy();
        assert!(file_name.contains("abc123"), "{file_name}");
        assert_eq!(fs::read(&copy).unwrap(), vec![1, 2, 3, 4]);
        assert!(source_path.is_file());
    }

    #[test]
    fn store_gives_each_choice_its_own_file_so_the_cache_can_tell_them_apart() {
        let temp = tempfile::tempdir().unwrap();
        let source_path = source(temp.path(), "a.png", &[1, 2, 3]);
        let target = temp.path().join("icons");
        let first = ItemIconFiles::store(&source_path, "item", &target).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let second = ItemIconFiles::store(&source_path, "item", &target).unwrap();
        assert_ne!(first, second);
    }

    #[test]
    fn store_keeps_an_odd_item_id_from_escaping_the_directory() {
        let temp = tempfile::tempdir().unwrap();
        let source_path = source(temp.path(), "a.png", &[1, 2, 3]);
        let target = temp.path().join("icons");

        let copy = ItemIconFiles::store(&source_path, r"..\..\evil", &target).unwrap();

        assert_eq!(copy.parent(), Some(target.as_path()));
    }

    #[test]
    fn store_rejects_files_that_are_not_pictures() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("icons");
        for name in ["logo.exe", "notes.txt", "script.ps1", "noextension"] {
            let source_path = source(temp.path(), name, &[1, 2, 3]);
            let result = ItemIconFiles::store(&source_path, "x", &target);
            assert!(
                matches!(&result, Err(ItemIconStoreError::InvalidData(_))),
                "{name}: {result:?}"
            );
            assert!(!target.exists());
        }
    }

    #[test]
    fn store_rejects_a_missing_empty_or_oversized_file() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("icons");
        let missing = temp.path().join("gone.png");
        assert!(matches!(
            ItemIconFiles::store(&missing, "x", &target),
            Err(ItemIconStoreError::InvalidData(_))
        ));
        let empty = source(temp.path(), "empty.png", &[]);
        assert!(matches!(
            ItemIconFiles::store(&empty, "x", &target),
            Err(ItemIconStoreError::InvalidData(_))
        ));
        let big = source(
            temp.path(),
            "big.png",
            &vec![0u8; (ItemIconFiles::MAX_BYTES + 1) as usize],
        );
        assert!(matches!(
            ItemIconFiles::store(&big, "x", &target),
            Err(ItemIconStoreError::InvalidData(_))
        ));
        assert!(!target.exists() || fs::read_dir(&target).unwrap().next().is_none());
    }

    #[test]
    fn store_accepts_a_file_exactly_at_the_limit() {
        let temp = tempfile::tempdir().unwrap();
        let source_path = source(
            temp.path(),
            "limit.png",
            &vec![0u8; ItemIconFiles::MAX_BYTES as usize],
        );
        let target = temp.path().join("icons");
        let copy = ItemIconFiles::store(&source_path, "x", &target).unwrap();
        assert!(copy.is_file());
    }

    #[test]
    fn delete_copy_removes_only_files_inside_the_directory() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("icons");
        let source_path = source(temp.path(), "a.png", &[1, 2]);
        let inside = ItemIconFiles::store(&source_path, "x", &target).unwrap();
        let outside = source(temp.path(), "keep.png", &[9, 9]);

        ItemIconFiles::delete_copy(outside.to_str(), &target);
        assert!(outside.is_file());

        ItemIconFiles::delete_copy(inside.to_str(), &target);
        assert!(!inside.exists());

        ItemIconFiles::delete_copy(None, &target);
        ItemIconFiles::delete_copy(Some(""), &target);
        let sneaky = target.join("..").join("keep.png");
        ItemIconFiles::delete_copy(sneaky.to_str(), &target);
        assert!(outside.is_file());
    }

    #[test]
    fn the_recommendation_names_the_size() {
        assert!(ItemIconFiles::RECOMMENDATION_TEXT.contains("256 x 256"));
        assert_eq!(ItemIconFiles::RECOMMENDED_PIXELS, 256);
        assert_eq!(ItemIconFiles::MIN_RECOMMENDED_PIXELS, 128);
    }

    // ----- Extras -----

    #[test]
    fn delete_copy_ignores_a_missing_file_and_a_sibling_with_a_shared_prefix() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("icons");
        fs::create_dir_all(&target).unwrap();
        let sibling = temp.path().join("icons-old");
        fs::create_dir_all(&sibling).unwrap();
        let other = sibling.join("abc.png");
        fs::write(&other, [1]).unwrap();

        ItemIconFiles::delete_copy(Some(target.join("gone.png").to_str().unwrap()), &target);
        ItemIconFiles::delete_copy(Some(other.to_str().unwrap()), &target);
        assert!(other.is_file());
    }

    #[cfg(windows)]
    #[test]
    fn delete_copy_matches_the_directory_case_insensitively() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("icons");
        fs::create_dir_all(&target).unwrap();
        let inside = target.join("abc.png");
        fs::write(&inside, [1]).unwrap();
        let upper_target = PathBuf::from(target.to_string_lossy().to_uppercase());
        let upper_file = PathBuf::from(inside.to_string_lossy().to_uppercase());

        ItemIconFiles::delete_copy(Some(upper_file.to_str().unwrap()), &upper_target);
        assert!(!inside.exists());
    }

    #[test]
    fn full_path_resolves_relative_segments_lexically() {
        let root = if cfg!(windows) { r"C:\work" } else { "/work" };
        let resolved =
            full_path(&Path::new(root).join("icons").join("..").join("keep.png")).unwrap();
        assert_eq!(resolved, Path::new(root).join("keep.png"));
    }

    #[test]
    fn store_uses_fallback_name_and_extension_rules() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("icons");
        let source_path = source(temp.path(), "scan.JPEG", &[1]);
        let copy = ItemIconFiles::store(&source_path, r"..\..", &target).unwrap();
        let name = copy.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("item-"), "{name}");
        assert!(name.ends_with(".jpeg"), "{name}");

        assert_eq!(dotnet_extension(Path::new("photo.TIFF")), ".tiff");
        assert_eq!(dotnet_extension(Path::new(r"C:\pics.v1\file")), "");
        assert_eq!(dotnet_extension(Path::new("noextension")), "");
        assert_eq!(dotnet_extension(Path::new("trailing.")), "");
        assert_eq!(dotnet_extension(Path::new(".hidden")), ".hidden");
    }

    #[test]
    fn store_reports_io_errors_separately_from_invalid_files() {
        let temp = tempfile::tempdir().unwrap();
        let source_path = source(temp.path(), "a.png", &[1]);
        // A file where the icons directory should go cannot hold copies.
        let blocked = temp.path().join("blocked");
        fs::write(&blocked, [0]).unwrap();
        let result = ItemIconFiles::store(&source_path, "x", &blocked);
        assert!(
            matches!(result, Err(ItemIconStoreError::Io(_))),
            "{result:?}"
        );
    }
}

#[cfg(test)]
mod folder_manager_tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    use super::ItemIconFiles;
    use crate::config::ConfigurationManager;
    use crate::folders::FolderManager;
    use crate::model::{FolderDef, FolderItem};

    struct Setup {
        _temp: tempfile::TempDir,
        root: PathBuf,
        icons_dir: PathBuf,
        config: Arc<ConfigurationManager>,
        manager: FolderManager,
        folder: FolderDef,
        item_id: String,
    }

    fn new_setup() -> Setup {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        let icons_dir = root.join("item-icons");
        let config = Arc::new(ConfigurationManager::new(Some(temp.path())));
        let mut manager = FolderManager::new(Arc::clone(&config));
        manager.set_item_icons_directory(&icons_dir);
        let folder = manager.create_folder("Tools", None, None, "Folder", 0, 0);
        let item = FolderItem {
            display_name: "Editor".to_owned(),
            target_path: r"C:\Tools\edit.exe".to_owned(),
            ..FolderItem::default()
        };
        let item_id = item.id.clone();
        assert!(manager.add_item(&folder.id, item));
        Setup {
            _temp: temp,
            root,
            icons_dir,
            config,
            manager,
            folder,
            item_id,
        }
    }

    impl Setup {
        fn new_copy(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let source = self.root.join(name);
            fs::write(&source, bytes).unwrap();
            ItemIconFiles::store(&source, &self.item_id, &self.icons_dir).unwrap()
        }
    }

    fn chosen_icon(manager: &FolderManager, folder: &FolderDef, item_id: &str) -> Option<String> {
        manager
            .get_folder(&folder.id)
            .unwrap()
            .find_item(item_id)
            .unwrap()
            .custom_icon_path
            .clone()
    }

    // ----- ItemIconFolderManagerTests -----

    #[test]
    fn set_item_icon_stores_the_path_and_it_survives_a_reload() {
        let mut setup = new_setup();
        let copy = setup.new_copy("pic.png", &[1, 2, 3, 4]);
        let copy_text = copy.to_str().unwrap().to_owned();
        assert!(
            setup
                .manager
                .set_item_icon(&setup.folder.id, &setup.item_id, Some(&copy_text))
        );

        let reloaded = FolderManager::new(Arc::clone(&setup.config));
        assert_eq!(
            chosen_icon(&reloaded, &setup.folder, &setup.item_id),
            Some(copy_text)
        );
    }

    #[test]
    fn items_without_a_chosen_icon_have_none() {
        let setup = new_setup();
        assert_eq!(
            chosen_icon(&setup.manager, &setup.folder, &setup.item_id),
            None
        );
    }

    #[test]
    fn choosing_another_icon_removes_the_copy_it_replaces() {
        let mut setup = new_setup();
        let first = setup.new_copy("a.png", &[1, 2, 3, 4]);
        assert!(
            setup
                .manager
                .set_item_icon(&setup.folder.id, &setup.item_id, first.to_str())
        );
        std::thread::sleep(Duration::from_millis(5));
        let second = setup.new_copy("b.png", &[1, 2, 3, 4]);

        assert!(
            setup
                .manager
                .set_item_icon(&setup.folder.id, &setup.item_id, second.to_str())
        );

        assert!(!first.exists());
        assert!(second.is_file());
        assert_eq!(
            chosen_icon(&setup.manager, &setup.folder, &setup.item_id).as_deref(),
            second.to_str()
        );
    }

    #[test]
    fn reset_goes_back_to_the_windows_icon_and_removes_the_copy() {
        let mut setup = new_setup();
        let copy = setup.new_copy("pic.png", &[1, 2, 3, 4]);
        assert!(
            setup
                .manager
                .set_item_icon(&setup.folder.id, &setup.item_id, copy.to_str())
        );

        assert!(
            setup
                .manager
                .set_item_icon(&setup.folder.id, &setup.item_id, None)
        );

        assert_eq!(
            chosen_icon(&setup.manager, &setup.folder, &setup.item_id),
            None
        );
        assert!(!copy.exists());
        let reloaded = FolderManager::new(Arc::clone(&setup.config));
        assert_eq!(chosen_icon(&reloaded, &setup.folder, &setup.item_id), None);
    }

    #[test]
    fn removing_the_item_removes_its_copy_but_never_the_original_picture() {
        let mut setup = new_setup();
        let original = setup.root.join("original.png");
        fs::write(&original, [5, 5, 5]).unwrap();
        let copy = ItemIconFiles::store(&original, &setup.item_id, &setup.icons_dir).unwrap();
        assert!(
            setup
                .manager
                .set_item_icon(&setup.folder.id, &setup.item_id, copy.to_str())
        );

        assert!(setup.manager.remove_item(&setup.folder.id, &setup.item_id));

        assert!(!copy.exists());
        assert!(original.is_file());
    }

    #[test]
    fn deleting_the_folder_removes_the_copies_of_all_its_items() {
        let mut setup = new_setup();
        let second = FolderItem {
            display_name: "Second".to_owned(),
            target_path: r"C:\Tools\two.exe".to_owned(),
            ..FolderItem::default()
        };
        let second_id = second.id.clone();
        assert!(setup.manager.add_item(&setup.folder.id, second));
        let c1 = setup.new_copy("one.png", &[1, 2, 3, 4]);
        let source2 = setup.root.join("two.png");
        fs::write(&source2, [7, 7]).unwrap();
        let c2 = ItemIconFiles::store(&source2, &second_id, &setup.icons_dir).unwrap();
        assert!(
            setup
                .manager
                .set_item_icon(&setup.folder.id, &setup.item_id, c1.to_str())
        );
        assert!(
            setup
                .manager
                .set_item_icon(&setup.folder.id, &second_id, c2.to_str())
        );

        assert!(setup.manager.delete_folder(&setup.folder.id));

        assert!(!c1.exists());
        assert!(!c2.exists());
    }

    #[test]
    fn renaming_keeps_the_chosen_icon() {
        let mut setup = new_setup();
        let copy = setup.new_copy("pic.png", &[1, 2, 3, 4]);
        assert!(
            setup
                .manager
                .set_item_icon(&setup.folder.id, &setup.item_id, copy.to_str())
        );

        assert!(
            setup
                .manager
                .rename_item(&setup.folder.id, &setup.item_id, Some("Renamed"))
        );

        let item = setup
            .manager
            .get_folder(&setup.folder.id)
            .unwrap()
            .find_item(&setup.item_id)
            .unwrap();
        assert_eq!(item.custom_icon_path.as_deref(), copy.to_str());
        assert_eq!(item.display_name, "Renamed");
    }

    #[test]
    fn unknown_ids_change_nothing() {
        let mut setup = new_setup();
        assert!(
            !setup
                .manager
                .set_item_icon("nope", &setup.item_id, Some("x.png"))
        );
        assert!(
            !setup
                .manager
                .set_item_icon(&setup.folder.id, "nope", Some("x.png"))
        );
    }

    #[test]
    fn setting_the_same_icon_again_does_not_delete_it() {
        let mut setup = new_setup();
        let copy = setup.new_copy("pic.png", &[1, 2, 3, 4]);
        assert!(
            setup
                .manager
                .set_item_icon(&setup.folder.id, &setup.item_id, copy.to_str())
        );
        assert!(
            setup
                .manager
                .set_item_icon(&setup.folder.id, &setup.item_id, copy.to_str())
        );
        assert!(copy.is_file());
    }
}
