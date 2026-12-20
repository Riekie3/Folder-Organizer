//! Wallpaper backdrop sampling for desktop folder tiles.
//!
//! Ports `App/Services/WallpaperService.cs`: reads the monitor's wallpaper via
//! `IDesktopWallpaper`, decodes it once at up to 640 px wide with WIC (cached
//! by path + modification time until `release_cache`), maps each tile's plate
//! rectangle with `WallpaperMapping`, blurs it with `FrostFilter`, and
//! measures the label region's luminance with `BackdropAnalyzer`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use gf_core::glass::{
    BackdropAnalyzer, FrostFilter, FrostSettings, FrostedImage, ImageRegion, WallpaperFit,
    WallpaperMapping,
};
use gf_core::layout::RectInt;
use gf_core::log::DiagnosticService;
use gf_ui::graphics::Color;
use gf_win::shell::wallpaper::{self, WallpaperInfo};
use gf_win::wic;

/// Maximum decoded wallpaper width in pixels, matching
/// `WallpaperService.DecodeWidth = 640`.
pub const DECODE_WIDTH: u32 = 640;

/// Win32 timer identifier on the hidden message window for coalescing bursts of
/// display / wallpaper change notifications before refreshing tile backdrops.
pub const BACKDROP_REFRESH_TIMER_ID: usize = 0x4746_0203;

/// Delay matching `PocController._backdropTimer` (`600 ms`).
pub const BACKDROP_REFRESH_DELAY_MS: u32 = 600;

/// What fills a desktop folder tile's hover / open plate behind its cyan glass
/// veil: a blurred wallpaper slice or a flat desktop background colour.
#[derive(Clone, Debug, PartialEq)]
pub enum TilePlateBackdrop {
    Frosted(FrostedImage),
    Solid(Color),
}

/// What lies behind a desktop folder: the plate backdrop and the relative
/// luminance (`0.0..=1.0`, or `f64::NAN` when unknown) under its label.
#[derive(Clone, Debug, PartialEq)]
pub struct TileBackdrop {
    pub plate: Option<TilePlateBackdrop>,
    pub label_luminance: f64,
}

impl TileBackdrop {
    pub const fn unknown() -> Self {
        Self {
            plate: None,
            label_luminance: f64::NAN,
        }
    }
}

struct DecodedWallpaper {
    path: PathBuf,
    write_time: SystemTime,
    pixels: Vec<u8>,
    width: i32,
    height: i32,
    original_width: i32,
    original_height: i32,
}

/// Caches the decoded wallpaper and samples frosted backdrops + label
/// luminance for desktop folder tiles.
pub struct WallpaperService {
    decoded: Option<DecodedWallpaper>,
    log: Arc<DiagnosticService>,
}

impl WallpaperService {
    pub fn new(log: Arc<DiagnosticService>) -> Self {
        Self { decoded: None, log }
    }

    /// Looks up the plate and label backdrop for a folder whose plate and label
    /// cover these physical screen rectangles.
    pub fn measure(&mut self, plate: RectInt, label: RectInt) -> TileBackdrop {
        let start = Instant::now();
        let Some(info) =
            wallpaper::try_read(plate.left + plate.width / 2, plate.top + plate.height / 2)
        else {
            return TileBackdrop::unknown();
        };
        let virtual_screen = wallpaper::virtual_screen_rect();
        self.measure_with_info(&info, virtual_screen, plate, label, start)
    }

    /// Core implementation separated so tests can supply a deterministic
    /// [`WallpaperInfo`] and virtual screen without touching the live shell.
    pub fn measure_with_info(
        &mut self,
        info: &WallpaperInfo,
        virtual_screen: RectInt,
        plate: RectInt,
        label: RectInt,
        start: Instant,
    ) -> TileBackdrop {
        let background = color_from_colorref(info.background_color);
        let flat = TileBackdrop {
            plate: Some(TilePlateBackdrop::Solid(background)),
            label_luminance: BackdropAnalyzer::relative_luminance(
                f64::from(background.r),
                f64::from(background.g),
                f64::from(background.b),
            ),
        };

        let Some(image) = self.load(info.image_path.as_deref()) else {
            return flat;
        };

        let fit = wallpaper_fit_from_i32(info.position);
        let Some(region) = WallpaperMapping::source_region(
            fit,
            image.original_width,
            image.original_height,
            info.monitor,
            virtual_screen,
            plate,
        ) else {
            return flat;
        };
        if region.partial {
            return flat;
        }

        let scale = f64::from(image.width) / f64::from(image.original_width);
        let backdrop = Self::from_picture(
            &image.pixels,
            image.width,
            image.height,
            region.scale(scale),
            plate,
            label,
        );
        self.log.log_debug(&format!(
            "Wallpaper under folder at {}: {:?}, label luminance {:.2}, {:.1} ms",
            plate,
            fit,
            backdrop.label_luminance,
            start.elapsed().as_secs_f64() * 1000.0
        ));
        backdrop
    }

    /// Drops the decoded wallpaper buffer; it will be re-decoded on the next
    /// [`WallpaperService::measure`].
    #[allow(dead_code)] // Called on Phase 8 memory trim.
    pub fn release_cache(&mut self) {
        self.decoded = None;
    }

    /// Builds a folder's backdrop from a top-down 32-bit BGRA picture:
    /// `region` is in the picture's pixels and lies under `plate`; `label` is
    /// inside `plate`.
    pub fn from_picture(
        pixels: &[u8],
        width: i32,
        height: i32,
        region: ImageRegion,
        plate: RectInt,
        label: RectInt,
    ) -> TileBackdrop {
        if width <= 0 || height <= 0 || plate.width <= 0 || plate.height <= 0 {
            return TileBackdrop::unknown();
        }
        let frost = frost_region(pixels, width, height, region);
        let sx = f64::from(frost.width()) / f64::from(plate.width);
        let sy = f64::from(frost.height()) / f64::from(plate.height);
        let light = BackdropAnalyzer::measure(
            &frost,
            (f64::from(label.left - plate.left) * sx).floor() as i32,
            (f64::from(label.top - plate.top) * sy).floor() as i32,
            (f64::from(label.width) * sx).ceil() as i32,
            (f64::from(label.height) * sy).ceil() as i32,
        );
        TileBackdrop {
            plate: Some(TilePlateBackdrop::Frosted(frost)),
            label_luminance: light.mean,
        }
    }

    fn load(&mut self, path: Option<&str>) -> Option<&DecodedWallpaper> {
        let resolved: PathBuf = match path {
            Some(p) if !p.is_empty() && Path::new(p).exists() => PathBuf::from(p),
            _ => {
                let transcoded = wallpaper::transcoded_wallpaper_path()?;
                if !transcoded.exists() {
                    return None;
                }
                transcoded
            }
        };

        let write_time = std::fs::metadata(&resolved)
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);

        if let Some(ref cached) = self.decoded
            && cached.path == resolved
            && cached.write_time == write_time
        {
            return self.decoded.as_ref();
        }

        let decoded = match wic::decode_image_bgra_max_width(&resolved, DECODE_WIDTH) {
            Ok(img) => img,
            Err(error) => {
                self.log.log_warn(
                    &format!("Wallpaper could not be read for a folder backdrop: {error}"),
                    None,
                );
                return None;
            }
        };

        self.decoded = Some(DecodedWallpaper {
            path: resolved,
            write_time,
            pixels: decoded.pixels,
            width: decoded.width as i32,
            height: decoded.height as i32,
            original_width: decoded.original_width as i32,
            original_height: decoded.original_height as i32,
        });
        self.decoded.as_ref()
    }
}

fn frost_region(pixels: &[u8], width: i32, height: i32, region: ImageRegion) -> FrostedImage {
    let x0 = (region.x.floor() as i32).clamp(0, width - 1);
    let y0 = (region.y.floor() as i32).clamp(0, height - 1);
    let w = (region.width.ceil() as i32).clamp(1, width - x0);
    let h = (region.height.ceil() as i32).clamp(1, height - y0);

    let row_bytes = (w as usize) * 4;
    let src_stride = (width as usize) * 4;
    let mut crop = vec![0u8; row_bytes * (h as usize)];
    for row in 0..(h as usize) {
        let src_start = ((y0 as usize) + row) * src_stride + (x0 as usize) * 4;
        let dst_start = row * row_bytes;
        crop[dst_start..dst_start + row_bytes]
            .copy_from_slice(&pixels[src_start..src_start + row_bytes]);
    }

    let settings = FrostSettings::new(1, (w / 12).max(1), 3, 1.15);
    FrostFilter::apply(&crop, w, h, w * 4, settings)
}

fn color_from_colorref(color_ref: u32) -> Color {
    Color::from_rgb8(
        (color_ref & 0xFF) as u8,
        ((color_ref >> 8) & 0xFF) as u8,
        ((color_ref >> 16) & 0xFF) as u8,
    )
}

fn wallpaper_fit_from_i32(position: i32) -> WallpaperFit {
    match position {
        0 => WallpaperFit::Center,
        1 => WallpaperFit::Tile,
        2 => WallpaperFit::Stretch,
        3 => WallpaperFit::Fit,
        4 => WallpaperFit::Fill,
        5 => WallpaperFit::Span,
        _ => WallpaperFit::Fill,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gf_core::log::TimestampClock;
    use gf_win::com::ComApartment;

    struct FixedClock;
    impl TimestampClock for FixedClock {
        fn timestamp(&self) -> String {
            "2026-01-01 00:00:00.000".to_owned()
        }
    }

    #[test]
    fn from_picture_frosts_slice_and_measures_dark_vs_bright_label_luminance() {
        let w = 64;
        let h = 64;
        // Top half bright white, bottom half dark navy (BGRA).
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                if y < h / 2 {
                    pixels[idx] = 240;
                    pixels[idx + 1] = 240;
                    pixels[idx + 2] = 240;
                    pixels[idx + 3] = 255;
                } else {
                    pixels[idx] = 40;
                    pixels[idx + 1] = 15;
                    pixels[idx + 2] = 10;
                    pixels[idx + 3] = 255;
                }
            }
        }

        let plate = RectInt::new(100, 100, 128, 128);
        let top_label = RectInt::new(100, 100, 128, 32);
        let bottom_label = RectInt::new(100, 196, 128, 32);
        let region = ImageRegion::new(0.0, 0.0, 64.0, 64.0);

        let bright = WallpaperService::from_picture(&pixels, w, h, region, plate, top_label);
        let dark = WallpaperService::from_picture(&pixels, w, h, region, plate, bottom_label);

        assert!(matches!(bright.plate, Some(TilePlateBackdrop::Frosted(_))));
        assert!(
            bright.label_luminance > 0.7,
            "got {}",
            bright.label_luminance
        );
        assert!(dark.label_luminance < 0.08, "got {}", dark.label_luminance);
    }

    #[test]
    fn wallpaper_service_decodes_at_max_640_width_caches_and_releases() {
        let _com = ComApartment::init_apartment().expect("STA COM");
        let dir = std::env::temp_dir().join(format!(
            "gf-wall-svc-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let img_path = dir.join("wall.png");
        // Write a 960 x 540 bright cyan-ish PNG so WIC must downscale to 640 x 360.
        let src_w = 960u32;
        let src_h = 540u32;
        let mut pixels = vec![0u8; (src_w * src_h * 4) as usize];
        for px in pixels.as_chunks_mut::<4>().0 {
            px[0] = 220;
            px[1] = 200;
            px[2] = 180;
            px[3] = 255;
        }
        wic::encode_png_pbgra(&img_path, &pixels, src_w, src_h).expect("write wall png");

        let log = Arc::new(DiagnosticService::new(&dir, FixedClock));
        let mut service = WallpaperService::new(log);
        let info = WallpaperInfo {
            image_path: Some(img_path.to_string_lossy().into_owned()),
            position: WallpaperFit::Fill as i32,
            background_color: 0x00102030,
            monitor: RectInt::new(0, 0, 1920, 1080),
        };
        let plate = RectInt::new(200, 200, 120, 100);
        let label = RectInt::new(210, 270, 100, 20);

        let backdrop = service.measure_with_info(&info, info.monitor, plate, label, Instant::now());
        assert!(matches!(
            backdrop.plate,
            Some(TilePlateBackdrop::Frosted(_))
        ));
        assert!(backdrop.label_luminance > 0.5);
        let cached = service.decoded.as_ref().expect("wallpaper cached");
        assert_eq!(cached.width, 640);
        assert_eq!(cached.height, 360);
        assert_eq!((cached.original_width, cached.original_height), (960, 540));

        service.release_cache();
        assert!(service.decoded.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
