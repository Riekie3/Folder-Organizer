//! One-shot screen pixel capture and Windows glass-availability queries.
//!
//! Ports `Native/ScreenCapture.cs` (`BitBlt` with `SRCCOPY | CAPTUREBLT` into
//! a transient top-down 32-bit DIB section whose pixels live only for the
//! length of the callback) plus the Win32 high-contrast and transparency-effect
//! checks used by `BackdropSnapshot.IsGlassAllowed`.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use gf_core::layout::RectInt;
use windows::Win32::Foundation::{ERROR_SUCCESS, LPARAM, POINT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HBITMAP, HDC, HGDIOBJ, HMONITOR,
    MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint, RGBQUAD, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SystemParametersInfoW,
};
use windows::core::{BOOL, w};

/// Captures `area` in physical screen coordinates and passes the top-down BGRA
/// pixels `(pixels, width, height, stride)` to `read`.
///
/// The DIB is destroyed before this function returns, so no full-screen copy
/// stays in memory and nothing is written to disk. Returns `None` for empty
/// areas or when Windows refuses capture (for example on the lock screen or a
/// UAC prompt).
pub fn try_read_screen<T>(
    area: RectInt,
    read: impl FnOnce(&[u8], i32, i32, i32) -> T,
) -> Option<T> {
    if area.width <= 0 || area.height <= 0 {
        return None;
    }
    let byte_len = usize::try_from(area.width)
        .ok()?
        .checked_mul(usize::try_from(area.height).ok()?)?
        .checked_mul(4)?;
    let stride = area.width.checked_mul(4)?;

    // SAFETY: NULL asks for the entire virtual screen's DC; released by guard.
    let screen = unsafe { GetDC(None) };
    if screen.is_invalid() {
        return None;
    }
    let _screen_guard = ScreenDcGuard(screen);

    // SAFETY: creates a memory DC compatible with the screen; deleted by guard.
    let memory = unsafe { CreateCompatibleDC(Some(screen)) };
    if memory.is_invalid() {
        return None;
    }
    let _memory_guard = MemoryDcGuard(memory);

    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: area.width,
            biHeight: -area.height, // negative selects a top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [RGBQUAD::default()],
    };

    let mut bits: *mut c_void = ptr::null_mut();
    // SAFETY: `info` is fully initialized and `bits` is a valid out pointer.
    let bitmap =
        unsafe { CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
            .ok()?;
    if bits.is_null() {
        // SAFETY: `bitmap` was created above and has not been selected.
        let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
        return None;
    }
    let _bitmap_guard = DibGuard {
        memory,
        bitmap,
        old: None,
    };

    // SAFETY: `memory` is a live memory DC and `bitmap` is our fresh DIB.
    let previous = unsafe { SelectObject(memory, HGDIOBJ(bitmap.0)) };
    if previous.is_invalid() {
        return None;
    }
    let mut _bitmap_guard = _bitmap_guard;
    _bitmap_guard.old = Some(previous);

    // SAFETY: `memory` holds a `width x height` DIB and `screen` is the live
    // screen DC; `SRCCOPY | CAPTUREBLT` includes other layered windows.
    unsafe {
        BitBlt(
            memory,
            0,
            0,
            area.width,
            area.height,
            Some(screen),
            area.left,
            area.top,
            SRCCOPY | CAPTUREBLT,
        )
    }
    .ok()?;

    // SAFETY: ensures GDI has finished writing into the DIB's pixel memory.
    let _ = unsafe { GdiFlush() };

    // SAFETY: `bits` points to `byte_len` readable bytes owned by `bitmap`,
    // which stays alive until `_bitmap_guard` drops after `read` returns.
    let pixels = unsafe { std::slice::from_raw_parts(bits as *const u8, byte_len) };
    Some(read(pixels, area.width, area.height, stride))
}

/// Scale of `monitor` as a factor of 96 DPI (1.25 means 125%).
pub fn monitor_scale(monitor: HMONITOR) -> f64 {
    let mut dpi_x = 0u32;
    let mut dpi_y = 0u32;
    // SAFETY: `dpi_x` and `dpi_y` are valid out pointers for GetDpiForMonitor.
    if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }.is_ok()
        && dpi_x > 0
    {
        return f64::from(dpi_x) / 96.0;
    }
    // SAFETY: reads the process's system DPI.
    let system_dpi = unsafe { GetDpiForSystem() };
    if system_dpi > 0 {
        f64::from(system_dpi) / 96.0
    } else {
        1.0
    }
}

/// Scale of the primary monitor as a factor of 96 DPI.
pub fn primary_monitor_scale() -> f64 {
    // SAFETY: MONITOR_DEFAULTTOPRIMARY always yields a valid primary monitor.
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    monitor_scale(monitor)
}

/// True when Windows high-contrast mode is active (`SystemParameters.HighContrast`).
pub fn is_high_contrast() -> bool {
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..HIGHCONTRASTW::default()
    };
    // SAFETY: `hc.cbSize` is initialized and `hc` is a valid out buffer.
    if unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(&mut hc as *mut HIGHCONTRASTW as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok()
    {
        hc.dwFlags.contains(HCF_HIGHCONTRASTON)
    } else {
        false
    }
}

/// True when Windows' "Animation effects" (client-area animations) setting is on.
/// Matches WPF `SystemParameters.ClientAreaAnimation`: defaults to `true` if
/// `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)` fails.
pub fn is_client_area_animation_enabled() -> bool {
    let mut enabled = BOOL::from(true);
    // SAFETY: `enabled` is a valid BOOL out buffer for SPI_GETCLIENTAREAANIMATION.
    if unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut BOOL as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok()
    {
        enabled.as_bool()
    } else {
        true
    }
}

/// True when Windows' "Choose your mode" for apps is set to Light
/// (`HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme`).
/// Matches `AppearanceService.WindowsAppsUseLightTheme`: returns `false` (Dark)
/// when the key or value is absent or unreadable.
pub fn apps_use_light_theme() -> bool {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: static wide strings and stack out buffers; RegGetValueW never
    // retains any pointers.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    status == ERROR_SUCCESS && value != 0
}

/// Reads the optional wide-string area name carried in `WM_SETTINGCHANGE`'s
/// `lparam` (for example `"ImmersiveColorSet"`).
///
/// # Safety
/// Must only be called synchronously during `WM_SETTINGCHANGE` with the
/// `lparam` supplied by Windows.
pub unsafe fn setting_change_name(lparam: LPARAM) -> Option<String> {
    if lparam.0 == 0 {
        return None;
    }
    let ptr = lparam.0 as *const u16;
    let mut len = 0usize;
    // SAFETY: Windows guarantees a null-terminated UTF-16 string in lParam for
    // WM_SETTINGCHANGE; capped at 256 code units as a defensive bound.
    unsafe {
        while len < 256 && *ptr.add(len) != 0 {
            len += 1;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(
            ptr, len,
        )))
    }
}

/// True when Windows transparency effects are enabled in Personalize settings.
/// Matches `BackdropSnapshot.IsTransparencyEnabled`: returns `true` if the key
/// or value is absent or unreadable.
pub fn is_transparency_enabled() -> bool {
    let mut value = 1u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: static wide strings and stack out buffers; RegGetValueW never
    // retains any pointers.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    status != ERROR_SUCCESS || value != 0
}

struct ScreenDcGuard(HDC);
impl Drop for ScreenDcGuard {
    fn drop(&mut self) {
        // SAFETY: `self.0` was returned by `GetDC(None)`.
        let _ = unsafe { ReleaseDC(None, self.0) };
    }
}

struct MemoryDcGuard(HDC);
impl Drop for MemoryDcGuard {
    fn drop(&mut self) {
        // SAFETY: `self.0` was created by `CreateCompatibleDC` and has no live bitmap.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

struct DibGuard {
    memory: HDC,
    bitmap: HBITMAP,
    old: Option<HGDIOBJ>,
}

impl Drop for DibGuard {
    fn drop(&mut self) {
        if let Some(old) = self.old {
            // SAFETY: restores the original bitmap before deleting our DIB.
            let _ = unsafe { SelectObject(self.memory, old) };
        }
        // SAFETY: `bitmap` is no longer selected into any DC.
        let _ = unsafe { DeleteObject(HGDIOBJ(self.bitmap.0)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::primary_work_area;

    #[test]
    fn empty_or_negative_area_returns_none() {
        assert!(try_read_screen(RectInt::new(0, 0, 0, 10), |_, _, _, _| 1).is_none());
        assert!(try_read_screen(RectInt::new(0, 0, 10, 0), |_, _, _, _| 1).is_none());
        assert!(try_read_screen(RectInt::new(0, 0, -5, 10), |_, _, _, _| 1).is_none());
    }

    #[test]
    fn screen_capture_reads_pixels_with_expected_dimensions_and_stride() {
        let work = primary_work_area();
        let width = (work.right - work.left).clamp(1, 64);
        let height = (work.bottom - work.top).clamp(1, 64);
        let area = RectInt::new(work.left, work.top, width, height);

        let result = try_read_screen(area, |pixels, w, h, stride| (pixels.len(), w, h, stride));
        assert_eq!(
            result,
            Some(((width * height * 4) as usize, width, height, width * 4))
        );
    }

    #[test]
    fn primary_monitor_scale_is_positive() {
        let scale = primary_monitor_scale();
        assert!((0.5..=8.0).contains(&scale), "unexpected DPI scale {scale}");
        // Smoke-check the system setting queries don't panic.
        let _ = is_high_contrast();
        let _ = is_transparency_enabled();
        let _ = apps_use_light_theme();
        let _ = is_client_area_animation_enabled();
    }

    #[test]
    fn setting_change_name_decodes_null_and_wide_strings() {
        // SAFETY: LPARAM(0) is never dereferenced.
        assert_eq!(unsafe { setting_change_name(LPARAM(0)) }, None);
        let wide: Vec<u16> = "ImmersiveColorSet\0".encode_utf16().collect();
        // SAFETY: `wide` is null-terminated and lives across the call.
        let decoded = unsafe { setting_change_name(LPARAM(wide.as_ptr() as isize)) };
        assert_eq!(decoded.as_deref(), Some("ImmersiveColorSet"));
    }
}
