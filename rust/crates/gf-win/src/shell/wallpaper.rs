//! Read-only reader for the desktop wallpaper via `IDesktopWallpaper`.
//!
//! Ports `Native/Shell/DesktopWallpaper.cs`.

use std::path::PathBuf;

use gf_core::layout::RectInt;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use windows::core::{PCWSTR, PWSTR};

/// The wallpaper on one monitor: image path (`None` for a plain colour), fit
/// position (`DESKTOP_WALLPAPER_POSITION`), background colour (`COLORREF`
/// `0x00BBGGRR`), and monitor rectangle in screen pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WallpaperInfo {
    pub image_path: Option<String>,
    pub position: i32,
    pub background_color: u32,
    pub monitor: RectInt,
}

/// RAII guard for a COM task-allocated `PWSTR` (`CoTaskMemFree`).
struct CoTaskPwstr(PWSTR);

impl CoTaskPwstr {
    fn as_pcwstr(&self) -> PCWSTR {
        PCWSTR(self.0.0)
    }

    fn to_string_lossy(&self) -> String {
        if self.0.0.is_null() {
            return String::new();
        }
        // SAFETY: `self.0` is a valid null-terminated wide string returned by COM.
        unsafe { self.0.to_string().unwrap_or_default() }
    }
}

impl Drop for CoTaskPwstr {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: `self.0` was allocated with COM task memory by `IDesktopWallpaper`.
            unsafe { CoTaskMemFree(Some(self.0.0.cast())) };
        }
    }
}

/// Returns the wallpaper settings of the monitor containing `(screen_x, screen_y)`,
/// or `None` if the shell cannot answer. Must be called on a thread with an
/// initialised COM apartment.
pub fn try_read(screen_x: i32, screen_y: i32) -> Option<WallpaperInfo> {
    // SAFETY: Creates the shell `DesktopWallpaper` COM object on this COM apartment.
    let wallpaper: IDesktopWallpaper =
        unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }.ok()?;

    // SAFETY: `wallpaper` is a live `IDesktopWallpaper` COM object.
    let count = unsafe { wallpaper.GetMonitorDevicePathCount() }.ok()?;
    if count == 0 {
        return None;
    }

    for i in 0..count {
        // SAFETY: `i < count`; returned `PWSTR` is owned by `id_guard` and freed on drop.
        let Ok(raw_id) = (unsafe { wallpaper.GetMonitorDevicePathAt(i) }) else {
            continue;
        };
        let id_guard = CoTaskPwstr(raw_id);
        let id_str = id_guard.to_string_lossy();
        if id_str.is_empty() {
            continue;
        }
        // SAFETY: `id_guard` holds a valid null-terminated monitor device path.
        let Ok(rc) = (unsafe { wallpaper.GetMonitorRECT(id_guard.as_pcwstr()) }) else {
            continue;
        };
        if screen_x < rc.left || screen_x >= rc.right || screen_y < rc.top || screen_y >= rc.bottom
        {
            continue;
        }

        // SAFETY: Queries wallpaper path (freed via `CoTaskPwstr`), position, and background colour.
        let image_path = unsafe { wallpaper.GetWallpaper(id_guard.as_pcwstr()) }
            .ok()
            .map(CoTaskPwstr)
            .map(|p| p.to_string_lossy())
            .filter(|s| !s.trim().is_empty());
        // SAFETY: `wallpaper` is valid.
        let position = unsafe { wallpaper.GetPosition() }.map(|p| p.0).unwrap_or(4);
        // SAFETY: `wallpaper` is valid.
        let background_color = unsafe { wallpaper.GetBackgroundColor() }
            .map(|c| c.0)
            .unwrap_or(0);

        return Some(WallpaperInfo {
            image_path,
            position,
            background_color,
            monitor: RectInt::new(rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top),
        });
    }

    None
}

/// Returns `%APPDATA%\Microsoft\Windows\Themes\TranscodedWallpaper`, where
/// Windows keeps a copy of the current wallpaper if the original file moved.
pub fn transcoded_wallpaper_path() -> Option<PathBuf> {
    let app_data = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(app_data)
            .join("Microsoft")
            .join("Windows")
            .join("Themes")
            .join("TranscodedWallpaper"),
    )
}

/// Returns the bounding rectangle of the entire virtual desktop in screen pixels.
pub fn virtual_screen_rect() -> RectInt {
    // SAFETY: `GetSystemMetrics` is always safe to query for virtual-screen bounds.
    unsafe {
        RectInt::new(
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::ComApartment;
    use crate::desktop;

    #[test]
    fn try_read_returns_valid_monitor_rect_when_desktop_is_available() {
        let _com = ComApartment::init_apartment().expect("STA COM apartment");
        let work = desktop::primary_work_area();
        let cx = (work.left + work.right) / 2;
        let cy = (work.top + work.bottom) / 2;
        if let Some(info) = try_read(cx, cy) {
            assert!(info.monitor.width > 0);
            assert!(info.monitor.height > 0);
            assert!(cx >= info.monitor.left && cx < info.monitor.right());
            assert!(cy >= info.monitor.top && cy < info.monitor.bottom());
        }
        let vs = virtual_screen_rect();
        assert!(vs.width > 0 && vs.height > 0);
    }
}
