//! Crash-safe file writes and reads (port of `Core/Storage/AtomicFile.cs`).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The one platform-specific step of an atomic save: put the finished temp file
/// in place while keeping the previous file as `.bak`.
///
/// On Windows the final app uses `ReplaceFileW` (implemented in `gf-win`, where
/// it can keep the old file's metadata and swap in one atomic operation).
/// [`StdFileReplacer`] is the `std::fs` fallback used by `gf-core` and its tests.
pub trait FileReplacer: Send + Sync {
    /// Replaces `destination` with `replacement`, keeping the old `destination`
    /// as `backup`. Same argument roles as `ReplaceFileW`.
    fn replace(&self, destination: &Path, replacement: &Path, backup: &Path) -> io::Result<()>;
}

/// `std::fs` fallback for [`FileReplacer`]: rename the old file to the backup,
/// then rename the temp file into place. Unlike `ReplaceFileW` this is two
/// steps, but it leaves the same files and contents.
pub struct StdFileReplacer;

impl FileReplacer for StdFileReplacer {
    fn replace(&self, destination: &Path, replacement: &Path, backup: &Path) -> io::Result<()> {
        fs::rename(destination, backup)?;
        match fs::rename(replacement, destination) {
            Ok(()) => Ok(()),
            Err(err) => {
                let _ = fs::rename(backup, destination);
                Err(err)
            }
        }
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Writes UTF-8 text without a BOM using [`StdFileReplacer`].
pub fn write_all_text(path: &Path, contents: &str) -> io::Result<()> {
    write_all_text_with(path, contents, &StdFileReplacer)
}

/// Writes UTF-8 text without a BOM through `replacer`.
pub fn write_all_text_with(
    path: &Path,
    contents: &str,
    replacer: &dyn FileReplacer,
) -> io::Result<()> {
    write_all_bytes_with(path, contents.as_bytes(), replacer)
}

/// Writes bytes atomically using [`StdFileReplacer`].
pub fn write_all_bytes(path: &Path, contents: &[u8]) -> io::Result<()> {
    write_all_bytes_with(path, contents, &StdFileReplacer)
}

/// Writes bytes crash-safely: `<path>.tmp` is written through and flushed to
/// disk, then swapped into place keeping the previous file as `<path>.bak`.
/// When there was no file yet, the temp file is simply moved into place.
pub fn write_all_bytes_with(
    path: &Path,
    contents: &[u8],
    replacer: &dyn FileReplacer,
) -> io::Result<()> {
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let tmp = sibling(path, ".tmp");
    let bak = sibling(path, ".bak");
    {
        let mut file = create_write_through(&tmp)?;
        file.write_all(contents)?;
        file.sync_all()?;
    }
    if path.exists() {
        replacer.replace(path, &tmp, &bak)
    } else {
        fs::rename(&tmp, path)
    }
}

/// Opens the temp file with `FILE_FLAG_WRITE_THROUGH` on Windows, matching
/// C#'s `FileOptions.WriteThrough`.
fn create_write_through(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_WRITE_THROUGH: u32 = 0x8000_0000;
        options.custom_flags(FILE_FLAG_WRITE_THROUGH);
    }
    options.open(path)
}

/// Reads the main file; if it is missing or `is_valid` rejects it, falls back
/// to the `.bak` copy. Returns `None` when neither yields valid text.
///
/// Like C#'s `File.ReadAllText`, a UTF-8/UTF-16 byte order mark is detected and
/// stripped. Files are read as text the way C# reads them; unreadable files
/// are skipped, as C# catches `IOException` and `UnauthorizedAccessException`.
pub fn read_with_fallback(path: &Path, is_valid: impl Fn(&str) -> bool) -> Option<String> {
    for candidate in [path.to_path_buf(), sibling(path, ".bak")] {
        let Ok(text) = read_text(&candidate) else {
            continue;
        };
        if is_valid(&text) {
            return Some(text);
        }
    }
    None
}

fn read_text(path: &Path) -> io::Result<String> {
    let bytes = fs::read(path)?;
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return utf8(rest.to_vec());
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, u16::from_be_bytes);
    }
    utf8(bytes)
}

fn utf8(bytes: Vec<u8>) -> io::Result<String> {
    String::from_utf8(bytes).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

fn utf16(bytes: &[u8], decode: fn([u8; 2]) -> u16) -> io::Result<String> {
    let (chunks, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "odd number of bytes in UTF-16 text",
        ));
    }
    let units: Vec<u16> = chunks.iter().map(|pair| decode(*pair)).collect();
    String::from_utf16(&units).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn p(dir: &Path, name: &str) -> PathBuf {
        dir.join(name)
    }

    #[test]
    fn write_creates_folder_and_file() {
        let temp = tempfile::tempdir().unwrap();
        let path = p(temp.path(), "a.json");
        write_all_text(&path, "one").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "one");
        assert!(!p(temp.path(), "a.json.tmp").exists());
    }

    #[test]
    fn write_creates_missing_parent_folders() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("nested").join("deeper").join("a.json");
        write_all_text(&path, "one").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "one");
    }

    #[test]
    fn overwrite_keeps_previous_version_as_bak() {
        let temp = tempfile::tempdir().unwrap();
        let path = p(temp.path(), "a.json");
        write_all_text(&path, "one").unwrap();
        write_all_text(&path, "two").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(
            fs::read_to_string(p(temp.path(), "a.json.bak")).unwrap(),
            "one"
        );
    }

    #[test]
    fn fallback_reads_bak_when_main_is_invalid() {
        let temp = tempfile::tempdir().unwrap();
        let path = p(temp.path(), "a.json");
        write_all_text(&path, "good").unwrap();
        write_all_text(&path, "good2").unwrap();
        fs::write(&path, "corrupt").unwrap();
        assert_eq!(
            read_with_fallback(&path, |t| t.starts_with("good")),
            Some("good".to_owned())
        );
    }

    #[test]
    fn fallback_returns_null_when_nothing_valid() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(
            read_with_fallback(&p(temp.path(), "missing.json"), |_| true),
            None
        );
    }

    #[test]
    fn fallback_returns_null_when_both_main_and_bak_are_corrupt() {
        let temp = tempfile::tempdir().unwrap();
        let path = p(temp.path(), "a.json");
        write_all_text(&path, "bad1").unwrap();
        write_all_text(&path, "bad2").unwrap();
        assert_eq!(read_with_fallback(&path, |t| t.starts_with("good")), None);
    }

    #[test]
    fn text_is_written_as_utf8_without_bom() {
        let temp = tempfile::tempdir().unwrap();
        let path = p(temp.path(), "a.json");
        write_all_text(&path, "{\"name\":\"caf\u{e9}\"}").unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        assert_eq!(
            std::str::from_utf8(&bytes).unwrap(),
            "{\"name\":\"caf\u{e9}\"}"
        );
    }

    #[test]
    fn fallback_reads_files_with_utf8_or_utf16_bom_like_csharp() {
        let temp = tempfile::tempdir().unwrap();
        let path = p(temp.path(), "a.json");

        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice("{\"v\":1}".as_bytes());
        fs::write(&path, utf8_bom).unwrap();
        assert_eq!(
            read_with_fallback(&path, |t| t == "{\"v\":1}"),
            Some("{\"v\":1}".to_owned())
        );

        let mut utf16_le = vec![0xFF, 0xFE];
        for unit in "{\"v\":2}".encode_utf16() {
            utf16_le.extend_from_slice(&unit.to_le_bytes());
        }
        fs::write(&path, utf16_le).unwrap();
        assert_eq!(
            read_with_fallback(&path, |t| t == "{\"v\":2}"),
            Some("{\"v\":2}".to_owned())
        );
    }

    struct RecordingReplacer {
        calls: Mutex<Vec<(PathBuf, PathBuf, PathBuf)>>,
    }

    impl FileReplacer for RecordingReplacer {
        fn replace(&self, destination: &Path, replacement: &Path, backup: &Path) -> io::Result<()> {
            self.calls.lock().unwrap().push((
                destination.to_path_buf(),
                replacement.to_path_buf(),
                backup.to_path_buf(),
            ));
            StdFileReplacer.replace(destination, replacement, backup)
        }
    }

    #[test]
    fn replacer_is_used_only_when_overwriting() {
        let temp = tempfile::tempdir().unwrap();
        let path = p(temp.path(), "a.json");
        let replacer = RecordingReplacer {
            calls: Mutex::new(Vec::new()),
        };

        write_all_text_with(&path, "one", &replacer).unwrap();
        assert!(replacer.calls.lock().unwrap().is_empty());

        write_all_text_with(&path, "two", &replacer).unwrap();
        let calls = replacer.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, path);
        assert_eq!(calls[0].1, p(temp.path(), "a.json.tmp"));
        assert_eq!(calls[0].2, p(temp.path(), "a.json.bak"));
        drop(calls);

        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(
            fs::read_to_string(p(temp.path(), "a.json.bak")).unwrap(),
            "one"
        );
    }
}
