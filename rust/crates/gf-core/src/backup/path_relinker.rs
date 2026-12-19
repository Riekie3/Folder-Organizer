//! Port of `Backup/PathRelinker.cs`.
//!
//! Suggests relinked paths for shortcuts or file items whose original targets
//! are missing (e.g. after restoring onto a different PC or a different
//! Windows user account).

use std::env;
use std::path::Path;

/// Suggests relinked paths for missing item targets.
pub struct PathRelinker;

impl PathRelinker {
    /// Returns the original path when it still exists, an environment-variable
    /// expansion, a current-profile path, the other Program Files flavour, or
    /// the matching file in System32. `None` when nothing fits.
    pub fn try_relink(target_path: &str) -> Option<String> {
        if target_path.trim().is_empty() {
            return None;
        }

        // 1. If already exists, no relinking needed
        if exists(target_path) {
            return Some(target_path.to_owned());
        }

        // 2. Expand environment variables (e.g. %LOCALAPPDATA%, %APPDATA%, %PROGRAMFILES%)
        let expanded = expand_environment_variables(target_path);
        if exists(&expanded) {
            return Some(expanded);
        }

        // 3. User profile substitution: C:\Users\<OldUser>\... -> Current %USERPROFILE%
        let user_profile = env::var("USERPROFILE").unwrap_or_default();
        if let Some(users_index) = find_ignore_ascii_case(target_path, "\\Users\\") {
            let search_from = users_index + "\\Users\\".len();
            if let Some(offset) = target_path[search_from..].find('\\') {
                let after_user_slash = search_from + offset;
                if after_user_slash > 0 {
                    let relative = &target_path[after_user_slash..];
                    let candidate = format!("{user_profile}{relative}");
                    if exists(&candidate) {
                        return Some(candidate);
                    }
                }
            }
        }

        // 4. Program Files 32-bit vs 64-bit flip
        let program_files_64 = env::var("ProgramFiles").unwrap_or_default();
        let program_files_32 = env::var("ProgramFiles(x86)").unwrap_or_default();
        if !program_files_64.is_empty()
            && starts_with_ignore_ascii_case(target_path, &program_files_64)
            && !program_files_32.is_empty()
        {
            let candidate = format!(
                "{program_files_32}{}",
                &target_path[program_files_64.len()..]
            );
            if exists(&candidate) {
                return Some(candidate);
            }
        } else if !program_files_32.is_empty()
            && starts_with_ignore_ascii_case(target_path, &program_files_32)
            && !program_files_64.is_empty()
        {
            let candidate = format!(
                "{program_files_64}{}",
                &target_path[program_files_32.len()..]
            );
            if exists(&candidate) {
                return Some(candidate);
            }
        }

        // 5. System32 / Windows tools
        let file_name = file_name_of(target_path);
        let system_root = env::var("SystemRoot")
            .or_else(|_| env::var("windir"))
            .unwrap_or_default();
        let system32 = Path::new(&system_root).join("System32");
        let candidate = system32.join(file_name);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }

        None
    }
}

fn exists(path: &str) -> bool {
    !path.is_empty() && Path::new(path).exists()
}

/// `.NET` `Path.GetFileName` on Windows: everything after the last `\` or `/`.
fn file_name_of(path: &str) -> &str {
    match path.rfind(['\\', '/']) {
        Some(index) => &path[index + 1..],
        None => path,
    }
}

fn find_ignore_ascii_case(haystack: &str, needle: &str) -> Option<usize> {
    let haystack = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() {
        return Some(0);
    }
    if haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len())
        .find(|&index| haystack[index..index + needle.len()].eq_ignore_ascii_case(needle))
}

fn starts_with_ignore_ascii_case(value: &str, prefix: &str) -> bool {
    value.len() >= prefix.len()
        && value.is_char_boundary(prefix.len())
        && value.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// `.NET` `Environment.ExpandEnvironmentVariables`: replaces every `%NAME%`
/// whose variable exists; unknown variables (and unmatched `%`) stay literal.
fn expand_environment_variables(input: &str) -> String {
    if !input.contains('%') {
        return input.to_owned();
    }

    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        result.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let name = &after[..end];
                if name.is_empty() {
                    result.push_str("%%");
                } else if let Ok(value) = env::var(name) {
                    result.push_str(&value);
                } else {
                    result.push('%');
                    result.push_str(name);
                    result.push('%');
                }
                rest = &after[end + 1..];
            }
            None => {
                result.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    result.push_str(rest);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_missing_and_existing_paths() {
        assert_eq!(PathRelinker::try_relink(""), None);
        assert_eq!(PathRelinker::try_relink("   "), None);
        let temp = tempfile::tempdir().unwrap();
        let existing = temp.path().to_string_lossy().into_owned();
        assert_eq!(PathRelinker::try_relink(&existing), Some(existing));
        assert_eq!(
            PathRelinker::try_relink(r"C:\definitely-missing-glassfolders-xyz\app.exe"),
            None
        );
    }

    #[test]
    fn expands_known_variables_and_keeps_unknown_ones() {
        let local = env::var("LOCALAPPDATA").unwrap();
        assert_eq!(expand_environment_variables("%LOCALAPPDATA%"), local);
        assert_eq!(
            expand_environment_variables("%NOPE_GLASSFOLDERS_VAR%"),
            "%NOPE_GLASSFOLDERS_VAR%"
        );
        assert_eq!(expand_environment_variables("100% done"), "100% done");
        assert_eq!(
            expand_environment_variables("C:\\plain\\path"),
            "C:\\plain\\path"
        );
    }

    #[test]
    fn expands_an_environment_variable_path_that_exists() {
        let local = env::var("LOCALAPPDATA").unwrap();
        // LOCALAPPDATA itself exists and is a directory.
        assert_eq!(PathRelinker::try_relink("%LOCALAPPDATA%"), Some(local));
    }

    #[test]
    fn system_root_fallback_finds_a_real_system_file() {
        let root = env::var("SystemRoot").unwrap_or_default();
        let candidate = Path::new(&root).join("System32").join("cmd.exe");
        if candidate.is_file() {
            let relinked = PathRelinker::try_relink("cmd.exe");
            assert_eq!(
                relinked.as_deref(),
                Some(candidate.to_string_lossy().as_ref())
            );
        }
    }
}
