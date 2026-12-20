//! High-resolution shell icon extraction via `IShellItemImageFactory`.
//!
//! Ports `Native/Shell/ShellImage.cs`. Callers must run on a thread with an
//! initialised COM apartment (see [`crate::com::ComApartment`]).

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP, HDC, HGDIOBJ, RGBQUAD,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
};
use windows::core::PCWSTR;

/// Top-down 32-bit BGRA icon pixels returned by [`try_get_icon`].
///
/// Whether pixels are straight or premultiplied depends on the shell source;
/// callers inspect them with `gf_core::icons::IconAnalysis::analyze`.
#[derive(Clone, Debug)]
pub struct RawShellIcon {
    pub pixels: Vec<u8>,
    pub width: i32,
    pub height: i32,
}

/// Asks Windows Shell for an icon up to `size x size` pixels for `path`
/// (`IShellItemImageFactory::GetImage` with `SIIGBF_ICONONLY`).
pub fn try_get_icon(path: &str, size: i32) -> Option<RawShellIcon> {
    if path.is_empty() || size <= 0 {
        return None;
    }
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is null-terminated and lives for the call; caller holds COM.
    let factory: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }.ok()?;
    // SAFETY: requests an icon-only HBITMAP up to `size x size`; freed by guard.
    let bitmap = unsafe { factory.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY) }.ok()?;
    if bitmap.is_invalid() {
        return None;
    }
    let _bitmap_guard = BitmapGuard(bitmap);
    read_hbitmap_bgra(bitmap)
}

fn read_hbitmap_bgra(bitmap: HBITMAP) -> Option<RawShellIcon> {
    let mut info = BITMAP::default();
    // SAFETY: `info` is writable and sized to `size_of::<BITMAP>()`.
    let got = unsafe {
        GetObjectW(
            HGDIOBJ(bitmap.0),
            size_of::<BITMAP>() as i32,
            Some(&mut info as *mut BITMAP as *mut c_void),
        )
    };
    if got == 0 {
        return None;
    }
    let width = info.bmWidth;
    let height = info.bmHeight.abs();
    if width <= 0 || height <= 0 {
        return None;
    }

    let byte_len = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(4)?;
    let mut pixels = vec![0u8; byte_len];

    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // negative selects top-down rows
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

    // SAFETY: creates a screen-compatible memory DC; freed by guard.
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return None;
    }
    let _dc_guard = DcGuard(dc);

    // SAFETY: `pixels` holds `width * height * 4` writable bytes for `height` scanlines.
    let lines = unsafe {
        GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    if lines != height {
        return None;
    }
    Some(RawShellIcon {
        pixels,
        width,
        height,
    })
}

struct BitmapGuard(HBITMAP);
impl Drop for BitmapGuard {
    fn drop(&mut self) {
        // SAFETY: `self.0` was returned by `GetImage` and is owned here.
        let _ = unsafe { DeleteObject(HGDIOBJ(self.0.0)) };
    }
}

struct DcGuard(HDC);
impl Drop for DcGuard {
    fn drop(&mut self) {
        // SAFETY: `self.0` was created by `CreateCompatibleDC`.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::ComApartment;

    #[test]
    fn extracts_icon_for_notepad_on_sta_thread() {
        let _com = ComApartment::init_apartment().expect("init STA");
        let notepad = std::env::var("SystemRoot")
            .or_else(|_| std::env::var("windir"))
            .map(|root| format!("{root}\\System32\\notepad.exe"))
            .unwrap_or_else(|_| r"C:\Windows\System32\notepad.exe".to_string());
        if !std::path::Path::new(&notepad).exists() {
            return;
        }
        let icon = try_get_icon(&notepad, 256).expect("shell returns icon for notepad.exe");
        assert!(icon.width > 0 && icon.width <= 256);
        assert!(icon.height > 0 && icon.height <= 256);
        assert_eq!(icon.pixels.len(), (icon.width * icon.height * 4) as usize);
        assert!(
            icon.pixels.iter().any(|&b| b != 0),
            "icon should not be all zeros"
        );
    }

    #[test]
    fn missing_or_empty_path_returns_none() {
        let _com = ComApartment::init_apartment().expect("init STA");
        assert!(try_get_icon("", 256).is_none());
        assert!(try_get_icon(r"Z:\definitely\not\a\real\file.exe", 256).is_none());
    }
}
