//! Ports of `ShellLauncherTests` (decision parts) and extra decision tests.
//! No test starts a process: every launch goes through [`FakeLauncher`].

use std::fs;
use std::path::Path;

use super::*;
use crate::model::{FolderItem, FolderItemType};

fn item(item_type: FolderItemType, target_path: &str) -> FolderItem {
    FolderItem {
        display_name: "Test".to_owned(),
        target_path: target_path.to_owned(),
        item_type,
        ..FolderItem::default()
    }
}

// ---------------------------------------------------------------------------
// ShellLauncherTests (5 tests, decision parts)
// ---------------------------------------------------------------------------

#[test]
fn resolve_location_candidate_resolves_system_explorer() {
    let item = item(FolderItemType::Executable, "explorer.exe");
    let candidate = resolve_location_candidate(&item).expect("explorer.exe should resolve");
    assert!(Path::new(&candidate).is_file(), "{candidate} should exist");
    assert!(candidate.to_lowercase().ends_with("explorer.exe"));
}

#[test]
fn resolve_location_candidate_resolves_system_notepad() {
    let item = item(FolderItemType::Executable, "notepad.exe");
    let candidate = resolve_location_candidate(&item).expect("notepad.exe should resolve");
    assert!(Path::new(&candidate).is_file(), "{candidate} should exist");
    assert!(candidate.to_lowercase().ends_with("notepad.exe"));
}

#[test]
fn resolve_location_candidate_resolves_directory_target() {
    let sys_dir = combine_path(&windows_directory(), "System32");
    let item = item(FolderItemType::Folder, &sys_dir);
    let candidate = resolve_location_candidate(&item).expect("System32 should resolve");
    assert!(
        Path::new(&candidate).is_dir(),
        "{candidate} should be a directory"
    );
    assert_eq!(candidate.to_lowercase(), sys_dir.to_lowercase());
}

#[test]
fn resolve_location_candidate_falls_back_to_shortcut_when_target_missing() {
    let temp_dir = std::env::temp_dir();
    let temp_text = temp_dir.to_string_lossy().into_owned();
    let mut it = item(
        FolderItemType::Shortcut,
        r"C:\NonExistentDirectory\MissingApp.exe",
    );
    it.shortcut_path = Some(temp_text.clone());
    let candidate = resolve_location_candidate(&it).expect("shortcut directory should resolve");
    assert_eq!(
        candidate.to_lowercase(),
        full_path(&temp_text).unwrap().to_lowercase()
    );
}

#[test]
fn resolve_location_candidate_returns_null_when_both_target_and_shortcut_missing() {
    let mut it = item(FolderItemType::Shortcut, r"C:\Missing1\app.exe");
    it.shortcut_path = Some(r"C:\Missing2\app.lnk".to_owned());
    assert_eq!(resolve_location_candidate(&it), None);
}

// ---------------------------------------------------------------------------
// Extra decision tests
// ---------------------------------------------------------------------------

#[test]
fn existing_shortcut_is_launched_through_the_shortcut_path() {
    let temp = tempfile::tempdir().unwrap();
    let shortcut = temp.path().join("Game.lnk");
    fs::write(&shortcut, b"shortcut").unwrap();
    let target = temp.path().join("real.exe");
    let mut it = item(FolderItemType::Shortcut, &target.to_string_lossy());
    it.shortcut_path = Some(shortcut.to_string_lossy().into_owned());
    it.arguments = Some("--ignored".to_owned());
    it.working_directory = Some(temp.path().to_string_lossy().into_owned());

    let request = launch_request(&it);

    assert_eq!(request.file_name, shortcut.to_string_lossy());
    assert_eq!(request.arguments, None);
    assert_eq!(request.working_directory, None);
}

#[test]
fn missing_shortcut_falls_through_to_the_target() {
    let temp = tempfile::tempdir().unwrap();
    let missing_shortcut = temp.path().join("missing.lnk");
    let target = temp.path().join("app.exe");
    let mut it = item(FolderItemType::Shortcut, &target.to_string_lossy());
    it.shortcut_path = Some(missing_shortcut.to_string_lossy().into_owned());

    let request = launch_request(&it);

    assert_eq!(request.file_name, target.to_string_lossy());
    assert_eq!(request.arguments, None);
    assert_eq!(request.working_directory, None);
}

#[test]
fn store_app_runs_through_explorer_with_the_shell_apps_folder() {
    let mut it = item(FolderItemType::StoreApp, r"C:\irrelevant.exe");
    it.aumid = Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_owned());

    let request = launch_request(&it);

    assert_eq!(request.file_name, "explorer.exe");
    assert_eq!(
        request.arguments.as_deref(),
        Some("shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App")
    );
    assert_eq!(request.working_directory, None);
}

#[test]
fn store_app_without_an_aumid_strips_the_shell_prefix_from_the_target() {
    let it = item(
        FolderItemType::StoreApp,
        r"shell:AppsFolder\Some.Publisher!App",
    );

    let request = launch_request(&it);

    assert_eq!(request.file_name, "explorer.exe");
    assert_eq!(
        request.arguments.as_deref(),
        Some("shell:AppsFolder\\Some.Publisher!App")
    );
    assert_eq!(request.working_directory, None);
}

#[test]
fn a_non_store_item_with_an_aumid_also_runs_through_explorer() {
    let mut it = item(FolderItemType::Executable, r"C:\Tools\app.exe");
    it.aumid = Some("Some.Publisher!App".to_owned());

    let request = launch_request(&it);

    assert_eq!(request.file_name, "explorer.exe");
    assert_eq!(
        request.arguments.as_deref(),
        Some("shell:AppsFolder\\Some.Publisher!App")
    );
}

#[test]
fn url_items_and_http_prefixes_launch_the_target() {
    for (item_type, target) in [
        (FolderItemType::Url, "steam://rungameid/1"),
        (FolderItemType::Executable, "HTTPS://example.com/path"),
        (FolderItemType::File, "http://example.com/page"),
    ] {
        let request = launch_request(&item(item_type, target));
        assert_eq!(request.file_name, target);
        assert_eq!(request.arguments, None);
        assert_eq!(request.working_directory, None);
    }
}

#[test]
fn regular_item_carries_arguments_and_an_existing_working_directory() {
    let temp = tempfile::tempdir().unwrap();
    let target = temp.path().join("tool.exe");
    let directory = temp.path().to_string_lossy().into_owned();
    let mut it = item(FolderItemType::Executable, &target.to_string_lossy());
    it.arguments = Some("--flag value".to_owned());
    it.working_directory = Some(directory.clone());

    let request = launch_request(&it);

    assert_eq!(request.file_name, target.to_string_lossy());
    assert_eq!(request.arguments.as_deref(), Some("--flag value"));
    assert_eq!(
        request.working_directory.as_deref(),
        Some(directory.as_str())
    );
}

#[test]
fn missing_working_directory_and_empty_arguments_are_dropped() {
    let temp = tempfile::tempdir().unwrap();
    let missing = temp.path().join("not-a-folder");
    let mut it = item(FolderItemType::File, r"C:\docs\file.txt");
    it.arguments = Some(String::new());
    it.working_directory = Some(missing.to_string_lossy().into_owned());

    let request = launch_request(&it);

    assert_eq!(request.file_name, r"C:\docs\file.txt");
    assert_eq!(request.arguments, None);
    assert_eq!(request.working_directory, None);
}

#[test]
fn fake_launcher_records_requests_and_reports_its_result() {
    let it = item(FolderItemType::Executable, r"C:\Tools\app.exe");

    let mut launcher = FakeLauncher::new();
    assert!(launch_item(&mut launcher, &it));
    assert_eq!(launcher.requests().len(), 1);
    assert_eq!(
        launcher
            .last_request()
            .map(|request| request.file_name.as_str()),
        Some(r"C:\Tools\app.exe")
    );

    let mut failing = FakeLauncher::failing();
    assert!(!launch_item(&mut failing, &it));
    assert_eq!(failing.requests(), launcher.requests());

    let overriding = FakeLauncher::default().with_result(false);
    assert!(!overriding.result);
}

#[test]
fn open_location_opens_a_folder_itself_and_selects_a_file_in_explorer() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("folder");
    fs::create_dir_all(&folder).unwrap();
    let folder_full = full_path(&folder.to_string_lossy()).unwrap();

    let folder_request =
        open_location_request(&item(FolderItemType::Folder, &folder.to_string_lossy())).unwrap();
    assert_eq!(
        folder_request.file_name.to_lowercase(),
        folder_full.to_lowercase()
    );
    assert_eq!(folder_request.arguments, None);
    assert_eq!(folder_request.working_directory, None);

    let file = temp.path().join("file.txt");
    fs::write(&file, b"x").unwrap();
    let file_full = full_path(&file.to_string_lossy()).unwrap();

    let file_request =
        open_location_request(&item(FolderItemType::File, &file.to_string_lossy())).unwrap();
    assert_eq!(file_request.file_name, "explorer.exe");
    assert_eq!(
        file_request.arguments,
        Some(format!("/select,\"{file_full}\""))
    );
    assert_eq!(file_request.working_directory, None);
}

#[test]
fn open_item_location_runs_through_the_launcher_or_reports_false() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("folder");
    fs::create_dir_all(&folder).unwrap();
    let it = item(FolderItemType::Folder, &folder.to_string_lossy());

    let mut launcher = FakeLauncher::new();
    assert!(open_item_location(&mut launcher, &it));
    assert_eq!(launcher.requests().len(), 1);

    let mut failing = FakeLauncher::failing();
    assert!(!open_item_location(&mut failing, &it));
    assert_eq!(failing.requests().len(), 1);

    let ghost = item(FolderItemType::File, r"C:\GlassFoldersMissing1\ghost.exe");
    let mut untouched = FakeLauncher::new();
    assert!(!open_item_location(&mut untouched, &ghost));
    assert!(untouched.requests().is_empty());
}

#[test]
fn path_lookup_trims_entries_skips_empty_ones_and_tries_the_exe_suffix() {
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("mytool.exe"), b"x").unwrap();
    let bin_text = bin.to_string_lossy().into_owned();
    let env_path = format!("; ;{bin_text};");

    let without_suffix = find_in_path("mytool", &env_path).expect("mytool + .exe");
    assert_eq!(without_suffix, combine_path(&bin_text, "mytool.exe"));

    let with_suffix = find_in_path("MYTOOL.EXE", &env_path).expect("MYTOOL.EXE");
    assert_eq!(with_suffix, combine_path(&bin_text, "MYTOOL.EXE"));

    assert_eq!(find_in_path("missing-tool", &env_path), None);
    assert_eq!(find_in_path("mytool", ""), None);
}

#[test]
fn path_helpers_follow_dotnet_combine_and_file_name_rules() {
    assert_eq!(
        file_name_of(r"C:\Windows\System32\explorer.exe"),
        "explorer.exe"
    );
    assert_eq!(file_name_of("C:/mixed/path/app.exe"), "app.exe");
    assert_eq!(file_name_of("explorer.exe"), "explorer.exe");
    assert_eq!(file_name_of(r"C:\Windows\"), "");

    assert_eq!(
        combine_path(r"C:\Windows", "explorer.exe"),
        r"C:\Windows\explorer.exe"
    );
    assert_eq!(
        combine_path(r"C:\Windows\", "explorer.exe"),
        r"C:\Windows\explorer.exe"
    );
    assert_eq!(
        combine_path(r"C:\Windows/", "explorer.exe"),
        r"C:\Windows/explorer.exe"
    );
    assert_eq!(combine_path("", "explorer.exe"), "explorer.exe");
    assert_eq!(
        combine_path(r"C:\Windows", r"D:\elsewhere.exe"),
        r"D:\elsewhere.exe"
    );
    assert_eq!(combine_path(r"C:\Windows", r"\rooted.exe"), r"\rooted.exe");
}

#[test]
fn target_exists_matches_csharp_rules() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("sub");
    fs::create_dir_all(&dir).unwrap();
    let file = temp.path().join("doc.txt");
    fs::write(&file, b"ok").unwrap();

    assert!(target_exists(&item(
        FolderItemType::Url,
        "https://example.com"
    )));
    assert!(target_exists(&item(
        FolderItemType::StoreApp,
        "shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
    )));
    assert!(target_exists(&item(
        FolderItemType::Folder,
        &dir.to_string_lossy()
    )));
    assert!(!target_exists(&item(
        FolderItemType::Folder,
        &temp.path().join("missing-dir").to_string_lossy()
    )));
    assert!(target_exists(&item(
        FolderItemType::File,
        &file.to_string_lossy()
    )));
    assert!(!target_exists(&item(
        FolderItemType::File,
        &temp.path().join("gone.txt").to_string_lossy()
    )));

    // Missing target but existing shortcut file still counts as existing.
    let mut shortcut_item = item(
        FolderItemType::Shortcut,
        &temp.path().join("gone.exe").to_string_lossy(),
    );
    shortcut_item.shortcut_path = Some(file.to_string_lossy().into_owned());
    assert!(target_exists(&shortcut_item));

    // Bare system executable is resolved via Windows/System32/PATH.
    assert!(target_exists(&item(
        FolderItemType::Executable,
        "notepad.exe"
    )));
    assert!(!target_exists(&item(
        FolderItemType::Executable,
        "definitely_not_a_real_tool_xyz_98765.exe"
    )));
}
