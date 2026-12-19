//! Port of `Icons/ItemIconFiles.cs`.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

/// The app's own copies of pictures chosen as item icons.
pub struct ItemIconFiles;

impl ItemIconFiles {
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

    #[test]
    fn delete_copy_removes_only_files_inside_the_directory() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let target = dir.join("icons");
        fs::create_dir_all(&target).unwrap();
        let inside = target.join("abc123-1.png");
        fs::write(&inside, [1, 2]).unwrap();
        let outside = dir.join("keep.png");
        fs::write(&outside, [9, 9]).unwrap();

        ItemIconFiles::delete_copy(Some(outside.to_str().unwrap()), &target);
        assert!(outside.is_file());

        ItemIconFiles::delete_copy(Some(inside.to_str().unwrap()), &target);
        assert!(!inside.exists());

        ItemIconFiles::delete_copy(None, &target);
        ItemIconFiles::delete_copy(Some(""), &target);
        let sneaky = target.join("..").join("keep.png");
        ItemIconFiles::delete_copy(Some(sneaky.to_str().unwrap()), &target);
        assert!(outside.is_file());
    }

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
}
