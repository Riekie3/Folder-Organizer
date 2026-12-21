//! Port of the decision part of `Native/Shell/ShellLauncher.cs` (R1.9).
//!
//! Pure functions decide what the shell should start for a [`FolderItem`]:
//! an existing shortcut, a Store app through `explorer.exe
//! shell:AppsFolder\<AUMID>`, a URL, or the target with its arguments and
//! working directory; and where `OpenLocation` points (the target itself, a
//! tool found in Windows/System32/PATH, or the shortcut).
//!
//! The side-effecting half (`ShellExecuteExW`) lives behind the [`Launcher`]
//! trait in `gf-win::shell::launch` (R2.9). Tests use [`FakeLauncher`] and
//! never start a process.

use std::env;
use std::path::Path;

use crate::model::{FolderItem, FolderItemType};

/// What C#'s `ProcessStartInfo` with `UseShellExecute = true` carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRequest {
    /// The program, document, folder or URL the shell is asked to open.
    pub file_name: String,
    /// Command-line arguments; `None` when C# leaves `Arguments` unset.
    pub arguments: Option<String>,
    /// Working directory; `None` unless the item names an existing folder.
    pub working_directory: Option<String>,
}

impl LaunchRequest {
    fn new(file_name: impl Into<String>) -> Self {
        Self {
            file_name: file_name.into(),
            arguments: None,
            working_directory: None,
        }
    }
}

/// The side-effecting half of `ShellLauncher`: starts a request.
///
/// `gf-win::shell::launch` implements this with `ShellExecuteExW`; tests use
/// [`FakeLauncher`].
pub trait Launcher {
    /// Starts `request`, returning `true` when the shell accepted it (C#'
    /// `Launch`/`OpenLocation` return `false` when `Process.Start` throws).
    fn launch(&mut self, request: &LaunchRequest) -> bool;
}

/// Records requests for tests instead of starting anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeLauncher {
    requests: Vec<LaunchRequest>,
    result: bool,
}

impl FakeLauncher {
    /// A fake whose launches succeed.
    pub fn new() -> Self {
        Self {
            requests: Vec::new(),
            result: true,
        }
    }

    /// A fake whose launches fail, like `Process.Start` throwing.
    pub fn failing() -> Self {
        Self {
            requests: Vec::new(),
            result: false,
        }
    }

    /// Sets what [`Launcher::launch`] returns.
    pub fn with_result(mut self, result: bool) -> Self {
        self.result = result;
        self
    }

    /// Every request handed to the fake, in order.
    pub fn requests(&self) -> &[LaunchRequest] {
        &self.requests
    }

    /// The most recent request, if any.
    pub fn last_request(&self) -> Option<&LaunchRequest> {
        self.requests.last()
    }
}

impl Default for FakeLauncher {
    fn default() -> Self {
        Self::new()
    }
}

impl Launcher for FakeLauncher {
    fn launch(&mut self, request: &LaunchRequest) -> bool {
        self.requests.push(request.clone());
        self.result
    }
}

/// `ShellLauncher.Launch` rule order: an existing shortcut, a Store app, a
/// URL, then the target itself.
pub fn launch_request(item: &FolderItem) -> LaunchRequest {
    // 1. If created from a shortcut that still exists, launch that to preserve
    // args, icon, and elevation.
    if let Some(shortcut_path) = item
        .shortcut_path
        .as_deref()
        .filter(|path| !path.is_empty() && Path::new(path).is_file())
    {
        return LaunchRequest::new(shortcut_path);
    }

    // 2. Store App (AUMID)
    if item.item_type == FolderItemType::StoreApp
        || item.aumid.as_deref().is_some_and(|aumid| !aumid.is_empty())
    {
        let aumid = match item.aumid.as_deref() {
            Some(aumid) => aumid.to_owned(),
            None => item.target_path.replace("shell:AppsFolder\\", ""),
        };
        return LaunchRequest {
            file_name: "explorer.exe".to_owned(),
            arguments: Some(format!("shell:AppsFolder\\{aumid}")),
            working_directory: None,
        };
    }

    // 3. URL
    let target = &item.target_path;
    if item.item_type == FolderItemType::Url
        || starts_with_ignore_ascii_case(target, "http://")
        || starts_with_ignore_ascii_case(target, "https://")
    {
        return LaunchRequest::new(target);
    }

    // 4. Regular Executable, File or Folder
    let arguments = item
        .arguments
        .as_deref()
        .filter(|arguments| !arguments.is_empty())
        .map(String::from);
    let working_directory = item
        .working_directory
        .as_deref()
        .filter(|directory| !directory.is_empty() && Path::new(directory).is_dir())
        .map(String::from);
    LaunchRequest {
        file_name: target.clone(),
        arguments,
        working_directory,
    }
}

/// Runs [`launch_request`] through `launcher` (C# `ShellLauncher.Launch`).
pub fn launch_item(launcher: &mut impl Launcher, item: &FolderItem) -> bool {
    launcher.launch(&launch_request(item))
}

/// `ShellLauncher.ResolveLocationCandidate`: the existing target, a standalone
/// tool name found in Windows/System32/PATH, or an existing shortcut, as a
/// full path. `None` when nothing exists on disk.
pub fn resolve_location_candidate(item: &FolderItem) -> Option<String> {
    // 1. If TargetPath exists on disk, prefer the actual target binary or folder
    if !item.target_path.trim().is_empty() {
        if exists(&item.target_path) {
            return full_path(&item.target_path);
        }

        // Check Windows directory, System32, or PATH for standalone names like
        // notepad.exe, explorer.exe
        if let Some(found) = find_in_path_or_system(&item.target_path).filter(|found| exists(found))
        {
            return full_path(&found);
        }
    }

    // 2. If target is not a local file on disk, fall back to the shortcut
    // (.lnk) if available
    if let Some(shortcut_path) = item
        .shortcut_path
        .as_deref()
        .filter(|path| !path.trim().is_empty() && exists(path))
    {
        return full_path(shortcut_path);
    }

    None
}

/// What `ShellLauncher.OpenLocation` starts: the folder itself, or Explorer
/// with the file selected. `None` when nothing exists.
pub fn open_location_request(item: &FolderItem) -> Option<LaunchRequest> {
    let candidate = resolve_location_candidate(item)?;
    open_location_request_for_candidate(&candidate)
}

fn open_location_request_for_candidate(candidate: &str) -> Option<LaunchRequest> {
    let path = Path::new(candidate);
    if path.is_dir() {
        // For folders, open the folder itself
        return Some(LaunchRequest::new(candidate));
    }
    if path.is_file() {
        // For files, select the file in its containing folder
        return Some(LaunchRequest {
            file_name: "explorer.exe".to_owned(),
            arguments: Some(format!("/select,\"{candidate}\"")),
            working_directory: None,
        });
    }
    None
}

/// Runs [`open_location_request`] through `launcher` (C# `OpenLocation`).
pub fn open_item_location(launcher: &mut impl Launcher, item: &FolderItem) -> bool {
    open_location_request(item).is_some_and(|request| launcher.launch(&request))
}

/// Checks whether a folder item's target still exists on disk, matching
/// `ShellShortcutResolver.TargetExists` (`Native/Shell/ShellShortcutResolver.cs`).
///
/// URLs and Store apps always report `true`; folders require an existing
/// directory; files/shortcuts accept either an existing target or existing
/// shortcut file; unrooted executables also search Windows, System32, and `PATH`.
pub fn target_exists(item: &FolderItem) -> bool {
    match item.item_type {
        FolderItemType::Url | FolderItemType::StoreApp => return true,
        FolderItemType::Folder => {
            return !item.target_path.is_empty() && Path::new(&item.target_path).is_dir();
        }
        _ => {}
    }
    if is_file(&item.target_path) {
        return true;
    }
    if item
        .shortcut_path
        .as_deref()
        .is_some_and(|shortcut| !shortcut.is_empty() && is_file(shortcut))
    {
        return true;
    }
    if item.item_type == FolderItemType::Executable
        && !is_rooted(&item.target_path)
        && find_in_path_or_system(&item.target_path).is_some()
    {
        return true;
    }
    false
}

/// `FindInPathOrSystem`: looks for the file name of `target` in the Windows
/// directory, System32, then each `PATH` directory (also trying `.exe` when
/// the name has no `.exe` suffix). `None` when not found.
fn find_in_path_or_system(target: &str) -> Option<String> {
    let file_name = file_name_of(target);
    if file_name.is_empty() {
        return None;
    }

    // Check Windows directory (e.g. explorer.exe)
    let win_dir = windows_directory();
    let in_win = combine_path(&win_dir, file_name);
    if is_file(&in_win) {
        return Some(in_win);
    }

    // Check System32 (e.g. notepad.exe, cmd.exe, calc.exe)
    let sys_dir = combine_path(&win_dir, "System32");
    let in_sys = combine_path(&sys_dir, file_name);
    if is_file(&in_sys) {
        return Some(in_sys);
    }

    // Check PATH
    let env_path = env::var("PATH").unwrap_or_default();
    find_in_path(file_name, &env_path)
}

fn find_in_path(file_name: &str, env_path: &str) -> Option<String> {
    if env_path.is_empty() {
        return None;
    }
    for directory in env_path.split(';').filter(|entry| !entry.is_empty()) {
        let candidate = combine_path(directory.trim(), file_name);
        if is_file(&candidate) {
            return Some(candidate);
        }
        if !ends_with_ignore_ascii_case(file_name, ".exe") {
            let with_exe = format!("{candidate}.exe");
            if is_file(&with_exe) {
                return Some(with_exe);
            }
        }
    }
    None
}

fn exists(path: &str) -> bool {
    let path = Path::new(path);
    path.is_file() || path.is_dir()
}

fn is_file(path: &str) -> bool {
    !path.is_empty() && Path::new(path).is_file()
}

/// C# `Path.GetFullPath` (both call `GetFullPathNameW` on Windows). `None`
/// when the path cannot be made absolute.
fn full_path(path: &str) -> Option<String> {
    std::path::absolute(path)
        .ok()
        .map(|full| full.to_string_lossy().into_owned())
}

/// C# `Environment.GetFolderPath(SpecialFolder.Windows)`.
fn windows_directory() -> String {
    env::var("SystemRoot")
        .or_else(|_| env::var("windir"))
        .unwrap_or_default()
}

/// `.NET` `Path.GetFileName` on Windows: everything after the last `\` or `/`.
fn file_name_of(path: &str) -> &str {
    match path.rfind(['\\', '/']) {
        Some(index) => &path[index + 1..],
        None => path,
    }
}

/// `.NET` `Path.IsPathRooted` on Windows: a leading separator, or a drive
/// letter followed by `:` (including drive-relative `C:name`).
fn is_rooted(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes
        .first()
        .is_some_and(|&first| first == b'\\' || first == b'/')
        || (bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic())
}

/// `.NET` `Path.Combine(directory, name)` on Windows.
fn combine_path(directory: &str, name: &str) -> String {
    if is_rooted(name) || directory.is_empty() {
        return name.to_owned();
    }
    if directory.ends_with(['\\', '/']) {
        format!("{directory}{name}")
    } else {
        format!("{directory}\\{name}")
    }
}

fn starts_with_ignore_ascii_case(value: &str, prefix: &str) -> bool {
    value.len() >= prefix.len()
        && value.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn ends_with_ignore_ascii_case(value: &str, suffix: &str) -> bool {
    value.len() >= suffix.len()
        && value.as_bytes()[value.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

#[cfg(test)]
mod tests;
