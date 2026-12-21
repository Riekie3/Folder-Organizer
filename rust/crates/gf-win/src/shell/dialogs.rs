//! Native Windows Shell file and folder pickers (`IFileOpenDialog`,
//! `IFileSaveDialog`, `SHGetKnownFolderPath`).
//!
//! Covers all C# picker configurations from `PocController.cs`,
//! `FolderPopup.xaml.cs`, and `SettingsWindow.xaml.cs`:
//! - Add Applications… (CommonPrograms initial dir, `FOS_NODEREFERENCELINKS`)
//! - Add Files… / Add shortcuts or files…
//! - Add Folders… (`FOS_PICKFOLDERS`, multi-select)
//! - Choose folder picture… / Change item icon… (with `ItemIconFiles::RECOMMENDATION_TEXT`)
//! - Export Portable Backup (`IFileSaveDialog`) / Restore Backup (`IFileOpenDialog`)

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use gf_core::icons::ItemIconFiles;
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
    FOS_NODEREFERENCELINKS, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
    FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog, IShellItem,
    KNOWN_FOLDER_FLAG, SHCreateItemFromParsingName, SHGetKnownFolderPath, SIGDN_FILESYSPATH,
};
use windows::core::{PCWSTR, PWSTR, Result};

/// One file-type filter row (`"Label"`, `"*.ext1;*.ext2"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFilter {
    pub name: String,
    pub spec: String,
}

impl FileFilter {
    pub fn new(name: impl Into<String>, spec: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            spec: spec.into(),
        }
    }
}

/// Configuration for [`pick_open_paths`] (`IFileOpenDialog`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenDialogOptions {
    pub title: String,
    pub filters: Vec<FileFilter>,
    pub multiselect: bool,
    pub pick_folders: bool,
    /// When `true`, sets `FOS_NODEREFERENCELINKS` so `.lnk` files are returned
    /// directly instead of resolving to their target (matches C# `DereferenceLinks = false`).
    pub no_dereference_links: bool,
    pub initial_dir: Option<PathBuf>,
}

/// Configuration for [`pick_save_path`] (`IFileSaveDialog`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveDialogOptions {
    pub title: String,
    pub filters: Vec<FileFilter>,
    pub default_extension: Option<String>,
    pub default_file_name: Option<String>,
    pub initial_dir: Option<PathBuf>,
}

/// Returns the Windows Common Start Menu Programs folder
/// (`Environment.SpecialFolder.CommonPrograms` / `FOLDERID_CommonPrograms`).
pub fn common_programs_dir() -> Option<PathBuf> {
    // SAFETY: queries the known folder path; freed with `CoTaskMemFree`.
    let raw = unsafe { SHGetKnownFolderPath(&FOLDERID_CommonPrograms, KNOWN_FOLDER_FLAG(0), None) }
        .ok()?;
    let path = take_co_task_pwstr(raw)?;
    Some(PathBuf::from(path))
}

/// Preset for `PocController.AddFiles(id, isApplication: true)` ("Add Application…").
pub fn add_applications_options(folder_name: &str) -> OpenDialogOptions {
    OpenDialogOptions {
        title: format!("Add applications to {folder_name}"),
        filters: vec![
            FileFilter::new(
                "Applications and shortcuts (*.lnk;*.exe;*.appref-ms;*.url)",
                "*.lnk;*.exe;*.appref-ms;*.url",
            ),
            FileFilter::new("All files (*.*)", "*.*"),
        ],
        multiselect: true,
        pick_folders: false,
        no_dereference_links: true,
        initial_dir: common_programs_dir(),
    }
}

/// Preset for `PocController.AddFiles(id, isApplication: false)` ("Add File or Folder → Files…").
pub fn add_files_options(folder_name: &str) -> OpenDialogOptions {
    OpenDialogOptions {
        title: format!("Add files to {folder_name}"),
        filters: vec![FileFilter::new("All files (*.*)", "*.*")],
        multiselect: true,
        pick_folders: false,
        no_dereference_links: true,
        initial_dir: None,
    }
}

/// Preset for `FolderPopup.OnBtnAddClicked` ("Add items…").
pub fn popup_add_items_options(folder_name: &str) -> OpenDialogOptions {
    OpenDialogOptions {
        title: format!("Add shortcuts or files to {folder_name}"),
        filters: vec![
            FileFilter::new("All Files (*.*)", "*.*"),
            FileFilter::new("Shortcuts (*.lnk)", "*.lnk"),
            FileFilter::new("Applications (*.exe)", "*.exe"),
        ],
        multiselect: true,
        pick_folders: false,
        no_dereference_links: true,
        initial_dir: None,
    }
}

/// Preset for `PocController.AddFolder` ("Add File or Folder → Folder…").
pub fn add_folders_options(folder_name: &str) -> OpenDialogOptions {
    OpenDialogOptions {
        title: format!("Add folders to {folder_name}"),
        filters: Vec::new(),
        multiselect: true,
        pick_folders: true,
        no_dereference_links: false,
        initial_dir: None,
    }
}

/// Preset for `PocController.ChooseFolderPicture` / `FolderEditorDialog` ("Choose Picture…").
pub fn choose_folder_picture_options(folder_name: &str) -> OpenDialogOptions {
    OpenDialogOptions {
        title: format!("Choose a picture for {folder_name}"),
        filters: vec![FileFilter::new(
            "Pictures (*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.ico;*.tif;*.tiff)",
            "*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.ico;*.tif;*.tiff",
        )],
        multiselect: false,
        pick_folders: false,
        no_dereference_links: false,
        initial_dir: None,
    }
}

/// Preset for `FolderPopup.ChangeItemIcon` ("Change icon…"), carrying
/// [`ItemIconFiles::RECOMMENDATION_TEXT`] in the title.
pub fn change_item_icon_options(item_name: &str) -> OpenDialogOptions {
    OpenDialogOptions {
        title: format!(
            "Choose an icon for {item_name}. {}",
            ItemIconFiles::RECOMMENDATION_TEXT
        ),
        filters: vec![FileFilter::new(
            "Pictures (*.png;*.ico;*.jpg;*.jpeg;*.bmp;*.gif;*.tif;*.tiff)",
            "*.png;*.ico;*.jpg;*.jpeg;*.bmp;*.gif;*.tif;*.tiff",
        )],
        multiselect: false,
        pick_folders: false,
        no_dereference_links: false,
        initial_dir: None,
    }
}

/// Preset for `SettingsWindow` Restore Backup (`Select Backup to Restore`).
pub fn restore_backup_options() -> OpenDialogOptions {
    OpenDialogOptions {
        title: "Select Backup to Restore".to_owned(),
        filters: vec![FileFilter::new("GlassFolders Backup (*.zip)", "*.zip")],
        multiselect: false,
        pick_folders: false,
        no_dereference_links: false,
        initial_dir: None,
    }
}

/// Preset for `SettingsWindow` Export Portable Backup (`IFileSaveDialog`).
pub fn export_backup_options(default_file_name: impl Into<String>) -> SaveDialogOptions {
    SaveDialogOptions {
        title: "Export Portable Backup".to_owned(),
        filters: vec![FileFilter::new("GlassFolders Backup (*.zip)", "*.zip")],
        default_extension: Some("zip".to_owned()),
        default_file_name: Some(default_file_name.into()),
        initial_dir: None,
    }
}

/// Opens a modal Windows `IFileOpenDialog` configured with `options`.
/// Returns an empty `Vec` if the user cancels the dialog.
pub fn pick_open_paths(owner: Option<HWND>, options: &OpenDialogOptions) -> Result<Vec<PathBuf>> {
    let dialog = build_open_dialog(options)?;
    // SAFETY: shows the modal COM file dialog on the caller's STA thread.
    match unsafe { dialog.Show(owner) } {
        Ok(()) => {}
        Err(err) if err.code() == ERROR_CANCELLED.to_hresult() => return Ok(Vec::new()),
        Err(err) => return Err(err),
    }

    if options.multiselect {
        // SAFETY: dialog completed with `S_OK`; enumerates every selected IShellItem.
        let results = unsafe { dialog.GetResults() }?;
        // SAFETY: queries item count on live IShellItemArray.
        let count = unsafe { results.GetCount() }?;
        let mut paths = Vec::with_capacity(count as usize);
        for index in 0..count {
            // SAFETY: `index < count`.
            let item = unsafe { results.GetItemAt(index) }?;
            if let Some(path) = shell_item_path(&item) {
                paths.push(path);
            }
        }
        Ok(paths)
    } else {
        // SAFETY: dialog completed with `S_OK`; fetches the chosen IShellItem.
        let item = unsafe { dialog.GetResult() }?;
        Ok(shell_item_path(&item).into_iter().collect())
    }
}

/// Opens a modal Windows `IFileSaveDialog` configured with `options`.
/// Returns `Ok(None)` if the user cancels the dialog.
pub fn pick_save_path(owner: Option<HWND>, options: &SaveDialogOptions) -> Result<Option<PathBuf>> {
    let dialog = build_save_dialog(options)?;
    // SAFETY: shows the modal COM save dialog on the caller's STA thread.
    match unsafe { dialog.Show(owner) } {
        Ok(()) => {}
        Err(err) if err.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
        Err(err) => return Err(err),
    }
    // SAFETY: dialog completed with `S_OK`; fetches the chosen destination item.
    let item = unsafe { dialog.GetResult() }?;
    Ok(shell_item_path(&item))
}

fn build_open_dialog(options: &OpenDialogOptions) -> Result<IFileOpenDialog> {
    // SAFETY: creates the standard Shell FileOpenDialog COM object; caller holds STA COM.
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }?;
    let base: &IFileDialog = &dialog;

    // SAFETY: reads and updates dialog option flags on the newly created dialog.
    let mut flags = unsafe { base.GetOptions() }?;
    flags |= FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
    if options.pick_folders {
        flags |= FOS_PICKFOLDERS;
    } else {
        flags |= FOS_FILEMUSTEXIST;
    }
    if options.multiselect {
        flags |= FOS_ALLOWMULTISELECT;
    }
    if options.no_dereference_links {
        flags |= FOS_NODEREFERENCELINKS;
    }
    // SAFETY: sets option flags on the newly created dialog.
    unsafe { base.SetOptions(flags) }?;

    if !options.title.is_empty() {
        let wide = wide_null(&options.title);
        // SAFETY: `wide` is null-terminated for the call.
        unsafe { base.SetTitle(PCWSTR(wide.as_ptr())) }?;
    }
    if !options.pick_folders && !options.filters.is_empty() {
        apply_filters(base, &options.filters)?;
    }
    if let Some(dir) = options.initial_dir.as_deref() {
        apply_initial_dir(base, dir);
    }
    Ok(dialog)
}

fn build_save_dialog(options: &SaveDialogOptions) -> Result<IFileSaveDialog> {
    // SAFETY: creates the standard Shell FileSaveDialog COM object; caller holds STA COM.
    let dialog: IFileSaveDialog =
        unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER) }?;
    let base: &IFileDialog = &dialog;

    // SAFETY: reads and updates dialog option flags on the newly created dialog.
    let mut flags = unsafe { base.GetOptions() }?;
    flags |= FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_OVERWRITEPROMPT;
    // SAFETY: sets option flags on the newly created dialog.
    unsafe { base.SetOptions(flags) }?;

    if !options.title.is_empty() {
        let wide = wide_null(&options.title);
        // SAFETY: `wide` is null-terminated for the call.
        unsafe { base.SetTitle(PCWSTR(wide.as_ptr())) }?;
    }
    if !options.filters.is_empty() {
        apply_filters(base, &options.filters)?;
    }
    if let Some(ext) = options.default_extension.as_deref() {
        let wide = wide_null(ext);
        // SAFETY: `wide` is null-terminated for the call.
        unsafe { base.SetDefaultExtension(PCWSTR(wide.as_ptr())) }?;
    }
    if let Some(name) = options.default_file_name.as_deref() {
        let wide = wide_null(name);
        // SAFETY: `wide` is null-terminated for the call.
        unsafe { base.SetFileName(PCWSTR(wide.as_ptr())) }?;
    }
    if let Some(dir) = options.initial_dir.as_deref() {
        apply_initial_dir(base, dir);
    }
    Ok(dialog)
}

fn apply_filters(dialog: &IFileDialog, filters: &[FileFilter]) -> Result<()> {
    let owned: Vec<(Vec<u16>, Vec<u16>)> = filters
        .iter()
        .map(|f| (wide_null(&f.name), wide_null(&f.spec)))
        .collect();
    let specs: Vec<COMDLG_FILTERSPEC> = owned
        .iter()
        .map(|(n, s)| COMDLG_FILTERSPEC {
            pszName: PCWSTR(n.as_ptr()),
            pszSpec: PCWSTR(s.as_ptr()),
        })
        .collect();
    // SAFETY: `owned` keeps every wide string alive across `SetFileTypes`.
    unsafe { dialog.SetFileTypes(&specs) }?;
    // SAFETY: 1-based index selects the first filter row by default.
    unsafe { dialog.SetFileTypeIndex(1) }
}

fn apply_initial_dir(dialog: &IFileDialog, dir: &Path) {
    if !dir.is_dir() {
        return;
    }
    let wide = wide_null(&dir.to_string_lossy());
    // SAFETY: `wide` is null-terminated; creates an IShellItem for the folder if available.
    if let Ok(folder_item) =
        unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None) }
    {
        // SAFETY: `folder_item` is a live IShellItem directory.
        let _ = unsafe { dialog.SetFolder(&folder_item) };
    }
}

fn shell_item_path(item: &IShellItem) -> Option<PathBuf> {
    // SAFETY: allocates a CoTaskMem wide string containing the filesystem path.
    let raw = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }.ok()?;
    take_co_task_pwstr(raw).map(PathBuf::from)
}

fn take_co_task_pwstr(raw: PWSTR) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: `raw` is a null-terminated UTF-16 string allocated by COM task allocator.
    let result = unsafe { raw.to_string() }.ok();
    // SAFETY: releases the COM task memory returned by Shell APIs.
    unsafe { CoTaskMemFree(Some(raw.0 as *const c_void)) };
    result
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::ComApartment;

    #[test]
    fn picker_presets_match_csharp_titles_filters_and_flags() {
        let apps = add_applications_options("Work");
        assert_eq!(apps.title, "Add applications to Work");
        assert!(apps.multiselect);
        assert!(apps.no_dereference_links);
        assert!(!apps.pick_folders);
        assert_eq!(apps.filters.len(), 2);
        assert!(apps.filters[0].spec.contains("*.lnk"));
        assert!(apps.filters[0].spec.contains("*.appref-ms"));
        assert!(apps.initial_dir.as_deref().is_some_and(Path::is_dir));

        let files = add_files_options("Work");
        assert_eq!(files.title, "Add files to Work");
        assert!(files.multiselect);
        assert!(files.no_dereference_links);

        let folders = add_folders_options("Work");
        assert_eq!(folders.title, "Add folders to Work");
        assert!(folders.pick_folders);
        assert!(folders.multiselect);

        let icon = change_item_icon_options("Notepad");
        assert!(icon.title.contains("Choose an icon for Notepad."));
        assert!(icon.title.contains(ItemIconFiles::RECOMMENDATION_TEXT));

        let restore = restore_backup_options();
        assert_eq!(restore.title, "Select Backup to Restore");
        assert_eq!(restore.filters[0].spec, "*.zip");

        let export = export_backup_options("GlassFolders-Backup-20260101.zip");
        assert_eq!(export.title, "Export Portable Backup");
        assert_eq!(export.default_extension.as_deref(), Some("zip"));
    }

    #[test]
    fn com_open_and_save_dialogs_configure_cleanly_without_showing() {
        let _com = ComApartment::init_apartment().expect("init STA");

        let open_files = build_open_dialog(&add_applications_options("Games"))
            .expect("build applications open dialog");
        // SAFETY: reads back the configured flags from the live COM dialog.
        let opts = unsafe { open_files.GetOptions() }.expect("GetOptions");
        assert!(opts.contains(FOS_ALLOWMULTISELECT));
        assert!(opts.contains(FOS_NODEREFERENCELINKS));
        assert!(!opts.contains(FOS_PICKFOLDERS));

        let open_folders =
            build_open_dialog(&add_folders_options("Games")).expect("build folder picker dialog");
        // SAFETY: reads back the configured flags from the live COM dialog.
        let f_opts = unsafe { open_folders.GetOptions() }.expect("GetOptions");
        assert!(f_opts.contains(FOS_PICKFOLDERS));
        assert!(f_opts.contains(FOS_ALLOWMULTISELECT));

        let save_backup = build_save_dialog(&export_backup_options("backup.zip"))
            .expect("build save backup dialog");
        // SAFETY: reads back the configured flags from the live COM dialog.
        let s_opts = unsafe { save_backup.GetOptions() }.expect("GetOptions");
        assert!(s_opts.contains(FOS_OVERWRITEPROMPT));
        assert!(s_opts.contains(FOS_FORCEFILESYSTEM));
    }
}
