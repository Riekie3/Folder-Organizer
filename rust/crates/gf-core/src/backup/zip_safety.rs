//! Port of `Backup/ZipSafety.cs`.
//!
//! Security validator for backup ZIP archives. Protects against zip slip
//! path traversal, zip bombs (excessive file size/count), and untrusted
//! executable payload injection.

use std::io::{self, Read, Seek};

use sha2::{Digest, Sha256};

use super::BackupError;

/// Security checks shared by backups and imports.
pub struct ZipSafety;

const DISALLOWED_EXTENSIONS: &[&str] = &[
    ".exe", ".bat", ".cmd", ".dll", ".vbs", ".ps1", ".scr", ".msi", ".com", ".cpl", ".sys", ".drv",
];

const ALLOWED_ROOT_ENTRIES: &[&str] = &["manifest.json", "folders.json", "settings.json"];

const ALLOWED_ICON_EXTENSIONS: &[&str] = &[".png", ".ico"];

const ALLOWED_PICTURE_EXTENSIONS: &[&str] = &[
    ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".ico", ".tif", ".tiff",
];

impl ZipSafety {
    pub const MAX_TOTAL_SIZE_BYTES: u64 = 50 * 1024 * 1024;
    pub const MAX_PICTURE_BYTES: u64 = 10 * 1024 * 1024;
    pub const MAX_ENTRY_COUNT: usize = 500;
    pub const MAX_COMPRESSION_RATIO: u64 = 100;

    /// C#'s `AllowedPictureExtensions.Contains(extension)`: case-insensitive.
    pub fn is_picture_extension(extension: &str) -> bool {
        contains_ignore_case(ALLOWED_PICTURE_EXTENSIONS, extension)
    }

    /// Validates every entry of an opened archive against the limits above.
    pub fn validate_archive<R: Read + Seek>(
        archive: &mut zip::ZipArchive<R>,
    ) -> Result<(), BackupError> {
        if archive.len() > Self::MAX_ENTRY_COUNT {
            return Err(BackupError::invalid_operation(format!(
                "Backup archive contains {} entries, exceeding the maximum safe limit of {}.",
                archive.len(),
                Self::MAX_ENTRY_COUNT
            )));
        }

        let mut total_size: u64 = 0;
        for index in 0..archive.len() {
            let (name, length, compressed_length) = {
                let entry = archive.by_index(index)?;
                (
                    entry.name()?.into_owned(),
                    entry.size(),
                    entry.compressed_size(),
                )
            };
            Self::validate_entry(&name, length, compressed_length, &mut total_size)?;
        }
        Ok(())
    }

    /// Validates one archive entry. `full_name` is the raw entry name that
    /// appears in error messages; backslashes are treated as separators for
    /// the checks (as C# replaces them with `/` before checking).
    pub fn validate_entry(
        full_name: &str,
        length: u64,
        compressed_length: u64,
        current_total_size: &mut u64,
    ) -> Result<(), BackupError> {
        let name = full_name.replace('\\', "/");

        // Path traversal check
        if name.starts_with('/')
            || name.contains("/../")
            || name.starts_with("../")
            || name.ends_with("/..")
            || name == ".."
        {
            return Err(BackupError::invalid_operation(format!(
                "Insecure path traversal detected in archive entry: '{full_name}'."
            )));
        }

        // Windows drive letter check (e.g. C:/)
        if name.len() >= 2 && name.as_bytes()[1] == b':' {
            return Err(BackupError::invalid_operation(format!(
                "Absolute drive-letter path detected in archive entry: '{full_name}'."
            )));
        }

        // Disallowed executable extensions
        let extension = extension_of(&name);
        if !extension.is_empty() && contains_ignore_case(DISALLOWED_EXTENSIONS, extension) {
            return Err(BackupError::invalid_operation(format!(
                "Executable or script file type '{extension}' is not permitted in backup archives."
            )));
        }

        // Backup archives hold configuration and pictures only. Anything else
        // is either a mistake or a payload.
        if !is_allowed_entry(&name) {
            return Err(BackupError::invalid_operation(format!(
                "Unexpected file '{full_name}' is not permitted in backup archives."
            )));
        }

        // Size accumulation and bomb protection
        *current_total_size += length;
        if *current_total_size > Self::MAX_TOTAL_SIZE_BYTES {
            return Err(BackupError::invalid_operation(format!(
                "Archive contents exceed maximum safe uncompressed size limit of {} MB.",
                Self::MAX_TOTAL_SIZE_BYTES / (1024 * 1024)
            )));
        }

        if length > 0 {
            if compressed_length == 0 {
                return Err(BackupError::invalid_operation(format!(
                    "Archive entry '{full_name}' claims contents but has no compressed size."
                )));
            }
            if length > compressed_length.saturating_mul(Self::MAX_COMPRESSION_RATIO) {
                return Err(BackupError::invalid_operation(format!(
                    "Archive entry '{full_name}' expands more than {}:1 and is treated as a decompression bomb.",
                    Self::MAX_COMPRESSION_RATIO
                )));
            }
        }
        Ok(())
    }

    /// SHA-256 of `data` as lowercase hexadecimal (C# `Convert.ToHexStringLower`).
    pub fn compute_sha256(data: &[u8]) -> String {
        hex_lower(&Sha256::digest(data))
    }

    /// SHA-256 of a stream as lowercase hexadecimal.
    pub fn compute_sha256_stream(reader: &mut impl Read) -> io::Result<String> {
        let mut hasher = Sha256::new();
        let mut chunk = [0u8; 64 * 1024];
        loop {
            let read = reader.read(&mut chunk)?;
            if read == 0 {
                break;
            }
            hasher.update(&chunk[..read]);
        }
        Ok(hex_lower(&hasher.finalize()))
    }

    /// Reads an entry, never allocating more than `max_bytes`. The declared
    /// length can lie in a hand-made archive, so the limit is enforced while
    /// reading too.
    pub fn read_all_bytes(
        entry_name: &str,
        declared_length: u64,
        reader: &mut impl Read,
        max_bytes: u64,
    ) -> Result<Vec<u8>, BackupError> {
        let limit_megabytes = max_bytes / (1024 * 1024);
        if declared_length > max_bytes {
            return Err(BackupError::invalid_operation(format!(
                "Archive entry '{entry_name}' is larger than the {limit_megabytes} MB limit."
            )));
        }

        let mut bytes = Vec::with_capacity(declared_length.min(max_bytes) as usize);
        let mut chunk = [0u8; 64 * 1024];
        let mut total: u64 = 0;
        loop {
            let read = reader.read(&mut chunk)?;
            if read == 0 {
                break;
            }
            total += read as u64;
            if total > max_bytes {
                return Err(BackupError::invalid_operation(format!(
                    "Archive entry '{entry_name}' expands past the {limit_megabytes} MB limit."
                )));
            }
            bytes.extend_from_slice(&chunk[..read]);
        }
        Ok(bytes)
    }
}

fn contains_ignore_case(set: &[&str], value: &str) -> bool {
    set.iter().any(|entry| entry.eq_ignore_ascii_case(value))
}

/// `.NET` `Path.GetExtension(name)` for a slash-normalized archive entry:
/// the extension including its dot, or empty when there is none or the dot is
/// the last character. Both separators and the volume separator stop the scan.
pub(crate) fn extension_of(name: &str) -> &str {
    let length = name.len();
    for (index, ch) in name.char_indices().rev() {
        if ch == '.' {
            return if index + 1 == length {
                ""
            } else {
                &name[index..]
            };
        }
        if ch == '\\' || ch == '/' || ch == ':' {
            break;
        }
    }
    ""
}

fn is_allowed_entry(name: &str) -> bool {
    if contains_ignore_case(ALLOWED_ROOT_ENTRIES, name) {
        return true;
    }
    if matches!(name, "icons/" | "folder-icons/" | "item-icons/") {
        return true;
    }

    is_file_in(name, "icons/", ALLOWED_ICON_EXTENSIONS)
        || is_file_in(name, "folder-icons/", ALLOWED_PICTURE_EXTENSIONS)
        || is_file_in(name, "item-icons/", ALLOWED_PICTURE_EXTENSIONS)
}

fn is_file_in(name: &str, folder: &str, extensions: &[&str]) -> bool {
    let Some(prefix) = name.get(..folder.len()) else {
        return false;
    };
    if !prefix.eq_ignore_ascii_case(folder) {
        return false;
    }
    if name[folder.len()..].contains('/') {
        return false;
    }
    contains_ignore_case(extensions, extension_of(name))
}

fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_matches_dotnet_rules() {
        assert_eq!(extension_of("manifest.json"), ".json");
        assert_eq!(extension_of("folder-icons/abc.PNG"), ".PNG");
        assert_eq!(extension_of(".gitignore"), ".gitignore");
        assert_eq!(extension_of("name."), "");
        assert_eq!(extension_of("folder.dot/name"), "");
        assert_eq!(extension_of("C:noext"), "");
        assert_eq!(extension_of(""), "");
    }

    #[test]
    fn entry_rules_allow_only_backup_names_and_pictures() {
        let mut total = 0;
        for good in [
            "manifest.json",
            "folders.json",
            "settings.json",
            "icons/",
            "folder-icons/",
            "item-icons/",
            "icons/v2-ABC.png",
            "icons/icon.ICO",
            "folder-icons/abc.jpg",
            "item-icons/abc.jpeg",
            "FOLDER-ICONS/abc.TIFF",
        ] {
            assert!(
                ZipSafety::validate_entry(good, 10, 10, &mut total).is_ok(),
                "{good} should be allowed"
            );
        }
        assert!(!ZipSafety::is_picture_extension(".txt"));
        assert!(ZipSafety::is_picture_extension(".GIF"));
    }

    #[test]
    fn entry_rules_reject_traversal_drives_executables_and_unknown_names() {
        let message = |name: &str| {
            let mut total = 0;
            ZipSafety::validate_entry(name, 1, 1, &mut total)
                .unwrap_err()
                .to_string()
        };
        assert!(message("../evil.txt").contains("path traversal"));
        assert!(message("icons/../evil.txt").contains("path traversal"));
        assert!(message("icons\\..\\evil.txt").contains("path traversal"));
        assert!(message("/absolute.png").contains("path traversal"));
        assert!(message("..").contains("path traversal"));
        assert!(message("C:\\evil.png").contains("drive-letter"));
        assert!(message("payload.exe").contains("Executable or script file type '.exe'"));
        assert!(message("icons/run.EXE").contains("Executable or script file type"));
        assert!(message("readme.txt").contains("Unexpected file 'readme.txt'"));
        assert!(message("item-icons/sub/abc.png").contains("Unexpected file"));
    }

    #[test]
    fn entry_rules_enforce_total_size_ratio_and_zero_length() {
        let mut total = 0;
        assert!(ZipSafety::validate_entry("manifest.json", 0, 0, &mut total).is_ok());
        assert!(
            ZipSafety::validate_entry("folders.json", 1, 0, &mut total)
                .unwrap_err()
                .to_string()
                .contains("no compressed size")
        );
        assert!(
            ZipSafety::validate_entry("folders.json", 101, 1, &mut total)
                .unwrap_err()
                .to_string()
                .contains("decompression bomb")
        );
        assert!(ZipSafety::validate_entry("folders.json", 100, 1, &mut total).is_ok());
        let mut total = ZipSafety::MAX_TOTAL_SIZE_BYTES - 1;
        assert!(ZipSafety::validate_entry("settings.json", 1, 1, &mut total).is_ok());
        assert!(
            ZipSafety::validate_entry("settings.json", 1, 1, &mut total)
                .unwrap_err()
                .to_string()
                .contains("50 MB")
        );
    }

    #[test]
    fn read_all_bytes_stops_at_declared_and_runtime_limits() {
        let declared = ZipSafety::MAX_PICTURE_BYTES + 1;
        let error = ZipSafety::read_all_bytes(
            "big.png",
            declared,
            &mut &[][..],
            ZipSafety::MAX_PICTURE_BYTES,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("10 MB limit"));

        let mut over = std::io::repeat(0).take(ZipSafety::MAX_PICTURE_BYTES + 1);
        let error =
            ZipSafety::read_all_bytes("big.png", 4, &mut over, ZipSafety::MAX_PICTURE_BYTES)
                .unwrap_err()
                .to_string();
        assert!(error.contains("expands past the 10 MB limit"));

        let mut short =
            ZipSafety::read_all_bytes("small.png", 3, &mut &[1u8, 2, 3][..], 10).unwrap();
        assert_eq!(short, vec![1, 2, 3]);
        short.clear();
        assert!(short.is_empty());
    }

    #[test]
    fn sha256_matches_known_values() {
        assert_eq!(
            ZipSafety::compute_sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let mut stream = &b"abc"[..];
        assert_eq!(
            ZipSafety::compute_sha256_stream(&mut stream).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
