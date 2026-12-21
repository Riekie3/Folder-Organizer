//! Basic item icon cache service for R2.8 (`App/Services/IconCacheService.cs`).
//!
//! Reads and writes PNG icons under `<dev local>\IconCache` using the exact
//! section 5.3 filenames (`v2-<16-char-SHA256>[-low].png`), extracts 256 px
//! icons via `IShellItemImageFactory::GetImage` (`SIIGBF_ICONONLY`) on a
//! dedicated STA worker thread, analyzes/crops them with `IconAnalysis`, and
//! posts completion back to the UI thread's hidden message window.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use gf_core::icons::{IconAnalysis, IconCacheFiles};
use gf_core::launch::resolve_location_candidate;
use gf_core::layout::RectInt;
use gf_core::model::FolderItem;
use gf_win::com::ComApartment;
use gf_win::message_window::post_message;
use gf_win::shell::image::{try_extract_file_icon, try_get_icon};
use gf_win::wic::{
    decode_image_pbgra, decode_largest_frame_fitted_square_pbgra, encode_png_pbgra,
    premultiply_bgra_in_place,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};

use crate::popup::PopupItemIcon;

const SOURCE_ICON_SIZE: i32 = 256;

/// One icon loaded by the background STA worker thread, ready for the UI thread.
#[derive(Clone, Debug)]
pub struct LoadedItemIcon {
    pub item_id: String,
    pub memory_key: String,
    pub icon: PopupItemIcon,
}

/// Manages disk + in-memory icon caching and background STA extraction.
pub struct IconCacheService {
    disk_cache_dir: PathBuf,
    memory_cache: HashMap<String, PopupItemIcon>,
}

impl IconCacheService {
    pub fn new(disk_cache_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&disk_cache_dir);
        delete_old_cache_files(&disk_cache_dir);
        Self {
            disk_cache_dir,
            memory_cache: HashMap::new(),
        }
    }

    /// Clears the in-memory decoded icon cache (disk PNGs remain intact).
    #[allow(dead_code)] // Wired to Settings / MemoryTrim in Phase 8.
    pub fn trim_memory_cache(&mut self) {
        self.memory_cache.clear();
    }

    /// Returns the cached icon from memory or disk without calling into the
    /// Windows Shell, so it is fast enough for the UI thread.
    pub fn try_get_cached(&mut self, item: &FolderItem, pixel_size: u32) -> Option<PopupItemIcon> {
        let key = IconCacheFiles::key(item);
        let memory_key = format!("{key}@{pixel_size}");
        if let Some(cached) = self.memory_cache.get(&memory_key) {
            return Some(cached.clone());
        }

        // A user-chosen custom picture wins over the Windows icon. If the file
        // has gone missing or is unreadable, fall through to the Windows icon.
        if let Some(custom_path) = item.custom_icon_path.as_deref()
            && !custom_path.is_empty()
            && Path::new(custom_path).is_file()
            && let Some(custom) = load_custom_picture(Path::new(custom_path), pixel_size)
        {
            self.memory_cache.insert(memory_key, custom.clone());
            return Some(custom);
        }

        IconCacheFiles::adopt_version_130_icon(item, &self.disk_cache_dir);

        for is_low_res in [false, true] {
            let path = IconCacheFiles::path_for(&self.disk_cache_dir, &key, is_low_res);
            if !path.is_file() {
                continue;
            }
            if let Ok(decoded) = decode_image_pbgra(&path, Some(pixel_size)) {
                let icon = PopupItemIcon {
                    pixels: decoded.pixels,
                    width: decoded.width,
                    height: decoded.height,
                    is_low_res,
                };
                self.memory_cache.insert(memory_key, icon.clone());
                return Some(icon);
            }
        }
        None
    }

    /// Inserts a worker-loaded icon into the UI-thread memory cache.
    pub fn remember(&mut self, memory_key: String, icon: PopupItemIcon) {
        self.memory_cache.insert(memory_key, icon);
    }

    /// Spawns an STA worker thread (`CoInitializeEx(COINIT_APARTMENTTHREADED)`)
    /// to extract, cache to disk, and decode missing icons, posting
    /// `notify_msg` to `notify_hwnd` as each icon completes.
    pub fn load_missing(
        &self,
        items: Vec<FolderItem>,
        pixel_size: u32,
        notify_hwnd: HWND,
        notify_msg: u32,
        results: Arc<Mutex<Vec<LoadedItemIcon>>>,
    ) {
        if items.is_empty() {
            return;
        }
        let disk_cache_dir = self.disk_cache_dir.clone();
        // Raw HWND value is safe to send to a worker thread solely for PostMessageW.
        let target_raw = notify_hwnd.0 as usize;
        let _ = thread::Builder::new()
            .name("GlassFolders icon loader".to_string())
            .spawn(move || {
                let Ok(_com) = ComApartment::init_apartment() else {
                    return;
                };
                let target = HWND(target_raw as *mut std::ffi::c_void);
                for item in items {
                    if let Some(loaded) = extract_and_cache(&item, pixel_size, &disk_cache_dir) {
                        if let Ok(mut guard) = results.lock() {
                            guard.push(loaded);
                        }
                        let _ = post_message(target, notify_msg, WPARAM(0), LPARAM(0));
                    }
                }
            });
    }
}

/// Shell-path resolution order from `IconCacheService.ShellPaths`:
/// 1. Existing `.lnk` / `.url` shortcut path (honours custom shortcut icon)
/// 2. `shell:AppsFolder\<AUMID>` for Store apps
/// 3. Existing target file or folder path
/// 4. Fallback via `resolve_location_candidate` for bare system exes (`explorer.exe`, etc.)
pub fn shell_paths(item: &FolderItem) -> Vec<String> {
    let mut paths = Vec::new();
    if let Some(shortcut) = item.shortcut_path.as_deref()
        && !shortcut.is_empty()
        && Path::new(shortcut).is_file()
    {
        paths.push(shortcut.to_owned());
    }
    if let Some(aumid) = item.aumid.as_deref()
        && !aumid.is_empty()
    {
        paths.push(format!(r"shell:AppsFolder\{aumid}"));
    }
    if !item.target_path.is_empty() {
        let target = Path::new(&item.target_path);
        if target.is_file() || target.is_dir() {
            paths.push(item.target_path.clone());
        } else if let Some(resolved) = resolve_location_candidate(item)
            && !paths.iter().any(|p| p.eq_ignore_ascii_case(&resolved))
        {
            paths.push(resolved);
        }
    }
    paths
}

/// Loads a user-chosen picture fitted uniformly centered into a square of
/// `pixel_size x pixel_size`, never marked low resolution (`IconCacheService.LoadCustomPicture`).
fn load_custom_picture(path: &Path, pixel_size: u32) -> Option<PopupItemIcon> {
    let decoded = decode_largest_frame_fitted_square_pbgra(path, pixel_size).ok()?;
    Some(PopupItemIcon {
        pixels: decoded.pixels,
        width: decoded.width,
        height: decoded.height,
        is_low_res: false,
    })
}

fn extract_and_cache(
    item: &FolderItem,
    pixel_size: u32,
    disk_cache_dir: &Path,
) -> Option<LoadedItemIcon> {
    let key = IconCacheFiles::key(item);
    let memory_key = format!("{key}@{pixel_size}");

    if let Some(custom_path) = item.custom_icon_path.as_deref()
        && !custom_path.is_empty()
        && Path::new(custom_path).is_file()
        && let Some(custom) = load_custom_picture(Path::new(custom_path), pixel_size)
    {
        return Some(LoadedItemIcon {
            item_id: item.id.clone(),
            memory_key,
            icon: custom,
        });
    }

    let extracted = extract_from_shell(item).or_else(|| {
        try_extract_file_icon(
            item.icon_location.as_deref(),
            item.icon_index,
            &item.target_path,
        )
        .map(|img| (img.pixels, img.width, img.height, true))
    })?;

    let (final_pixels, final_w, final_h, is_low_res) = extracted;
    let disk_path = IconCacheFiles::path_for(disk_cache_dir, &key, is_low_res);
    let saved = encode_png_pbgra(&disk_path, &final_pixels, final_w, final_h).is_ok();
    let icon = if saved && let Ok(decoded) = decode_image_pbgra(&disk_path, Some(pixel_size)) {
        PopupItemIcon {
            pixels: decoded.pixels,
            width: decoded.width,
            height: decoded.height,
            is_low_res,
        }
    } else {
        PopupItemIcon {
            pixels: final_pixels,
            width: final_w,
            height: final_h,
            is_low_res,
        }
    };
    Some(LoadedItemIcon {
        item_id: item.id.clone(),
        memory_key,
        icon,
    })
}

fn extract_from_shell(item: &FolderItem) -> Option<(Vec<u8>, u32, u32, bool)> {
    for path in shell_paths(item) {
        let Some(mut raw) = try_get_icon(&path, SOURCE_ICON_SIZE) else {
            continue;
        };
        let analysis = IconAnalysis::analyze(&raw.pixels, raw.width, raw.height);
        if analysis.content == RectInt::default() {
            continue;
        }
        if analysis.is_straight_alpha {
            premultiply_bgra_in_place(&mut raw.pixels);
        }
        let (final_pixels, final_w, final_h) = if analysis.is_padded {
            crop_bgra(&raw.pixels, raw.width, raw.height, analysis.content)
        } else {
            (raw.pixels, raw.width as u32, raw.height as u32)
        };
        return Some((final_pixels, final_w, final_h, analysis.is_low_resolution));
    }
    None
}

fn crop_bgra(src: &[u8], src_w: i32, src_h: i32, rect: RectInt) -> (Vec<u8>, u32, u32) {
    let left = rect.left.clamp(0, src_w);
    let top = rect.top.clamp(0, src_h);
    let right = rect.right().clamp(left, src_w);
    let bottom = rect.bottom().clamp(top, src_h);
    let out_w = (right - left).max(1) as usize;
    let out_h = (bottom - top).max(1) as usize;
    let src_stride = (src_w as usize) * 4;
    let dst_stride = out_w * 4;
    let mut dst = vec![0u8; dst_stride * out_h];
    for row in 0..out_h {
        let src_start = ((top as usize) + row) * src_stride + (left as usize) * 4;
        let dst_start = row * dst_stride;
        dst[dst_start..dst_start + dst_stride]
            .copy_from_slice(&src[src_start..src_start + dst_stride]);
    }
    (dst, out_w as u32, out_h as u32)
}

/// Removes legacy pre-v2 PNG files that don't start with `IconCacheFiles::PREFIX`.
fn delete_old_cache_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
            && !name.starts_with(IconCacheFiles::PREFIX)
        {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use gf_core::model::FolderItemType;

    use super::*;

    #[test]
    fn shell_paths_follow_shortcut_then_aumid_then_target_order() {
        let tmp = std::env::temp_dir().join(format!("gf-sp-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp);
        let shortcut = tmp.join("app.lnk");
        let target = tmp.join("app.exe");
        fs::write(&shortcut, b"dummy").unwrap();
        fs::write(&target, b"dummy").unwrap();

        let item = FolderItem {
            id: "1".to_string(),
            display_name: "App".to_string(),
            item_type: FolderItemType::Shortcut,
            shortcut_path: Some(shortcut.to_string_lossy().into_owned()),
            aumid: Some("Vendor.App!Id".to_string()),
            target_path: target.to_string_lossy().into_owned(),
            ..FolderItem::default()
        };

        let paths = shell_paths(&item);
        assert_eq!(paths.len(), 3);
        assert_eq!(paths[0], shortcut.to_string_lossy());
        assert_eq!(paths[1], r"shell:AppsFolder\Vendor.App!Id");
        assert_eq!(paths[2], target.to_string_lossy());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn extracts_and_writes_v2_cache_file_in_temp_dir_and_reads_it_back() {
        let _com = ComApartment::init_apartment().expect("init STA");
        let cache_dir =
            std::env::temp_dir().join(format!("gf-icon-cache-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&cache_dir);

        let item = FolderItem {
            id: "notepad".to_string(),
            display_name: "Notepad".to_string(),
            item_type: FolderItemType::Executable,
            target_path: "notepad.exe".to_string(),
            ..FolderItem::default()
        };

        let mut service = IconCacheService::new(cache_dir.clone());
        assert!(service.try_get_cached(&item, 64).is_none());

        let loaded = extract_and_cache(&item, 64, &cache_dir).expect("extract notepad icon");
        assert_eq!(loaded.item_id, "notepad");
        assert!(loaded.icon.width > 0 && loaded.icon.height > 0);

        let key = IconCacheFiles::key(&item);
        let expected_file = IconCacheFiles::path_for(&cache_dir, &key, loaded.icon.is_low_res);
        assert!(
            expected_file.is_file(),
            "expected cached PNG at {}",
            expected_file.display()
        );

        // Fresh service reads directly from disk cache without calling Shell.
        let mut fresh = IconCacheService::new(cache_dir.clone());
        let from_disk = fresh.try_get_cached(&item, 64).expect("disk cache hit");
        assert_eq!(from_disk.width, 64);
        assert_eq!(from_disk.is_low_res, loaded.icon.is_low_res);

        let _ = fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn custom_picture_old_cache_cleanup_trim_and_legacy_fallback_work() {
        let _com = ComApartment::init_apartment().expect("init STA");
        let root = std::env::temp_dir().join(format!("gf-icon-full-test-{}", std::process::id()));
        let cache_dir = root.join("IconCache");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&cache_dir).unwrap();

        // Pre-v2 legacy PNG should be pruned on startup; v2 PNG should be kept.
        let legacy = cache_dir.join("old-icon.png");
        let modern = cache_dir.join(format!("{}keep.png", IconCacheFiles::PREFIX));
        fs::write(&legacy, b"not-used").unwrap();
        fs::write(&modern, b"keep-me").unwrap();

        let mut service = IconCacheService::new(cache_dir.clone());
        assert!(!legacy.exists(), "legacy pre-v2 PNG should be pruned");
        assert!(modern.exists(), "v2 PNG should be kept");

        // Custom non-square picture wins immediately in try_get_cached and is never low-res.
        let custom_png = root.join("custom.png");
        let white_rect = vec![255u8; 40 * 20 * 4];
        encode_png_pbgra(&custom_png, &white_rect, 40, 20).expect("write custom PNG");

        let custom_item = FolderItem {
            id: "custom-1".to_string(),
            display_name: "Custom".to_string(),
            item_type: FolderItemType::File,
            target_path: r"Z:\missing\sample.txt".to_string(),
            custom_icon_path: Some(custom_png.to_string_lossy().into_owned()),
            ..FolderItem::default()
        };
        let icon = service
            .try_get_cached(&custom_item, 64)
            .expect("custom picture loads directly");
        assert_eq!((icon.width, icon.height), (64, 64));
        assert!(!icon.is_low_res);

        // Trim clears memory cache; removing custom file falls back to legacy SHGetFileInfoW icon.
        service.trim_memory_cache();
        fs::remove_file(&custom_png).unwrap();
        assert!(service.try_get_cached(&custom_item, 64).is_none());

        let fallback = extract_and_cache(&custom_item, 64, &cache_dir)
            .expect("legacy file icon fallback succeeds for missing .txt");
        assert!(fallback.icon.is_low_res);
        assert!(fallback.icon.width > 0 && fallback.icon.height > 0);

        let _ = fs::remove_dir_all(&root);
    }
}
