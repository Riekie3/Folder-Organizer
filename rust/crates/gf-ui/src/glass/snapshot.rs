//! Frosted screen backdrop capture, ported from `App/Services/BackdropSnapshot.cs`.
//!
//! Captures an area of the screen once before a glass window appears, filters
//! it on the CPU with [`FrostFilter`], and keeps only the shrunken, blurred
//! image (plus an optional half-size unblurred copy for live blur-slider
//! updates). Nothing is ever written to disk.

use std::time::Instant;

use gf_core::glass::{BackdropAnalyzer, FrostFilter, FrostSettings, FrostedImage, GlassTint};
use gf_core::layout::RectInt;
use gf_win::capture;

/// A frosted snapshot of part of the screen, aligned to [`Self::screen_area`].
#[derive(Clone, Debug)]
pub struct BackdropSnapshot {
    frost: FrostedImage,
    source: Option<FrostedImage>,
    dpi_scale: f64,
    blur_radius: i32,
    screen_area: RectInt,
    elapsed_ms: f64,
}

impl BackdropSnapshot {
    /// False under Windows high contrast or when Windows transparency effects
    /// are disabled. Glass cards fall back to the solid panel and take no
    /// capture in those cases.
    pub fn is_glass_allowed() -> bool {
        !capture::is_high_contrast() && capture::is_transparency_enabled()
    }

    /// Captures and frosts `area` (physical screen pixels). Returns `None` if
    /// capture fails or produces a blank/black image (e.g. lock screen, UAC,
    /// headless runner).
    ///
    /// When `allow_reblur` is true, a half-scale unblurred copy is kept in
    /// memory so [`Self::with_blur`] can re-filter without capturing again.
    pub fn capture(
        area: RectInt,
        dpi_scale: f64,
        blur_radius: i32,
        allow_reblur: bool,
    ) -> Option<Self> {
        let start = Instant::now();
        let settings = FrostSettings::for_scale_with_blur(dpi_scale, blur_radius);

        let (frost, source) = if allow_reblur {
            let first = FrostSettings::new((settings.downsample / 2).max(1), 0, 0, 1.0);
            let source = capture::try_read_screen(area, |pixels, w, h, stride| {
                FrostFilter::apply(pixels, w, h, stride, first)
            })?;
            let frost = reblur(&source, blur_radius, dpi_scale);
            (frost, Some(source))
        } else {
            let frost = capture::try_read_screen(area, |pixels, w, h, stride| {
                FrostFilter::apply(pixels, w, h, stride, settings)
            })?;
            (frost, None)
        };

        if frost.is_blank() {
            return None;
        }

        Some(Self {
            frost,
            source,
            dpi_scale,
            blur_radius,
            screen_area: area,
            elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        })
    }

    /// Builds a snapshot from an in-memory BGRA image instead of capturing the
    /// screen, as if the image covered `area`. Used by tests and synthetic
    /// sample rendering.
    pub fn from_pixels(
        bgra: &[u8],
        width: i32,
        height: i32,
        area: RectInt,
        dpi_scale: f64,
        blur_radius: i32,
        allow_reblur: bool,
    ) -> Self {
        let settings = FrostSettings::for_scale_with_blur(dpi_scale, blur_radius);
        let (frost, source) = if allow_reblur {
            let first = FrostSettings::new((settings.downsample / 2).max(1), 0, 0, 1.0);
            let source = FrostFilter::apply(bgra, width, height, width * 4, first);
            let frost = reblur(&source, blur_radius, dpi_scale);
            (frost, Some(source))
        } else {
            let frost = FrostFilter::apply(bgra, width, height, width * 4, settings);
            (frost, None)
        };

        Self {
            frost,
            source,
            dpi_scale,
            blur_radius,
            screen_area: area,
            elapsed_ms: 0.0,
        }
    }

    /// Re-blurs this snapshot with a new `blur_radius`, or `None` if it was
    /// created with `allow_reblur = false`.
    pub fn with_blur(&self, blur_radius: i32) -> Option<Self> {
        let source = self.source.as_ref()?;
        let start = Instant::now();
        let frost = reblur(source, blur_radius, self.dpi_scale);
        Some(Self {
            frost,
            source: Some(source.clone()),
            dpi_scale: self.dpi_scale,
            blur_radius,
            screen_area: self.screen_area,
            elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        })
    }

    /// Picks the adaptive tint for a card whose physical screen rectangle is
    /// `card_on_screen`. `light` selects the light theme's milky panel.
    pub fn tint_for(&self, card_on_screen: RectInt, strength: f64, light: bool) -> GlassTint {
        let sx = f64::from(self.frost.width()) / f64::from(self.screen_area.width.max(1));
        let sy = f64::from(self.frost.height()) / f64::from(self.screen_area.height.max(1));
        let measured = BackdropAnalyzer::measure(
            &self.frost,
            (f64::from(card_on_screen.left - self.screen_area.left) * sx) as i32,
            (f64::from(card_on_screen.top - self.screen_area.top) * sy) as i32,
            (f64::from(card_on_screen.width) * sx).ceil() as i32,
            (f64::from(card_on_screen.height) * sy).ceil() as i32,
        );
        if light {
            GlassTint::for_light_panel(measured, strength)
        } else {
            GlassTint::for_backdrop(measured, strength)
        }
    }

    /// The frosted premultiplied-BGRA image.
    pub fn image(&self) -> &FrostedImage {
        &self.frost
    }

    /// The box-blur radius used to produce [`Self::image`].
    pub fn blur_radius(&self) -> i32 {
        self.blur_radius
    }

    /// The screen region covered by this snapshot, in physical pixels.
    pub fn screen_area(&self) -> RectInt {
        self.screen_area
    }

    /// Time taken by capture and filtering, in milliseconds.
    pub fn elapsed_ms(&self) -> f64 {
        self.elapsed_ms
    }
}

fn reblur(source: &FrostedImage, blur_radius: i32, dpi_scale: f64) -> FrostedImage {
    let mut settings = FrostSettings::for_scale_with_blur(dpi_scale, blur_radius);
    settings.downsample = 2;
    FrostFilter::apply(
        source.pixels(),
        source.width(),
        source.height(),
        source.stride(),
        settings,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient_bgra(width: i32, height: i32) -> Vec<u8> {
        let mut buf = vec![0u8; (width * height * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                let offset = ((y * width + x) * 4) as usize;
                let bright = x >= width / 2;
                buf[offset] = if bright { 240 } else { 30 };
                buf[offset + 1] = if bright { 235 } else { 25 };
                buf[offset + 2] = if bright { 230 } else { 20 };
                buf[offset + 3] = 255;
            }
        }
        buf
    }

    #[test]
    fn from_pixels_and_with_blur_match_two_step_reblur() {
        let w = 240;
        let h = 160;
        let pixels = gradient_bgra(w, h);
        let area = RectInt::new(0, 0, w, h);

        let no_reblur = BackdropSnapshot::from_pixels(
            &pixels,
            w,
            h,
            area,
            1.0,
            FrostSettings::DEFAULT_BLUR_RADIUS,
            false,
        );
        assert!(no_reblur.with_blur(6).is_none());
        assert_eq!(no_reblur.blur_radius(), FrostSettings::DEFAULT_BLUR_RADIUS);
        assert_eq!(no_reblur.screen_area(), area);

        let reblurrable = BackdropSnapshot::from_pixels(
            &pixels,
            w,
            h,
            area,
            1.0,
            FrostSettings::DEFAULT_BLUR_RADIUS,
            true,
        );
        assert_eq!(reblurrable.image().width(), no_reblur.image().width());
        assert_eq!(reblurrable.image().height(), no_reblur.image().height());

        let sharper = reblurrable.with_blur(0).expect("reblur enabled");
        let blurrier = reblurrable.with_blur(6).expect("reblur enabled");
        assert_eq!(sharper.blur_radius(), 0);
        assert_eq!(blurrier.blur_radius(), 6);
        assert_ne!(sharper.image().pixels(), blurrier.image().pixels());
    }

    #[test]
    fn tint_for_samples_the_card_region_and_adapts_to_brightness() {
        let w = 240;
        let h = 160;
        let pixels = gradient_bgra(w, h);
        let area = RectInt::new(100, 50, w, h);
        let snap = BackdropSnapshot::from_pixels(
            &pixels,
            w,
            h,
            area,
            1.0,
            FrostSettings::DEFAULT_BLUR_RADIUS,
            false,
        );

        let dark_card = RectInt::new(110, 60, 80, 120);
        let bright_card = RectInt::new(250, 60, 80, 120);

        let dark_tint = snap.tint_for(dark_card, 1.0, false);
        let bright_tint = snap.tint_for(bright_card, 1.0, false);
        assert!(
            bright_tint.scrim.a > dark_tint.scrim.a,
            "bright backdrop needs a stronger dark scrim for white text ({:?} vs {:?})",
            bright_tint.scrim,
            dark_tint.scrim
        );

        let light_panel = snap.tint_for(dark_card, 1.0, true);
        assert!(
            light_panel.scrim.r > 200 && light_panel.scrim.g > 200 && light_panel.scrim.b > 200,
            "light panel uses a white scrim, got {:?}",
            light_panel.scrim
        );
    }

    #[test]
    fn live_capture_1080p_area_succeeds_or_skips_if_blank() {
        let area = RectInt::new(0, 0, 1920, 1080);
        let scale = capture::primary_monitor_scale();
        if let Some(snap) =
            BackdropSnapshot::capture(area, scale, FrostSettings::DEFAULT_BLUR_RADIUS, false)
        {
            assert!(!snap.image().is_blank());
            assert!(snap.image().width() > 0 && snap.image().height() > 0);
            eprintln!(
                "R2.5 1080p capture + frost: {:.2} ms ({}x{} at scale {:.2})",
                snap.elapsed_ms(),
                snap.image().width(),
                snap.image().height(),
                scale
            );
        }
    }
}
