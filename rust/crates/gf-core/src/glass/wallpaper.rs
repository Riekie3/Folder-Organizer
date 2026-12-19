//! Port of `Glass/WallpaperMapping.cs`.
//!
//! Works out which part of the wallpaper image lies under a screen rectangle.

use crate::layout::RectInt;

/// How Windows lays the wallpaper on a monitor. Values match the shell's
/// `DESKTOP_WALLPAPER_POSITION`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum WallpaperFit {
    Center = 0,
    Tile = 1,
    Stretch = 2,
    Fit = 3,
    Fill = 4,
    Span = 5,
}

/// A rectangle in wallpaper image pixels. `partial` means part of the target
/// is over the plain background.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ImageRegion {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub partial: bool,
}

impl ImageRegion {
    /// A region entirely over the picture (C#'s optional `Partial = false`).
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
            partial: false,
        }
    }

    pub const fn with_partial(self, partial: bool) -> Self {
        Self { partial, ..self }
    }

    pub fn scale(&self, factor: f64) -> Self {
        Self {
            x: self.x * factor,
            y: self.y * factor,
            width: self.width * factor,
            height: self.height * factor,
            partial: self.partial,
        }
    }
}

/// Desktop folders sit directly on the wallpaper, so this gives their glass
/// and label contrast without capturing the screen.
pub struct WallpaperMapping;

impl WallpaperMapping {
    /// Where the whole image is drawn, in screen pixels.
    pub fn placement(
        fit: WallpaperFit,
        image_width: i32,
        image_height: i32,
        monitor: RectInt,
        virtual_screen: RectInt,
    ) -> (f64, f64, f64, f64) {
        let frame = if fit == WallpaperFit::Span {
            virtual_screen
        } else {
            monitor
        };
        let scale = match fit {
            WallpaperFit::Fill | WallpaperFit::Span => (frame.width as f64 / image_width as f64)
                .max(frame.height as f64 / image_height as f64),
            WallpaperFit::Fit => (frame.width as f64 / image_width as f64)
                .min(frame.height as f64 / image_height as f64),
            _ => 1.0,
        };

        if fit == WallpaperFit::Stretch {
            return (
                frame.left as f64,
                frame.top as f64,
                frame.width as f64,
                frame.height as f64,
            );
        }
        if fit == WallpaperFit::Tile {
            return (
                frame.left as f64,
                frame.top as f64,
                image_width as f64,
                image_height as f64,
            );
        }

        let w = image_width as f64 * scale;
        let h = image_height as f64 * scale;
        (
            frame.left as f64 + (frame.width as f64 - w) / 2.0,
            frame.top as f64 + (frame.height as f64 - h) / 2.0,
            w,
            h,
        )
    }

    /// The image region under `target`, or `None` when the target is entirely
    /// over the plain background colour that Center and Fit leave around the
    /// picture.
    pub fn source_region(
        fit: WallpaperFit,
        image_width: i32,
        image_height: i32,
        monitor: RectInt,
        virtual_screen: RectInt,
        target: RectInt,
    ) -> Option<ImageRegion> {
        if image_width <= 0 || image_height <= 0 || target.width <= 0 || target.height <= 0 {
            return None;
        }

        let (px, py, pw, ph) =
            Self::placement(fit, image_width, image_height, monitor, virtual_screen);
        let sx = image_width as f64 / pw;
        let sy = image_height as f64 / ph;
        let mut x = (target.left as f64 - px) * sx;
        let mut y = (target.top as f64 - py) * sy;
        let w = target.width as f64 * sx;
        let h = target.height as f64 * sy;

        if fit == WallpaperFit::Tile {
            // Start in the tile the target begins in. A target crossing a tile
            // edge reads a little past it.
            let iw = image_width as f64;
            let ih = image_height as f64;
            x = ((x % iw) + iw) % iw;
            y = ((y % ih) + ih) % ih;
            return Some(ImageRegion::new(x, y, w, h));
        }

        // Keep only the part over the picture.
        let left = 0.0_f64.max(x);
        let top = 0.0_f64.max(y);
        let right = (image_width as f64).min(x + w);
        let bottom = (image_height as f64).min(y + h);
        if right - left < 1.0 || bottom - top < 1.0 {
            return None;
        }
        let partial =
            left > x + 0.5 || top > y + 0.5 || right < x + w - 0.5 || bottom < y + h - 0.5;
        Some(ImageRegion {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
            partial,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ----- WallpaperMappingTests -----

    const MONITOR: RectInt = RectInt::new(0, 0, 1920, 1080);

    fn assert_close(actual: f64, expected: f64, decimals: i32) {
        let tolerance = 0.5 * 10f64.powi(-decimals);
        assert!(
            (actual - expected).abs() <= tolerance,
            "expected {expected} within {tolerance}, got {actual}"
        );
    }

    #[test]
    fn fill_crops_the_overhanging_sides() {
        // A 4:3 picture filling a 16:9 screen is scaled to 1920 x 1440, with
        // 180 px cut off top and bottom.
        let region = WallpaperMapping::source_region(
            WallpaperFit::Fill,
            1600,
            1200,
            MONITOR,
            MONITOR,
            RectInt::new(0, 0, 192, 108),
        )
        .unwrap();

        assert_close(region.x, 0.0, 3);
        assert_close(region.y, 150.0, 3);
        assert_close(region.width, 160.0, 3);
        assert_close(region.height, 90.0, 3);
        assert!(!region.partial);
    }

    #[test]
    fn stretch_maps_each_axis_on_its_own() {
        let region = WallpaperMapping::source_region(
            WallpaperFit::Stretch,
            960,
            1080,
            MONITOR,
            MONITOR,
            RectInt::new(960, 540, 480, 270),
        )
        .unwrap();
        assert_eq!(region, ImageRegion::new(480.0, 540.0, 240.0, 270.0));
    }

    #[test]
    fn fit_leaves_bars_of_background_colour() {
        // A square picture fitted to 16:9 is 1080 wide, centred, leaving 420 px
        // bars at each side.
        assert!(
            WallpaperMapping::source_region(
                WallpaperFit::Fit,
                1000,
                1000,
                MONITOR,
                MONITOR,
                RectInt::new(0, 0, 400, 400),
            )
            .is_none()
        );

        let straddling = WallpaperMapping::source_region(
            WallpaperFit::Fit,
            1080,
            1080,
            MONITOR,
            MONITOR,
            RectInt::new(400, 0, 40, 40),
        )
        .unwrap();
        assert!(straddling.partial);
        assert_close(straddling.x, 0.0, 3);
        assert_close(straddling.width, 20.0, 3);
    }

    #[test]
    fn center_uses_the_picture_at_its_own_size() {
        let region = WallpaperMapping::source_region(
            WallpaperFit::Center,
            3840,
            2160,
            MONITOR,
            MONITOR,
            RectInt::new(0, 0, 100, 100),
        )
        .unwrap();
        assert_eq!(region, ImageRegion::new(960.0, 540.0, 100.0, 100.0));
    }

    #[test]
    fn tile_repeats_from_the_monitor_corner() {
        let region = WallpaperMapping::source_region(
            WallpaperFit::Tile,
            256,
            256,
            MONITOR,
            MONITOR,
            RectInt::new(300, 600, 50, 50),
        )
        .unwrap();
        assert_eq!(region, ImageRegion::new(44.0, 88.0, 50.0, 50.0));
    }

    #[test]
    fn span_uses_the_whole_desktop_across_monitors() {
        let left = RectInt::new(-1920, 0, 1920, 1080);
        let all = RectInt::new(-1920, 0, 3840, 1080);

        let region = WallpaperMapping::source_region(
            WallpaperFit::Span,
            3840,
            1080,
            left,
            all,
            RectInt::new(-1920, 0, 100, 100),
        )
        .unwrap();
        assert_eq!(region, ImageRegion::new(0.0, 0.0, 100.0, 100.0));
    }

    #[test]
    fn scale_follows_a_downsized_decode() {
        let region = ImageRegion::new(100.0, 50.0, 40.0, 20.0)
            .with_partial(true)
            .scale(0.25);
        assert_eq!(
            region,
            ImageRegion {
                x: 25.0,
                y: 12.5,
                width: 10.0,
                height: 5.0,
                partial: true,
            }
        );
    }

    // ----- Extras -----

    #[test]
    fn placement_reports_the_drawn_picture_rectangle() {
        assert_eq!(
            WallpaperMapping::placement(WallpaperFit::Fill, 1600, 1200, MONITOR, MONITOR),
            (0.0, -180.0, 1920.0, 1440.0)
        );
        assert_eq!(
            WallpaperMapping::placement(WallpaperFit::Center, 3840, 2160, MONITOR, MONITOR),
            (-960.0, -540.0, 3840.0, 2160.0)
        );
        assert_eq!(
            WallpaperMapping::placement(WallpaperFit::Tile, 256, 256, MONITOR, MONITOR),
            (0.0, 0.0, 256.0, 256.0)
        );
        assert_eq!(
            WallpaperMapping::placement(WallpaperFit::Stretch, 960, 1080, MONITOR, MONITOR),
            (0.0, 0.0, 1920.0, 1080.0)
        );
        // Fit is centred within the monitor.
        assert_eq!(
            WallpaperMapping::placement(WallpaperFit::Fit, 1000, 1000, MONITOR, MONITOR),
            (420.0, 0.0, 1080.0, 1080.0)
        );
    }

    #[test]
    fn source_region_rejects_empty_images_and_targets() {
        let target = RectInt::new(0, 0, 10, 10);
        assert!(
            WallpaperMapping::source_region(WallpaperFit::Fill, 0, 100, MONITOR, MONITOR, target)
                .is_none()
        );
        assert!(
            WallpaperMapping::source_region(WallpaperFit::Fill, 100, -1, MONITOR, MONITOR, target)
                .is_none()
        );
        assert!(
            WallpaperMapping::source_region(
                WallpaperFit::Fill,
                100,
                100,
                MONITOR,
                MONITOR,
                RectInt::new(0, 0, 0, 10)
            )
            .is_none()
        );
        assert!(
            WallpaperMapping::source_region(
                WallpaperFit::Fill,
                100,
                100,
                MONITOR,
                MONITOR,
                RectInt::new(0, 0, 10, -5)
            )
            .is_none()
        );
    }

    #[test]
    fn tile_region_wraps_negative_targets_into_the_picture() {
        // A monitor placed left of the primary corner can give negative offsets.
        let region = WallpaperMapping::source_region(
            WallpaperFit::Tile,
            256,
            256,
            MONITOR,
            MONITOR,
            RectInt::new(-1, -1, 10, 10),
        )
        .unwrap();
        assert_eq!(region, ImageRegion::new(255.0, 255.0, 10.0, 10.0));
    }

    #[test]
    fn target_inside_the_picture_is_not_partial() {
        let region = WallpaperMapping::source_region(
            WallpaperFit::Fill,
            1600,
            1200,
            MONITOR,
            MONITOR,
            RectInt::new(100, 300, 200, 100),
        )
        .unwrap();
        assert!(!region.partial);
        assert_close(region.x, 250.0 / 3.0, 3);
        assert_close(region.width, 500.0 / 3.0, 3);
    }
}
