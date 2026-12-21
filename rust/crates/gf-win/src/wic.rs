//! Windows Imaging Component (WIC) PNG/image decoding and PNG encoding.
//!
//! Used by the icon disk cache (`IconCacheService`, R2.8) and synthetic sample
//! rendering (`--render-samples`, R2.10), avoiding any third-party image crate
//! per section 4.1 of the plan.

use std::path::Path;
use std::ptr;

use windows::Win32::Foundation::{E_FAIL, GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    GUID_WICPixelFormat32bppPBGRA, IWICBitmapFrameDecode, IWICBitmapFrameEncode, IWICBitmapSource,
    IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapEncoderNoCache,
    WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::StructuredStorage::IPropertyBag2;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows::core::{Error, Interface, PCWSTR, Result};

/// Decoded image in top-down 32-bit premultiplied BGRA format.
#[derive(Clone, Debug)]
pub struct DecodedImage {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Decoded image in top-down 32-bit straight BGRA format along with its
/// pre-scaled original dimensions (used by `WallpaperService` to map monitor
/// coordinates before scaling to the 640 px decode buffer).
#[derive(Clone, Debug)]
pub struct DecodedSizedImage {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub original_width: u32,
    pub original_height: u32,
}

fn create_factory() -> Result<IWICImagingFactory> {
    // SAFETY: creates the standard in-process WIC imaging factory; caller holds COM.
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn wide_null(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Decodes an image file (PNG, ICO, JPG, BMP, GIF, TIFF) into top-down 32-bit
/// premultiplied BGRA. When `target_width` is `Some(w)` and differs from the
/// decoded width, scales uniformly preserving aspect ratio.
pub fn decode_image_pbgra(path: &Path, target_width: Option<u32>) -> Result<DecodedImage> {
    let factory = create_factory()?;
    let wide = wide_null(path);
    // SAFETY: `wide` is null-terminated; loads metadata immediately so the file closes cleanly.
    let decoder = unsafe {
        factory.CreateDecoderFromFilename(
            PCWSTR(wide.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnLoad,
        )
    }?;
    decode_first_frame_pbgra(&factory, &decoder, target_width)
}

/// Decodes an in-memory image buffer (PNG, ICO, JPG, BMP, GIF, TIFF) into
/// top-down 32-bit premultiplied BGRA. When `target_width` is `Some(w)`, scales
/// uniformly preserving aspect ratio.
pub fn decode_image_bytes_pbgra(bytes: &[u8], target_width: Option<u32>) -> Result<DecodedImage> {
    let factory = create_factory()?;
    // SAFETY: creates an empty WIC stream bound to the live factory.
    let stream = unsafe { factory.CreateStream() }?;
    // SAFETY: `bytes` remains alive for the full duration of decoding below.
    unsafe { stream.InitializeFromMemory(bytes) }?;
    // SAFETY: `stream` is initialized with `bytes`; metadata is cached on load.
    let decoder = unsafe {
        factory.CreateDecoderFromStream(&stream, ptr::null(), WICDecodeMetadataCacheOnLoad)
    }?;
    decode_first_frame_pbgra(&factory, &decoder, target_width)
}

fn decode_first_frame_pbgra(
    factory: &IWICImagingFactory,
    decoder: &windows::Win32::Graphics::Imaging::IWICBitmapDecoder,
    target_width: Option<u32>,
) -> Result<DecodedImage> {
    // SAFETY: frame 0 always exists on valid decoded images.
    let frame = unsafe { decoder.GetFrame(0) }?;
    let mut src_w = 0u32;
    let mut src_h = 0u32;
    // SAFETY: out pointers live on this stack.
    unsafe { frame.GetSize(&mut src_w, &mut src_h) }?;

    let mut out_w = src_w.max(1);
    let mut out_h = src_h.max(1);
    let source: IWICBitmapSource = if let Some(req_w) = target_width
        && req_w > 0
        && req_w != src_w
        && src_w > 0
        && src_h > 0
    {
        out_w = req_w;
        out_h = ((f64::from(src_h) * f64::from(req_w) / f64::from(src_w))
            .round()
            .max(1.0)) as u32;
        // SAFETY: creates a WIC scaler backed by `frame`.
        let scaler = unsafe { factory.CreateBitmapScaler() }?;
        // SAFETY: configures Fant resampling to `(out_w, out_h)`.
        unsafe { scaler.Initialize(&frame, out_w, out_h, WICBitmapInterpolationModeFant) }?;
        scaler.cast()?
    } else {
        frame.cast()?
    };

    // SAFETY: converts any WIC pixel format to 32-bit premultiplied BGRA.
    let converter = unsafe { factory.CreateFormatConverter() }?;
    // SAFETY: `source` stays alive while `converter` reads from it.
    unsafe {
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
    }

    let stride = out_w.checked_mul(4).unwrap_or(0);
    let mut pixels = vec![0u8; (stride as usize).saturating_mul(out_h as usize)];
    // SAFETY: `pixels` holds `stride * out_h` writable bytes.
    unsafe { converter.CopyPixels(ptr::null(), stride, &mut pixels) }?;
    Ok(DecodedImage {
        pixels,
        width: out_w,
        height: out_h,
    })
}

/// Decodes an image file into top-down 32-bit straight BGRA (`32bppBGRA`),
/// downscaling uniformly only when `original_width > max_width` (matching
/// `WallpaperService.Load`'s `DecodePixelWidth = Math.Min(originalWidth, 640)`).
pub fn decode_image_bgra_max_width(path: &Path, max_width: u32) -> Result<DecodedSizedImage> {
    let factory = create_factory()?;
    let wide = wide_null(path);
    // SAFETY: `wide` is null-terminated; loads metadata immediately so the file closes cleanly.
    let decoder = unsafe {
        factory.CreateDecoderFromFilename(
            PCWSTR(wide.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnLoad,
        )
    }?;
    // SAFETY: frame 0 always exists on valid decoded images.
    let frame = unsafe { decoder.GetFrame(0) }?;
    let mut src_w = 0u32;
    let mut src_h = 0u32;
    // SAFETY: out pointers live on this stack.
    unsafe { frame.GetSize(&mut src_w, &mut src_h) }?;
    if src_w == 0 || src_h == 0 {
        return Err(windows::core::Error::from_hresult(
            windows::Win32::Foundation::E_FAIL,
        ));
    }

    let mut out_w = src_w;
    let mut out_h = src_h;
    let source: IWICBitmapSource = if max_width > 0 && src_w > max_width {
        out_w = max_width;
        out_h = ((f64::from(src_h) * f64::from(max_width) / f64::from(src_w))
            .round()
            .max(1.0)) as u32;
        // SAFETY: creates a WIC scaler backed by `frame`.
        let scaler = unsafe { factory.CreateBitmapScaler() }?;
        // SAFETY: configures Fant resampling to `(out_w, out_h)`.
        unsafe { scaler.Initialize(&frame, out_w, out_h, WICBitmapInterpolationModeFant) }?;
        scaler.cast()?
    } else {
        frame.cast()?
    };

    // SAFETY: converts any WIC pixel format to 32-bit straight BGRA.
    let converter = unsafe { factory.CreateFormatConverter() }?;
    // SAFETY: `source` stays alive while `converter` reads from it.
    unsafe {
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
    }

    let stride = out_w.checked_mul(4).unwrap_or(0);
    let mut pixels = vec![0u8; (stride as usize).saturating_mul(out_h as usize)];
    // SAFETY: `pixels` holds `stride * out_h` writable bytes.
    unsafe { converter.CopyPixels(ptr::null(), stride, &mut pixels) }?;
    Ok(DecodedSizedImage {
        pixels,
        width: out_w,
        height: out_h,
        original_width: src_w,
        original_height: src_h,
    })
}

/// Decodes an image file (PNG, ICO, JPG, BMP, GIF, TIFF) by selecting its
/// largest frame by pixel area (`width * height`) and fitting it uniformly
/// centered inside a `pixel_size x pixel_size` transparent 32-bit premultiplied
/// BGRA square (matching `IconCacheService.LoadCustomPicture`).
pub fn decode_largest_frame_fitted_square_pbgra(
    path: &Path,
    pixel_size: u32,
) -> Result<DecodedImage> {
    if pixel_size == 0 {
        return Err(Error::from_hresult(E_FAIL));
    }
    let factory = create_factory()?;
    let wide = wide_null(path);
    // SAFETY: `wide` is null-terminated; loads metadata immediately so the file closes cleanly.
    let decoder = unsafe {
        factory.CreateDecoderFromFilename(
            PCWSTR(wide.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnLoad,
        )
    }?;
    // SAFETY: queries frame count on a live WIC decoder.
    let frame_count = unsafe { decoder.GetFrameCount() }?;
    if frame_count == 0 {
        return Err(Error::from_hresult(E_FAIL));
    }

    let mut best: Option<(IWICBitmapFrameDecode, u32, u32, u64)> = None;
    for index in 0..frame_count {
        // SAFETY: `index < frame_count` on a live decoder.
        let frame = unsafe { decoder.GetFrame(index) }?;
        let mut w = 0u32;
        let mut h = 0u32;
        // SAFETY: out pointers live on this stack.
        unsafe { frame.GetSize(&mut w, &mut h) }?;
        if w == 0 || h == 0 {
            continue;
        }
        let area = u64::from(w) * u64::from(h);
        if best.as_ref().is_none_or(|b| area > b.3) {
            best = Some((frame, w, h, area));
        }
    }
    let (frame, src_w, src_h, _) = best.ok_or_else(|| Error::from_hresult(E_FAIL))?;

    let scale =
        (f64::from(pixel_size) / f64::from(src_w)).min(f64::from(pixel_size) / f64::from(src_h));
    let fit_w = (f64::from(src_w) * scale)
        .round()
        .clamp(1.0, f64::from(pixel_size)) as u32;
    let fit_h = (f64::from(src_h) * scale)
        .round()
        .clamp(1.0, f64::from(pixel_size)) as u32;

    let source: IWICBitmapSource = if fit_w != src_w || fit_h != src_h {
        // SAFETY: creates a WIC scaler backed by `frame`.
        let scaler = unsafe { factory.CreateBitmapScaler() }?;
        // SAFETY: configures Fant resampling to `(fit_w, fit_h)`.
        unsafe { scaler.Initialize(&frame, fit_w, fit_h, WICBitmapInterpolationModeFant) }?;
        scaler.cast()?
    } else {
        frame.cast()?
    };

    // SAFETY: converts any WIC pixel format to 32-bit premultiplied BGRA.
    let converter = unsafe { factory.CreateFormatConverter() }?;
    // SAFETY: `source` stays alive while `converter` reads from it.
    unsafe {
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
    }

    let fit_stride = fit_w.checked_mul(4).unwrap_or(0);
    let mut fitted = vec![0u8; (fit_stride as usize).saturating_mul(fit_h as usize)];
    // SAFETY: `fitted` holds `fit_stride * fit_h` writable bytes.
    unsafe { converter.CopyPixels(ptr::null(), fit_stride, &mut fitted) }?;

    if fit_w == pixel_size && fit_h == pixel_size {
        return Ok(DecodedImage {
            pixels: fitted,
            width: pixel_size,
            height: pixel_size,
        });
    }

    let dst_stride = (pixel_size as usize) * 4;
    let mut canvas = vec![0u8; dst_stride * (pixel_size as usize)];
    let ox = ((pixel_size - fit_w) / 2) as usize;
    let oy = ((pixel_size - fit_h) / 2) as usize;
    let row_bytes = (fit_w as usize) * 4;
    for row in 0..(fit_h as usize) {
        let src_start = row * row_bytes;
        let dst_start = (oy + row) * dst_stride + ox * 4;
        canvas[dst_start..dst_start + row_bytes]
            .copy_from_slice(&fitted[src_start..src_start + row_bytes]);
    }
    Ok(DecodedImage {
        pixels: canvas,
        width: pixel_size,
        height: pixel_size,
    })
}

/// Returns the largest pixel dimension (`max(width, height)`) across all frames
/// in an image file (used to validate custom icon pictures before accepting).
pub fn max_frame_dimension(path: &Path) -> Result<u32> {
    let factory = create_factory()?;
    let wide = wide_null(path);
    // SAFETY: `wide` is null-terminated; loads metadata immediately.
    let decoder = unsafe {
        factory.CreateDecoderFromFilename(
            PCWSTR(wide.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnLoad,
        )
    }?;
    // SAFETY: queries frame count on a live WIC decoder.
    let frame_count = unsafe { decoder.GetFrameCount() }?;
    let mut largest = 0u32;
    for index in 0..frame_count {
        // SAFETY: `index < frame_count` on a live decoder.
        let frame = unsafe { decoder.GetFrame(index) }?;
        let mut w = 0u32;
        let mut h = 0u32;
        // SAFETY: out pointers live on this stack.
        unsafe { frame.GetSize(&mut w, &mut h) }?;
        largest = largest.max(w.max(h));
    }
    if largest == 0 {
        return Err(Error::from_hresult(E_FAIL));
    }
    Ok(largest)
}

/// Converts a Win32 `HICON` into a top-down 32-bit premultiplied BGRA bitmap
/// via `IWICImagingFactory::CreateBitmapFromHICON`.
pub fn decode_hicon_pbgra(hicon: HICON) -> Result<DecodedImage> {
    if hicon.is_invalid() {
        return Err(Error::from_hresult(E_FAIL));
    }
    let factory = create_factory()?;
    // SAFETY: `hicon` is a valid Win32 icon handle; WIC copies its pixels immediately.
    let bitmap = unsafe { factory.CreateBitmapFromHICON(hicon) }?;
    let mut width = 0u32;
    let mut height = 0u32;
    // SAFETY: out pointers live on this stack.
    unsafe { bitmap.GetSize(&mut width, &mut height) }?;
    if width == 0 || height == 0 {
        return Err(Error::from_hresult(E_FAIL));
    }
    let source: IWICBitmapSource = bitmap.cast()?;
    // SAFETY: creates a WIC format converter to 32-bit premultiplied BGRA.
    let converter = unsafe { factory.CreateFormatConverter() }?;
    // SAFETY: `source` stays alive while `converter` reads from it.
    unsafe {
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
    }
    let stride = width.checked_mul(4).unwrap_or(0);
    let mut pixels = vec![0u8; (stride as usize).saturating_mul(height as usize)];
    // SAFETY: `pixels` holds `stride * height` writable bytes.
    unsafe { converter.CopyPixels(ptr::null(), stride, &mut pixels) }?;
    Ok(DecodedImage {
        pixels,
        width,
        height,
    })
}

/// Encodes a top-down 32-bit premultiplied BGRA buffer to a PNG file at `path`.
pub fn encode_png_pbgra(path: &Path, pixels: &[u8], width: u32, height: u32) -> Result<()> {
    let factory = create_factory()?;
    // SAFETY: creates a file-backed WIC stream for writing.
    let stream = unsafe { factory.CreateStream() }?;
    let wide = wide_null(path);
    // SAFETY: `wide` is null-terminated; opens/truncates for writing.
    unsafe { stream.InitializeFromFilename(PCWSTR(wide.as_ptr()), GENERIC_WRITE.0) }?;

    // SAFETY: creates the standard PNG encoder.
    let encoder = unsafe { factory.CreateEncoder(&GUID_ContainerFormatPng, ptr::null()) }?;
    // SAFETY: binds encoder to the file stream.
    unsafe { encoder.Initialize(&stream, WICBitmapEncoderNoCache) }?;

    let mut frame: Option<IWICBitmapFrameEncode> = None;
    let mut props: Option<IPropertyBag2> = None;
    // SAFETY: out pointers live on this stack.
    unsafe { encoder.CreateNewFrame(&mut frame, &mut props) }?;
    let frame = frame.ok_or_else(windows::core::Error::from_thread)?;

    // WIC's PNG encoder only writes straight-alpha formats (32bppBGRA);
    // un-premultiply so semi-transparent pixels round-trip without darkening.
    let straight = unpremultiply_bgra(pixels);

    // SAFETY: configures frame dimensions and straight BGRA input format.
    unsafe {
        frame.Initialize(props.as_ref())?;
        frame.SetSize(width, height)?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt)?;
        let stride = width * 4;
        frame.WritePixels(height, stride, &straight)?;
        frame.Commit()?;
        encoder.Commit()?;
    }
    Ok(())
}

/// Converts top-down premultiplied BGRA pixels into straight BGRA for PNG encoding.
fn unpremultiply_bgra(pixels: &[u8]) -> Vec<u8> {
    let mut out = pixels.to_vec();
    for px in out.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a == 255 {
            continue;
        }
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else {
            let half = a / 2;
            px[0] = ((u32::from(px[0]) * 255 + half) / a).min(255) as u8;
            px[1] = ((u32::from(px[1]) * 255 + half) / a).min(255) as u8;
            px[2] = ((u32::from(px[2]) * 255 + half) / a).min(255) as u8;
        }
    }
    out
}

/// Converts top-down straight BGRA pixels in place to premultiplied BGRA.
pub fn premultiply_bgra_in_place(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = u16::from(px[3]);
        if a == 255 {
            continue;
        }
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else {
            px[0] = ((u16::from(px[0]) * a + 127) / 255) as u8;
            px[1] = ((u16::from(px[1]) * a + 127) / 255) as u8;
            px[2] = ((u16::from(px[2]) * a + 127) / 255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::ComApartment;

    #[test]
    fn png_encode_decode_round_trip_and_scale() {
        let _com = ComApartment::init_apartment().expect("init STA");
        let w = 16u32;
        let h = 16u32;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for px in pixels.as_chunks_mut::<4>().0 {
            // Premultiplied semi-transparent blue: B=128, G=64, R=32, A=128.
            px[0] = 128;
            px[1] = 64;
            px[2] = 32;
            px[3] = 128;
        }

        let path = std::env::temp_dir().join(format!("gf-wic-test-{}.png", std::process::id()));
        encode_png_pbgra(&path, &pixels, w, h).expect("encode PNG");

        let decoded = decode_image_pbgra(&path, None).expect("decode PNG");
        assert_eq!((decoded.width, decoded.height), (w, h));
        let first = &decoded.pixels[0..4];
        assert_eq!(first[3], 128);
        assert!(i32::from(first[0]).abs_diff(128) <= 2);
        assert!(i32::from(first[1]).abs_diff(64) <= 2);
        assert!(i32::from(first[2]).abs_diff(32) <= 2);

        let scaled = decode_image_pbgra(&path, Some(8)).expect("decode scaled PNG");
        assert_eq!((scaled.width, scaled.height), (8, 8));

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn custom_picture_fits_non_square_image_centered_in_square() {
        let _com = ComApartment::init_apartment().expect("init STA");
        // Wide 32 x 16 solid white PNG should fit into 64 x 64 as 64 x 32 centered vertically.
        let pixels = vec![255u8; 32 * 16 * 4];
        let path = std::env::temp_dir().join(format!("gf-wic-fit-test-{}.png", std::process::id()));
        encode_png_pbgra(&path, &pixels, 32, 16).expect("encode wide PNG");

        assert_eq!(max_frame_dimension(&path).expect("max dim"), 32);
        let fitted = decode_largest_frame_fitted_square_pbgra(&path, 64).expect("fitted square");
        assert_eq!((fitted.width, fitted.height), (64, 64));
        // Top margin (row 0) and bottom margin (row 63) are transparent.
        assert_eq!(fitted.pixels[3], 0);
        assert_eq!(fitted.pixels[(63 * 64) * 4 + 3], 0);
        // Middle row (row 32) is opaque white.
        assert_eq!(fitted.pixels[(32 * 64 + 32) * 4 + 3], 255);

        let _ = std::fs::remove_file(&path);
    }
}
