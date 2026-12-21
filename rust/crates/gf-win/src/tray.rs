//! System notification area (tray) icon backed by `Shell_NotifyIconW`.
//!
//! Ports the Win32 icon generation and tray host in
//! `src/GlassFolders.App/Services/TrayService.cs`:
//! - Selects the closest frame from `assets/app.ico` at the tray's DPI-scaled
//!   small-icon size (`GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem())`).
//! - Desaturates and reduces alpha to 75% when paused (`"GlassFolders (Paused)"`).
//! - Recreates the icon on `TaskbarCreated` (`recreate`) and removes it cleanly
//!   on drop.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use windows::Win32::Foundation::{E_FAIL, HWND, POINT};
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject, HGDIOBJ};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, GetCursorPos, HICON, ICONINFO, SM_CXSMICON,
    SetForegroundWindow, WM_USER,
};
use windows::core::{Error, Interface, Result};

/// Callback message sent to the tray owner window (`WM_USER + 100`, matching
/// `TrayService.cs` line 18).
pub const WM_TRAY_CALLBACK: u32 = WM_USER + 100;

/// Returns the tray small-icon pixel dimension for the current system DPI
/// (16 px at 100%, 20 px at 125%, 24 px at 150%).
pub fn tray_icon_size_px() -> u32 {
    // SAFETY: read-only system DPI and metric queries.
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    // SAFETY: `SM_CXSMICON` is a valid system metric index.
    let raw = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) };
    raw.max(16) as u32
}

/// Converts a straight-BGRA pixel buffer in place into the muted greyscale
/// paused tray icon (`TrayService.cs` lines 224–232).
pub fn desaturate_paused_bgra(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        let grey = (0.114 * f64::from(px[0]) + 0.587 * f64::from(px[1]) + 0.299 * f64::from(px[2]))
            .round()
            .clamp(0.0, 255.0) as u8;
        px[0] = grey;
        px[1] = grey;
        px[2] = grey;
        px[3] = ((u16::from(px[3]) * 3) / 4) as u8;
    }
}

/// Decodes the `.ico` frame whose width is the smallest `>= target_size` (or
/// the largest available frame), scales to `target_size × target_size` if
/// needed, and returns straight 32-bit BGRA pixels.
pub fn decode_best_ico_frame_bgra(ico_bytes: &[u8], target_size: u32) -> Result<Vec<u8>> {
    let target = target_size.max(16);
    // SAFETY: creates the in-process WIC factory on this COM thread.
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }?;
    // SAFETY: creates an empty WIC memory stream.
    let stream = unsafe { factory.CreateStream() }?;
    // SAFETY: `ico_bytes` lives for the entire decode call below.
    unsafe { stream.InitializeFromMemory(ico_bytes) }?;
    // SAFETY: decodes the multi-frame ICO from the memory stream.
    let decoder = unsafe {
        factory.CreateDecoderFromStream(&stream, ptr::null(), WICDecodeMetadataCacheOnLoad)
    }?;
    // SAFETY: reads the number of frames in the ICO.
    let count = unsafe { decoder.GetFrameCount() }?;
    if count == 0 {
        return Err(Error::new(E_FAIL, "ICO contains no frames"));
    }

    let mut best_ge: Option<(u32, u32)> = None;
    let mut best_max: (u32, u32) = (0, 0);
    for i in 0..count {
        // SAFETY: `i < count`.
        if let Ok(frame) = unsafe { decoder.GetFrame(i) } {
            let mut w = 0u32;
            let mut h = 0u32;
            // SAFETY: out pointers live on this stack.
            if unsafe { frame.GetSize(&mut w, &mut h) }.is_ok() {
                if w >= target && best_ge.is_none_or(|(_, bw)| w < bw) {
                    best_ge = Some((i, w));
                }
                if w >= best_max.1 {
                    best_max = (i, w);
                }
            }
        }
    }

    let chosen_index = best_ge.map(|(i, _)| i).unwrap_or(best_max.0);
    // SAFETY: `chosen_index < count`.
    let frame = unsafe { decoder.GetFrame(chosen_index) }?;
    let mut src_w = 0u32;
    let mut src_h = 0u32;
    // SAFETY: out pointers live on this stack.
    unsafe { frame.GetSize(&mut src_w, &mut src_h) }?;

    let source: IWICBitmapSource = if src_w != target || src_h != target {
        // SAFETY: creates a WIC scaler backed by `frame`.
        let scaler = unsafe { factory.CreateBitmapScaler() }?;
        // SAFETY: scales uniformly to `target x target`.
        unsafe { scaler.Initialize(&frame, target, target, WICBitmapInterpolationModeFant) }?;
        scaler.cast()?
    } else {
        frame.cast()?
    };

    // SAFETY: creates a WIC format converter to straight 32bpp BGRA.
    let converter = unsafe { factory.CreateFormatConverter() }?;
    // SAFETY: converts the chosen frame to straight BGRA32.
    unsafe {
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }?;

    let stride = target * 4;
    let mut pixels = vec![0u8; (stride * target) as usize];
    // SAFETY: `pixels` holds `stride * target` bytes.
    unsafe { converter.CopyPixels(ptr::null(), stride, &mut pixels) }?;
    Ok(pixels)
}

/// Builds a Win32 `HICON` from a top-down straight-BGRA `size × size` pixel
/// buffer (`CreateIconIndirect`). Caller owns the returned `HICON` and must
/// release it via `DestroyIcon`.
pub fn create_hicon_from_bgra(pixels: &[u8], size: u32) -> Result<HICON> {
    let expected = (size * size * 4) as usize;
    if size == 0 || pixels.len() < expected {
        return Err(Error::new(E_FAIL, "BGRA icon buffer too small"));
    }
    // SAFETY: `pixels` holds at least `size * size * 4` bytes.
    let hbm_color = unsafe {
        CreateBitmap(
            size as i32,
            size as i32,
            1,
            32,
            Some(pixels.as_ptr() as *const c_void),
        )
    };
    if hbm_color.is_invalid() {
        return Err(Error::from_thread());
    }
    // SAFETY: creates a 1-bpp monochrome mask bitmap of the same dimensions.
    let hbm_mask = unsafe { CreateBitmap(size as i32, size as i32, 1, 1, None) };
    if hbm_mask.is_invalid() {
        // SAFETY: `hbm_color` is owned by this function and unused.
        let _ = unsafe { DeleteObject(HGDIOBJ(hbm_color.0)) };
        return Err(Error::from_thread());
    }

    let info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    // SAFETY: `info` points to valid temporary GDI bitmaps that `CreateIconIndirect` copies.
    let icon = unsafe { CreateIconIndirect(&info) };
    // SAFETY: `CreateIconIndirect` copied both bitmaps; free our temporary GDI handles.
    unsafe {
        let _ = DeleteObject(HGDIOBJ(hbm_color.0));
        let _ = DeleteObject(HGDIOBJ(hbm_mask.0));
    }
    icon
}

/// Current screen cursor coordinates in physical pixels (for placing the tray menu).
pub fn cursor_screen_pos() -> (i32, i32) {
    let mut pt = POINT::default();
    // SAFETY: `pt` is a valid stack out buffer.
    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
        (pt.x, pt.y)
    } else {
        (0, 0)
    }
}

/// Brings `hwnd` to the foreground before opening a tray context menu so
/// clicking outside dismisses the menu cleanly.
pub fn set_foreground(hwnd: HWND) {
    // SAFETY: standard Win32 foreground call for our own message window.
    let _ = unsafe { SetForegroundWindow(hwnd) };
}

fn fill_tip(buf: &mut [u16; 128], text: &str) {
    buf.fill(0);
    for (slot, unit) in buf.iter_mut().take(127).zip(text.encode_utf16()) {
        *slot = unit;
    }
}

fn build_tray_hicon(ico_bytes: &[u8], paused: bool) -> Result<HICON> {
    let size = tray_icon_size_px();
    let mut pixels = decode_best_ico_frame_bgra(ico_bytes, size)?;
    if paused {
        desaturate_paused_bgra(&mut pixels);
    }
    create_hicon_from_bgra(&pixels, size)
}

/// Owned system tray notification icon. Removes the icon and frees its `HICON`
/// automatically on drop.
pub struct TrayIcon {
    hwnd: HWND,
    id: u32,
    ico_bytes: &'static [u8],
    hicon: HICON,
    paused: bool,
    added: bool,
}

impl TrayIcon {
    /// Registers a new system tray icon owned by `hwnd` using `ico_bytes`.
    pub fn new(hwnd: HWND, id: u32, ico_bytes: &'static [u8]) -> Result<Self> {
        let hicon = build_tray_hicon(ico_bytes, false)?;
        let mut tray = Self {
            hwnd,
            id,
            ico_bytes,
            hicon,
            paused: false,
            added: false,
        };
        tray.add_icon();
        Ok(tray)
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Updates the tray icon (colour vs greyed-out paused icon) and tooltip.
    pub fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        if let Ok(next_icon) = build_tray_hicon(self.ico_bytes, paused) {
            let old = std::mem::replace(&mut self.hicon, next_icon);
            if !old.is_invalid() {
                // SAFETY: `old` is our previous icon handle, no longer referenced after modify.
                let _ = unsafe { DestroyIcon(old) };
            }
        }
        let mut nid = self.base_nid();
        nid.uFlags = NIF_ICON | NIF_TIP;
        nid.hIcon = self.hicon;
        fill_tip(&mut nid.szTip, &self.tooltip());
        // SAFETY: updates our registered tray icon with the new handle and tooltip.
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }

    /// Re-registers the tray icon after Explorer restarts (`TaskbarCreated`).
    pub fn recreate(&mut self) {
        self.remove_icon();
        if let Ok(next_icon) = build_tray_hicon(self.ico_bytes, self.paused) {
            let old = std::mem::replace(&mut self.hicon, next_icon);
            if !old.is_invalid() {
                // SAFETY: frees the replaced icon handle.
                let _ = unsafe { DestroyIcon(old) };
            }
        }
        self.add_icon();
    }

    fn tooltip(&self) -> String {
        if self.paused {
            format!("{} (Paused)", gf_core::identity::TRAY_TOOLTIP)
        } else {
            gf_core::identity::TRAY_TOOLTIP.to_owned()
        }
    }

    fn base_nid(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: self.id,
            ..Default::default()
        }
    }

    fn add_icon(&mut self) {
        let mut nid = self.base_nid();
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_CALLBACK;
        nid.hIcon = self.hicon;
        fill_tip(&mut nid.szTip, &self.tooltip());
        // SAFETY: adds our notification icon to the shell tray.
        self.added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool();
    }

    fn remove_icon(&mut self) {
        if !self.added {
            return;
        }
        let nid = self.base_nid();
        // SAFETY: removes our notification icon from the shell tray.
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
        self.added = false;
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.remove_icon();
        if !self.hicon.is_invalid() {
            // SAFETY: destroys the icon handle owned by this `TrayIcon`.
            let _ = unsafe { DestroyIcon(self.hicon) };
            self.hicon = HICON::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::ComApartment;

    #[test]
    fn desaturate_paused_bgra_computes_luma_and_three_quarter_alpha() {
        // Pure red (B=0, G=0, R=200, A=200) -> grey = round(0.299 * 200) = 60, A = 150.
        let mut px = vec![0u8, 0, 200, 200, 100, 150, 50, 255];
        desaturate_paused_bgra(&mut px);
        assert_eq!(&px[0..4], &[60, 60, 60, 150]);
        let g2 = (0.114f64 * 100.0 + 0.587 * 150.0 + 0.299 * 50.0).round() as u8;
        assert_eq!(&px[4..8], &[g2, g2, g2, 191]);
    }

    #[test]
    fn decodes_app_ico_frame_and_builds_destroyable_hicon() {
        let _com = ComApartment::init_apartment().unwrap();
        let ico = include_bytes!("../../../../assets/app.ico");
        let size = tray_icon_size_px();
        assert!(size >= 16);
        let mut pixels = decode_best_ico_frame_bgra(ico, size).unwrap();
        assert_eq!(pixels.len(), (size * size * 4) as usize);
        assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[3] > 0));

        let normal = create_hicon_from_bgra(&pixels, size).unwrap();
        assert!(!normal.is_invalid());
        // SAFETY: destroys the test icon handle.
        unsafe { DestroyIcon(normal) }.unwrap();

        desaturate_paused_bgra(&mut pixels);
        let paused = create_hicon_from_bgra(&pixels, size).unwrap();
        assert!(!paused.is_invalid());
        // SAFETY: destroys the test icon handle.
        unsafe { DestroyIcon(paused) }.unwrap();
    }
}
