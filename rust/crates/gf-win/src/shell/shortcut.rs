//! Shortcut and path resolver (`Native/Shell/ShellShortcutResolver.cs`).
//!
//! Resolves `.lnk` shortcuts via `IShellLinkW` + `IPersistFile`, `.url`
//! internet shortcuts (`URL=`, `IconFile=`, `IconIndex=`), HTTP(S) URLs,
//! directories, executables, files, and Store apps (`shell:AppsFolder\<AUMID>`)
//! into [`FolderItem`] models. Callers resolving `.lnk` files must have COM
//! initialised on the thread (see [`crate::com::ComApartment`]).

use std::fs;
use std::path::{Path, PathBuf};
use std::ptr;

use gf_core::launch::target_exists;
use gf_core::model::{FolderItem, FolderItemType};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{Interface, PCWSTR};

/// Resolves filesystem paths, shortcuts, URLs, and Store app AUMIDs into
/// [`FolderItem`] definitions, matching `ShellShortcutResolver.cs`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ShellShortcutResolver;

impl ShellShortcutResolver {
    /// Resolves `raw_path` into a [`FolderItem`]. Returns `None` when the input
    /// is empty or whitespace-only (C# throws `ArgumentException`).
    pub fn resolve(raw_path: &str) -> Option<FolderItem> {
        if raw_path.trim().is_empty() {
            return None;
        }
        let path = raw_path.trim_matches('"');
        if path.trim().is_empty() {
            return None;
        }

        // 1. Direct HTTP(S) URL
        if starts_with_ignore_ascii_case(path, "http://")
            || starts_with_ignore_ascii_case(path, "https://")
        {
            return Some(FolderItem {
                item_type: FolderItemType::Url,
                display_name: url_display_name(path),
                target_path: path.to_owned(),
                ..Default::default()
            });
        }

        let p = Path::new(path);
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();

        // 2. Windows shortcut (.lnk)
        if ext == "lnk" && p.is_file() {
            return Some(resolve_lnk(p));
        }

        // 3. Internet shortcut (.url)
        if ext == "url" && p.is_file() {
            return Some(resolve_url(p));
        }

        // 4. Existing directory
        if p.is_dir() {
            let full = full_path(p);
            let trimmed = path.trim_end_matches(['\\', '/']);
            let display = Path::new(trimmed)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| full.clone());
            return Some(FolderItem {
                item_type: FolderItemType::Folder,
                display_name: display,
                target_path: full,
                ..Default::default()
            });
        }

        // 5. Existing file
        if p.is_file() {
            let full = full_path(p);
            let is_exe = ext == "exe";
            let display = file_stem_or_name(p, &full);
            let work_dir = Path::new(&full)
                .parent()
                .map(|parent| parent.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty());
            return Some(FolderItem {
                item_type: if is_exe {
                    FolderItemType::Executable
                } else {
                    FolderItemType::File
                },
                display_name: display,
                target_path: full,
                working_directory: work_dir,
                ..Default::default()
            });
        }

        // 6. Store App / AUMID (e.g., shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App)
        const APPS_PREFIX: &str = r"shell:AppsFolder\";
        if starts_with_ignore_ascii_case(path, APPS_PREFIX) {
            let aumid = &path[APPS_PREFIX.len()..];
            let display = match aumid.find('!') {
                Some(idx) if idx + 1 < aumid.len() => aumid[idx + 1..].to_owned(),
                _ => aumid.to_owned(),
            };
            return Some(FolderItem {
                item_type: FolderItemType::StoreApp,
                display_name: display,
                target_path: path.to_owned(),
                aumid: Some(aumid.to_owned()),
                ..Default::default()
            });
        }

        // 7. Fallback for missing/arbitrary executable name (e.g., "notepad.exe", "calc.exe")
        let is_exe = ext == "exe" || !path.contains('\\');
        Some(FolderItem {
            item_type: if is_exe {
                FolderItemType::Executable
            } else {
                FolderItemType::File
            },
            display_name: file_stem_or_name(p, path),
            target_path: path.to_owned(),
            ..Default::default()
        })
    }

    /// Checks whether `item`'s target exists on disk, delegating to the shared
    /// rules in [`gf_core::launch::target_exists`].
    pub fn target_exists(item: &FolderItem) -> bool {
        target_exists(item)
    }
}

fn resolve_lnk(lnk_path: &Path) -> FolderItem {
    let full_lnk = full_path(lnk_path);
    let display_name = file_stem_or_name(lnk_path, &full_lnk);

    if let Some((target, args, work_dir, icon_location, icon_index)) = read_lnk_com(&full_lnk) {
        let item_type = if !target.trim().is_empty() {
            if Path::new(&target).is_dir() {
                FolderItemType::Folder
            } else if ends_with_ignore_ascii_case(&target, ".exe") {
                FolderItemType::Executable
            } else {
                FolderItemType::Shortcut
            }
        } else {
            FolderItemType::Shortcut
        };

        return FolderItem {
            item_type,
            display_name,
            target_path: if target.trim().is_empty() {
                full_lnk.clone()
            } else {
                target
            },
            shortcut_path: Some(full_lnk),
            arguments: non_empty(args),
            working_directory: non_empty(work_dir),
            icon_location: non_empty(icon_location),
            icon_index,
            ..Default::default()
        };
    }

    FolderItem {
        item_type: FolderItemType::Shortcut,
        display_name,
        target_path: full_lnk.clone(),
        shortcut_path: Some(full_lnk),
        ..Default::default()
    }
}

fn read_lnk_com(full_lnk: &str) -> Option<(String, String, String, String, i32)> {
    // SAFETY: instantiates the standard Windows ShellLink COM class; caller holds COM.
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let persist: IPersistFile = link.cast().ok()?;
    let wide = wide_null(full_lnk);
    // SAFETY: `wide` is null-terminated and lives for the call.
    unsafe { persist.Load(PCWSTR(wide.as_ptr()), STGM_READ) }.ok()?;

    let mut target_buf = [0u16; 1024];
    // SAFETY: `target_buf` is writable; `pfd` is null so Windows does not write WIN32_FIND_DATAW.
    let target = if unsafe { link.GetPath(&mut target_buf, ptr::null_mut(), 0) }.is_ok() {
        from_wide_z(&target_buf)
    } else {
        String::new()
    };

    let mut args_buf = [0u16; 1024];
    // SAFETY: `args_buf` is writable for the call.
    let args = if unsafe { link.GetArguments(&mut args_buf) }.is_ok() {
        from_wide_z(&args_buf)
    } else {
        String::new()
    };

    let mut work_buf = [0u16; 1024];
    // SAFETY: `work_buf` is writable for the call.
    let work_dir = if unsafe { link.GetWorkingDirectory(&mut work_buf) }.is_ok() {
        from_wide_z(&work_buf)
    } else {
        String::new()
    };

    let mut icon_buf = [0u16; 1024];
    let mut icon_index = 0i32;
    // SAFETY: `icon_buf` and `icon_index` are writable for the call.
    let icon_location = if unsafe { link.GetIconLocation(&mut icon_buf, &mut icon_index) }.is_ok() {
        from_wide_z(&icon_buf)
    } else {
        String::new()
    };

    Some((target, args, work_dir, icon_location, icon_index))
}

fn resolve_url(url_path: &Path) -> FolderItem {
    let full = full_path(url_path);
    let display_name = file_stem_or_name(url_path, &full);
    let mut url = full.clone();
    let mut icon_location: Option<String> = None;
    let mut icon_index = 0i32;

    if let Ok(contents) = fs::read_to_string(url_path) {
        for raw_line in contents.lines() {
            let line = raw_line.trim();
            if starts_with_ignore_ascii_case(line, "URL=") {
                let value = line["URL=".len()..].trim();
                if !value.is_empty() {
                    url = value.to_owned();
                }
            } else if starts_with_ignore_ascii_case(line, "IconFile=") {
                let value = line["IconFile=".len()..].trim();
                if !value.is_empty() {
                    icon_location = Some(value.to_owned());
                }
            } else if starts_with_ignore_ascii_case(line, "IconIndex=")
                && let Ok(parsed) = line["IconIndex=".len()..].trim().parse::<i32>()
            {
                icon_index = parsed;
            }
        }
    }

    FolderItem {
        item_type: FolderItemType::Url,
        display_name,
        target_path: url,
        shortcut_path: Some(full),
        icon_location,
        icon_index,
        ..Default::default()
    }
}

fn url_display_name(url: &str) -> String {
    // Match `new Uri(url).Host` without adding a URL crate: strip scheme,
    // userinfo, path/query/fragment, and optional port.
    let after_scheme = match url.find("://") {
        Some(idx) => &url[idx + 3..],
        None => return url.to_owned(),
    };
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(after_scheme);
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(rest) = host_port.strip_prefix('[') {
        // IPv6 literal `[::1]:8080`
        rest.split(']')
            .next()
            .map(|h| format!("[{h}]"))
            .unwrap_or_else(|| host_port.to_owned())
    } else {
        host_port.split(':').next().unwrap_or(host_port).to_owned()
    };
    if host.is_empty() {
        url.to_owned()
    } else {
        host.to_ascii_lowercase()
    }
}

fn full_path(path: &Path) -> String {
    if path.is_absolute() {
        return path.to_string_lossy().into_owned();
    }
    let abs: PathBuf = std::env::current_dir()
        .map(|cwd| cwd.join(path))
        .unwrap_or_else(|_| path.to_path_buf());
    abs.to_string_lossy().into_owned()
}

fn file_stem_or_name(path: &Path, fallback: &str) -> String {
    path.file_stem()
        .or_else(|| path.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

fn non_empty(value: String) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value)
    }
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide_z(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn starts_with_ignore_ascii_case(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn ends_with_ignore_ascii_case(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len()
        && s.as_bytes()[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::ComApartment;

    fn create_test_lnk(
        lnk_path: &Path,
        target: &str,
        args: &str,
        work_dir: &str,
        icon_loc: &str,
        icon_idx: i32,
    ) {
        // SAFETY: creates a temporary ShellLink COM object and writes it to `lnk_path`.
        let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
            .expect("create ShellLink");
        let w_target = wide_null(target);
        let w_args = wide_null(args);
        let w_work = wide_null(work_dir);
        let w_icon = wide_null(icon_loc);
        let w_lnk = wide_null(&lnk_path.to_string_lossy());
        // SAFETY: all wide strings are null-terminated and live through the calls.
        unsafe {
            link.SetPath(PCWSTR(w_target.as_ptr())).expect("SetPath");
            link.SetArguments(PCWSTR(w_args.as_ptr()))
                .expect("SetArguments");
            link.SetWorkingDirectory(PCWSTR(w_work.as_ptr()))
                .expect("SetWorkingDirectory");
            link.SetIconLocation(PCWSTR(w_icon.as_ptr()), icon_idx)
                .expect("SetIconLocation");
            let persist: IPersistFile = link.cast().expect("IPersistFile");
            persist.Save(PCWSTR(w_lnk.as_ptr()), true).expect("Save");
        }
    }

    #[test]
    fn resolve_empty_path_returns_none() {
        assert!(ShellShortcutResolver::resolve("").is_none());
        assert!(ShellShortcutResolver::resolve("   ").is_none());
        assert!(ShellShortcutResolver::resolve("\"\"").is_none());
    }

    #[test]
    fn resolve_http_url_returns_url_item() {
        let item = ShellShortcutResolver::resolve("https://github.com/Riekie3/Folder-Organizer")
            .expect("resolve url");
        assert_eq!(item.item_type, FolderItemType::Url);
        assert_eq!(item.display_name, "github.com");
        assert_eq!(
            item.target_path,
            "https://github.com/Riekie3/Folder-Organizer"
        );
    }

    #[test]
    fn resolve_directory_and_executable_and_store_app() {
        let win_dir = std::env::var("SystemRoot")
            .or_else(|_| std::env::var("windir"))
            .unwrap_or_else(|_| r"C:\Windows".to_owned());
        let sys_dir = format!(r"{win_dir}\System32");
        let dir_item = ShellShortcutResolver::resolve(&sys_dir).expect("resolve System32");
        assert_eq!(dir_item.item_type, FolderItemType::Folder);
        assert!(dir_item.display_name.eq_ignore_ascii_case("System32"));
        assert!(dir_item.target_path.eq_ignore_ascii_case(&sys_dir));

        let notepad = format!(r"{sys_dir}\notepad.exe");
        if Path::new(&notepad).is_file() {
            let exe_item = ShellShortcutResolver::resolve(&notepad).expect("resolve notepad");
            assert_eq!(exe_item.item_type, FolderItemType::Executable);
            assert!(exe_item.display_name.eq_ignore_ascii_case("notepad"));
            assert!(exe_item.target_path.eq_ignore_ascii_case(&notepad));
            assert!(
                exe_item
                    .working_directory
                    .as_deref()
                    .is_some_and(|w| w.eq_ignore_ascii_case(&sys_dir))
            );
        }

        let store = ShellShortcutResolver::resolve(
            r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
        )
        .expect("resolve store app");
        assert_eq!(store.item_type, FolderItemType::StoreApp);
        assert_eq!(store.display_name, "App");
        assert_eq!(
            store.aumid.as_deref(),
            Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App")
        );
    }

    #[test]
    fn resolve_temporary_lnk_and_url_files() {
        let _com = ComApartment::init_apartment().expect("init STA");
        let root = std::env::temp_dir().join(format!("gf-shortcut-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let win_dir = std::env::var("SystemRoot")
            .or_else(|_| std::env::var("windir"))
            .unwrap_or_else(|_| r"C:\Windows".to_owned());
        let sys_dir = format!(r"{win_dir}\System32");
        let notepad = format!(r"{sys_dir}\notepad.exe");
        let lnk_path = root.join("My Notes.lnk");
        create_test_lnk(&lnk_path, &notepad, "--readonly", &sys_dir, &notepad, 2);

        let lnk_item =
            ShellShortcutResolver::resolve(&lnk_path.to_string_lossy()).expect("resolve .lnk");
        assert_eq!(lnk_item.item_type, FolderItemType::Executable);
        assert_eq!(lnk_item.display_name, "My Notes");
        assert!(lnk_item.target_path.eq_ignore_ascii_case(&notepad));
        assert_eq!(
            lnk_item.shortcut_path.as_deref(),
            Some(lnk_path.to_string_lossy().as_ref())
        );
        assert_eq!(lnk_item.arguments.as_deref(), Some("--readonly"));
        assert!(
            lnk_item
                .working_directory
                .as_deref()
                .is_some_and(|w| w.eq_ignore_ascii_case(&sys_dir))
        );
        assert!(
            lnk_item
                .icon_location
                .as_deref()
                .is_some_and(|i| i.eq_ignore_ascii_case(&notepad))
        );
        assert_eq!(lnk_item.icon_index, 2);

        let url_path = root.join("GlassFolders Site.url");
        fs::write(
            &url_path,
            "[InternetShortcut]\r\nURL=https://example.com/docs\r\nIconFile=C:\\icons\\site.ico\r\nIconIndex=3\r\n",
        )
        .unwrap();
        let url_item =
            ShellShortcutResolver::resolve(&url_path.to_string_lossy()).expect("resolve .url");
        assert_eq!(url_item.item_type, FolderItemType::Url);
        assert_eq!(url_item.display_name, "GlassFolders Site");
        assert_eq!(url_item.target_path, "https://example.com/docs");
        assert_eq!(
            url_item.shortcut_path.as_deref(),
            Some(url_path.to_string_lossy().as_ref())
        );
        assert_eq!(
            url_item.icon_location.as_deref(),
            Some(r"C:\icons\site.ico")
        );
        assert_eq!(url_item.icon_index, 3);

        assert!(ShellShortcutResolver::target_exists(&lnk_item));
        assert!(ShellShortcutResolver::target_exists(&url_item));
        assert!(!ShellShortcutResolver::target_exists(&FolderItem {
            item_type: FolderItemType::Executable,
            target_path: r"C:\NonExistentDirectory\FakeApp12345.exe".to_owned(),
            ..Default::default()
        }));

        let _ = fs::remove_dir_all(&root);
    }
}
