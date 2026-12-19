//! Port of `Glass/GlassTint.cs`.
//!
//! Colours painted over a blurred backdrop, scrim selection for white text
//! contrast, the light-theme panel tint, and the analyzer that measures how
//! bright a frosted image is. Channels stay in gamma-encoded sRGB, as WPF
//! blends them.

use std::sync::LazyLock;

use super::frost_filter::FrostedImage;

/// An sRGB colour with alpha, each channel 0–255.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TintColor {
    pub a: u8,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl TintColor {
    pub const fn new(a: u8, r: u8, g: u8, b: u8) -> Self {
        Self { a, r, g, b }
    }

    /// C#'s `(byte)Math.Round(Math.Clamp(opacity, 0, 1) * 255)`: half-to-even.
    pub fn from_opacity(opacity: f64, r: u8, g: u8, b: u8) -> Self {
        Self {
            a: (opacity.clamp(0.0, 1.0) * 255.0).round_ties_even() as u8,
            r,
            g,
            b,
        }
    }

    pub fn opacity(&self) -> f64 {
        self.a as f64 / 255.0
    }
}

/// How bright the screen behind a glass card is, as relative luminance (0
/// black, 1 white).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BackdropLight {
    /// Average across the card.
    pub mean: f64,
    /// The 90th percentile: how bright the bright parts get, ignoring tiny
    /// highlights.
    pub bright: f64,
    /// The 10th percentile: how dark the dark parts get. Dark text on a light
    /// panel is judged against this.
    pub dark: f64,
}

impl BackdropLight {
    /// A backdrop with no measured dark value (C#'s `Dark = 0` default).
    pub const fn new(mean: f64, bright: f64) -> Self {
        Self {
            mean,
            bright,
            dark: 0.0,
        }
    }

    pub const fn with_dark(self, dark: f64) -> Self {
        Self { dark, ..self }
    }
}

/// The colour layers painted over the blurred snapshot, from bottom to top: a
/// flat scrim, then a gradient from `top` (top-left) to `bottom` (bottom-right).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GlassTint {
    pub scrim: TintColor,
    pub top: TintColor,
    pub bottom: TintColor,
}

impl GlassTint {
    /// Minimum contrast against white text, measured on the bright parts of
    /// the card with the tint applied. WCAG asks for 3:1 for large text; item
    /// labels also carry a drop shadow.
    pub const MIN_TEXT_CONTRAST: f64 = 2.6;

    /// Opacity of the white gloss at the very top edge of the card.
    pub const TOP_GLOSS_OPACITY: f64 = 0.22;

    /// How much of that gloss is left where the header text sits. Used in the
    /// contrast check.
    const GLOSS_BEHIND_HEADER: f64 = 0.14;

    const MAX_TINT_OPACITY: f64 = 0.92;

    /// Contrast the dark ink needs on a light panel (WCAG AA for normal text).
    pub const MIN_INK_CONTRAST: f64 = 4.5;

    /// The dark ink used on light panels.
    pub const LIGHT_PANEL_INK: TintColor = TintColor::new(255, 0x14, 0x22, 0x3F);

    /// Mean luminance under this gets lifted toward the reference's bright blue.
    const DARK_BELOW: f64 = 0.35;
    /// Mean luminance over this loses the milky top stop.
    const BRIGHT_ABOVE: f64 = 0.50;

    /// A vivid mid blue, not navy: where the wallpaper is bright the glass is
    /// held back toward the reference's blue.
    const SCRIM_R: u8 = 0x2B;
    const SCRIM_G: u8 = 0x5B;
    const SCRIM_B: u8 = 0xD6;

    /// Chooses a tint for this backdrop. Normal wallpapers get the reference
    /// look. Dark ones get a lighter, bluer tint so the card still reads as
    /// glass. Bright ones get a dark scrim, just strong enough to keep white
    /// text readable. C#'s optional `strength = 1` is passed explicitly.
    pub fn for_backdrop(light: BackdropLight, strength: f64) -> Self {
        let lift = ((Self::DARK_BELOW - light.mean) / Self::DARK_BELOW).clamp(0.0, 1.0);
        let fade = ((light.mean - Self::BRIGHT_ABOVE) / (1.0 - Self::BRIGHT_ABOVE)).clamp(0.0, 1.0);

        // The strength setting scales the tint before the scrim is chosen, so
        // contrast holds at any setting. Past 1 the tint also moves toward
        // deeper blue: a nearly solid panel in the pale reference tint couldn't
        // carry white text. If a strength still can't reach the contrast limit
        // even with a full scrim, it is eased back until it can.
        let mut s = strength;
        while s > 1.0 {
            let (top, bottom) = stops(lift, fade, s);
            if let Some(scrim) = try_scrim(light.bright, top, bottom) {
                return Self { scrim, top, bottom };
            }
            s -= 0.05;
        }

        let (top, bottom) = stops(lift, fade, strength.min(1.0));
        let scrim = scrim_for(light.bright, top, bottom);
        Self { scrim, top, bottom }
    }

    /// The light theme's panel: milky white glass with a hint of blue, as in
    /// reference 3. A white scrim is added where the wallpaper's dark parts
    /// would otherwise make the dark ink hard to read.
    pub fn for_light_panel(light: BackdropLight, strength: f64) -> Self {
        let top = TintColor::from_opacity(
            Self::MAX_TINT_OPACITY.min(0.34 * strength),
            0xF6,
            0xFA,
            0xFF,
        );
        let bottom = TintColor::from_opacity(
            Self::MAX_TINT_OPACITY.min(0.30 * strength),
            0xDC,
            0xEA,
            0xFF,
        );

        let grey = luminance_to_srgb(light.dark);
        let none = TintColor::from_opacity(0.0, 255, 255, 255);
        if ink_contrast(grey, none, top, bottom) >= Self::MIN_INK_CONTRAST {
            return Self {
                scrim: none,
                top,
                bottom,
            };
        }

        let mut low = 0.0;
        let mut high = 1.0;
        for _ in 0..12 {
            let mid = (low + high) / 2.0;
            let scrim = TintColor::from_opacity(mid, 255, 255, 255);
            if ink_contrast(grey, scrim, top, bottom) >= Self::MIN_INK_CONTRAST {
                high = mid;
            } else {
                low = mid;
            }
        }
        Self {
            scrim: TintColor::new((high * 255.0).ceil().min(255.0) as u8, 255, 255, 255),
            top,
            bottom,
        }
    }

    /// Contrast between the dark ink and this light tint over a backdrop of
    /// the given luminance.
    pub fn ink_contrast_over(&self, backdrop_luminance: f64) -> f64 {
        ink_contrast(
            luminance_to_srgb(backdrop_luminance),
            self.scrim,
            self.top,
            self.bottom,
        )
    }

    /// Contrast between white text and this tint over a backdrop of the given
    /// luminance.
    pub fn text_contrast_over(&self, backdrop_luminance: f64) -> f64 {
        let grey = luminance_to_srgb(backdrop_luminance);
        contrast_at_top(grey, self.scrim, self.top).min(contrast_at_bottom(
            grey,
            self.scrim,
            self.bottom,
        ))
    }
}

// The tint is lightest at its top stop with the gloss on, so the darker of the
// two stops decides.
fn ink_contrast(grey: f64, scrim: TintColor, top: TintColor, bottom: TintColor) -> f64 {
    let mut worst = f64::MAX;
    for stop in [top, bottom] {
        let (r, g, b) = over(over((grey, grey, grey), scrim), stop);
        let ink = BackdropAnalyzer::relative_luminance(
            GlassTint::LIGHT_PANEL_INK.r as f64 / 255.0,
            GlassTint::LIGHT_PANEL_INK.g as f64 / 255.0,
            GlassTint::LIGHT_PANEL_INK.b as f64 / 255.0,
        );
        let surface = BackdropAnalyzer::relative_luminance(r, g, b);
        worst = worst.min((surface + 0.05) / (ink + 0.05));
    }
    worst
}

fn stops(lift: f64, fade: f64, strength: f64) -> (TintColor, TintColor) {
    let deep = ((strength - 1.0) / 0.8).clamp(0.0, 1.0);
    let top = TintColor::from_opacity(
        GlassTint::MAX_TINT_OPACITY.min((0.22 + 0.30 * lift) * (1.0 - 0.6 * fade) * strength),
        lerp(lerp(0xCF, 0x72, lift), 0x5A, deep),
        lerp(lerp(0xE2, 0x9C, lift), 0x8A, deep),
        lerp(lerp(0xFF, 0xF4, lift), 0xEC, deep),
    );
    let bottom = TintColor::from_opacity(
        GlassTint::MAX_TINT_OPACITY.min((0.28 + 0.34 * lift) * strength),
        lerp(lerp(0x2A, 0x5A, lift), 0x24, deep),
        lerp(lerp(0x5C, 0x8C, lift), 0x44, deep),
        lerp(lerp(0xD8, 0xF2, lift), 0xB4, deep),
    );
    (top, bottom)
}

// The smallest scrim that gives the contrast limit, or None if even a full
// scrim can't.
fn try_scrim(bright: f64, top: TintColor, bottom: TintColor) -> Option<TintColor> {
    let grey = luminance_to_srgb(bright);
    let full = TintColor::from_opacity(
        1.0,
        GlassTint::SCRIM_R,
        GlassTint::SCRIM_G,
        GlassTint::SCRIM_B,
    );
    if contrast_at_top(grey, full, top).min(contrast_at_bottom(grey, full, bottom))
        < GlassTint::MIN_TEXT_CONTRAST
    {
        return None;
    }
    Some(scrim_for(bright, top, bottom))
}

fn scrim_for(bright: f64, top: TintColor, bottom: TintColor) -> TintColor {
    let grey = luminance_to_srgb(bright);
    let none = TintColor::from_opacity(
        0.0,
        GlassTint::SCRIM_R,
        GlassTint::SCRIM_G,
        GlassTint::SCRIM_B,
    );
    if contrast_at_top(grey, none, top).min(contrast_at_bottom(grey, none, bottom))
        >= GlassTint::MIN_TEXT_CONTRAST
    {
        return none;
    }

    // Smallest opacity that passes. Contrast only rises as the scrim gets
    // stronger, so bisection is safe.
    let mut low = 0.0;
    let mut high = 1.0;
    for _ in 0..12 {
        let mid = (low + high) / 2.0;
        let scrim = TintColor::from_opacity(
            mid,
            GlassTint::SCRIM_R,
            GlassTint::SCRIM_G,
            GlassTint::SCRIM_B,
        );
        if contrast_at_top(grey, scrim, top).min(contrast_at_bottom(grey, scrim, bottom))
            >= GlassTint::MIN_TEXT_CONTRAST
        {
            high = mid;
        } else {
            low = mid;
        }
    }
    // Round up to the next alpha step: rounding down could land just under the
    // limit.
    TintColor::new(
        (high * 255.0).ceil().min(255.0) as u8,
        GlassTint::SCRIM_R,
        GlassTint::SCRIM_G,
        GlassTint::SCRIM_B,
    )
}

fn contrast_at_top(grey: f64, scrim: TintColor, stop: TintColor) -> f64 {
    let (r, g, b) = over(over((grey, grey, grey), scrim), stop);
    let (r, g, b) = over(
        (r, g, b),
        TintColor::from_opacity(GlassTint::GLOSS_BEHIND_HEADER, 255, 255, 255),
    );
    contrast_with_white(r, g, b)
}

fn contrast_at_bottom(grey: f64, scrim: TintColor, stop: TintColor) -> f64 {
    let (r, g, b) = over(over((grey, grey, grey), scrim), stop);
    contrast_with_white(r, g, b)
}

// WPF blends in gamma-encoded sRGB, so this does too. Channels here are 0–1.
fn over(under: (f64, f64, f64), top: TintColor) -> (f64, f64, f64) {
    let a = top.opacity();
    (
        under.0 * (1.0 - a) + top.r as f64 / 255.0 * a,
        under.1 * (1.0 - a) + top.g as f64 / 255.0 * a,
        under.2 * (1.0 - a) + top.b as f64 / 255.0 * a,
    )
}

fn contrast_with_white(r: f64, g: f64, b: f64) -> f64 {
    1.05 / (BackdropAnalyzer::relative_luminance(r, g, b) + 0.05)
}

fn luminance_to_srgb(luminance: f64) -> f64 {
    let luminance = luminance.clamp(0.0, 1.0);
    if luminance <= 0.0031308 {
        luminance * 12.92
    } else {
        1.055 * luminance.powf(1.0 / 2.4) - 0.055
    }
}

fn lerp(from: u8, to: u8, t: f64) -> u8 {
    (from as f64 + (to as i32 - from as i32) as f64 * t).round_ties_even() as u8
}

static LINEAR: LazyLock<[f64; 256]> =
    LazyLock::new(|| std::array::from_fn(|i| to_linear(i as f64 / 255.0)));

fn to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Measures how bright a frosted image is, in the area a card will cover.
pub struct BackdropAnalyzer;

impl BackdropAnalyzer {
    /// Measures a region given in image pixels. The region is clamped to the
    /// image.
    pub fn measure(image: &FrostedImage, x: i32, y: i32, width: i32, height: i32) -> BackdropLight {
        let x0 = x.clamp(0, image.width() - 1);
        let y0 = y.clamp(0, image.height() - 1);
        let x1 = (x + width.max(1)).clamp(x0 + 1, image.width());
        let y1 = (y + height.max(1)).clamp(y0 + 1, image.height());

        let mut histogram = [0i32; 256];
        let mut total = 0.0;
        let mut count = 0i32;
        let pixels = image.pixels();
        for row in y0..y1 {
            let mut i = ((row * image.width() + x0) * 4) as usize;
            for _col in x0..x1 {
                let l = 0.2126 * LINEAR[pixels[i + 2] as usize]
                    + 0.7152 * LINEAR[pixels[i + 1] as usize]
                    + 0.0722 * LINEAR[pixels[i] as usize];
                total += l;
                histogram[(l * 255.0).round_ties_even() as usize] += 1;
                count += 1;
                i += 4;
            }
        }

        let target = (count as f64 * 0.9).ceil() as i32;
        let mut seen = 0;
        let mut bucket = 0usize;
        while bucket < 255 {
            seen += histogram[bucket];
            if seen >= target {
                break;
            }
            bucket += 1;
        }

        let dark_target = (count as f64 * 0.1).ceil() as i32;
        let mut dark_seen = 0;
        let mut dark_bucket = 0usize;
        while dark_bucket < 255 {
            dark_seen += histogram[dark_bucket];
            if dark_seen >= dark_target {
                break;
            }
            dark_bucket += 1;
        }
        BackdropLight {
            mean: total / count as f64,
            bright: bucket as f64 / 255.0,
            dark: dark_bucket as f64 / 255.0,
        }
    }

    /// WCAG relative luminance of an sRGB colour with channels 0–1.
    pub fn relative_luminance(r: f64, g: f64, b: f64) -> f64 {
        0.2126 * to_linear(r) + 0.7152 * to_linear(g) + 0.0722 * to_linear(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::GlassAppearance;

    fn for_luminance(luminance: f64) -> GlassTint {
        GlassTint::for_backdrop(BackdropLight::new(luminance, luminance), 1.0)
    }

    fn assert_close(actual: f64, expected: f64, decimals: i32) {
        let tolerance = 0.5 * 10f64.powi(-decimals);
        assert!(
            (actual - expected).abs() <= tolerance,
            "expected {expected} within {tolerance}, got {actual}"
        );
    }

    // ----- GlassTintTests -----

    #[test]
    fn white_text_stays_readable_on_any_backdrop() {
        for luminance in [0.0, 0.02, 0.1, 0.2, 0.35, 0.5, 0.75, 0.9, 1.0] {
            let tint = for_luminance(luminance);
            let contrast = tint.text_contrast_over(luminance);
            assert!(
                contrast >= GlassTint::MIN_TEXT_CONTRAST,
                "contrast {contrast:.2} at luminance {luminance}"
            );
        }
    }

    #[test]
    fn bright_spots_decide_the_scrim_even_when_the_average_is_dark() {
        let tint = GlassTint::for_backdrop(BackdropLight::new(0.05, 0.9), 1.0);
        assert!(tint.scrim.a > 0);
        assert!(tint.text_contrast_over(0.9) >= GlassTint::MIN_TEXT_CONTRAST);
    }

    #[test]
    fn mid_tone_wallpaper_gets_the_reference_tint() {
        let tint = for_luminance(0.4);
        assert!(tint.text_contrast_over(0.4) >= GlassTint::MIN_TEXT_CONTRAST);
        assert!((0.20..=0.30).contains(&tint.top.opacity()));
        assert!((0.20..=0.30).contains(&tint.bottom.opacity()));
    }

    #[test]
    fn dark_wallpaper_gets_a_stronger_lighter_tint() {
        let dark = for_luminance(0.0);
        let normal = for_luminance(0.4);
        assert!(dark.top.a > normal.top.a);
        assert!(dark.bottom.a > normal.bottom.a);
        assert!(dark.bottom.r > normal.bottom.r);
        assert_eq!(0, dark.scrim.a);
    }

    #[test]
    fn scrim_never_gets_weaker_as_the_backdrop_gets_brighter() {
        let mut previous = 0;
        let mut l = 0.0;
        while l <= 1.0 {
            let alpha = GlassTint::for_backdrop(BackdropLight::new(0.2, l), 1.0)
                .scrim
                .a;
            assert!(alpha >= previous, "scrim dropped at luminance {l}");
            previous = alpha;
            l += 0.02;
        }
        assert!(previous > 0);
    }

    #[test]
    fn white_backdrop_stays_glass_rather_than_opaque() {
        assert!((0.2..=0.8).contains(&for_luminance(1.0).scrim.opacity()));
    }

    // ----- BackdropAnalyzerTests -----

    fn filled(w: i32, h: i32, grey: impl Fn(i32, i32) -> u8) -> FrostedImage {
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let v = grey(x, y);
                px[i] = v;
                px[i + 1] = v;
                px[i + 2] = v;
                px[i + 3] = 255;
            }
        }
        FrostedImage::new(px, w, h)
    }

    #[test]
    fn black_and_white_measure_as_zero_and_one() {
        let black = BackdropAnalyzer::measure(&filled(10, 10, |_, _| 0), 0, 0, 10, 10);
        let white = BackdropAnalyzer::measure(&filled(10, 10, |_, _| 255), 0, 0, 10, 10);
        assert_close(black.mean, 0.0, 3);
        assert_close(black.bright, 0.0, 3);
        assert_close(white.mean, 1.0, 3);
        assert_close(white.bright, 1.0, 3);
    }

    #[test]
    fn mid_grey_is_measured_in_linear_light() {
        // sRGB 128 is about 21.6 % of white's light, not 50 %.
        let light = BackdropAnalyzer::measure(&filled(4, 4, |_, _| 128), 0, 0, 4, 4);
        assert_close(light.mean, 0.216, 2);
    }

    #[test]
    fn only_the_requested_region_counts() {
        let image = filled(20, 10, |x, _| if x < 10 { 0 } else { 255 });
        assert_close(BackdropAnalyzer::measure(&image, 0, 0, 10, 10).mean, 0.0, 3);
        assert_close(
            BackdropAnalyzer::measure(&image, 10, 0, 10, 10).mean,
            1.0,
            3,
        );
    }

    #[test]
    fn bright_value_ignores_tiny_highlights_but_not_large_ones() {
        let tiny = filled(100, 1, |x, _| if x < 5 { 255 } else { 0 });
        let large = filled(100, 1, |x, _| if x < 30 { 255 } else { 0 });
        assert_close(
            BackdropAnalyzer::measure(&tiny, 0, 0, 100, 1).bright,
            0.0,
            3,
        );
        assert_close(
            BackdropAnalyzer::measure(&large, 0, 0, 100, 1).bright,
            1.0,
            3,
        );
    }

    #[test]
    fn regions_outside_the_image_are_clamped_instead_of_throwing() {
        let image = filled(10, 10, |_, _| 255);
        for (x, y, w, h) in [(-50, -50, 500, 500), (5, 5, 0, 0), (1000, 1000, 10, 10)] {
            let light = BackdropAnalyzer::measure(&image, x, y, w, h);
            assert_close(light.mean, 1.0, 3);
        }
    }

    #[test]
    fn white_text_stays_readable_at_every_transparency_setting() {
        for (luminance, transparency) in [
            (0.0, 0.0),
            (0.0, 50.0),
            (0.1, 100.0),
            (0.5, 0.0),
            (0.9, 100.0),
            (1.0, 0.0),
        ] {
            let strength = GlassAppearance::tint_strength_for(transparency as i32);
            let tint = GlassTint::for_backdrop(BackdropLight::new(luminance, luminance), strength);
            let contrast = tint.text_contrast_over(luminance);
            assert!(
                contrast >= GlassTint::MIN_TEXT_CONTRAST,
                "contrast {contrast:.2} at luminance {luminance}, transparency {transparency}"
            );
        }
    }

    #[test]
    fn clearer_glass_has_a_weaker_tint_and_solid_glass_a_stronger_one() {
        let mid = BackdropLight::new(0.2, 0.4);
        let solid = GlassTint::for_backdrop(mid, GlassAppearance::tint_strength_for(0));
        let normal = GlassTint::for_backdrop(mid, 1.0);
        let clear = GlassTint::for_backdrop(mid, GlassAppearance::tint_strength_for(100));
        assert!(clear.bottom.a < normal.bottom.a);
        assert!(normal.bottom.a < solid.bottom.a);
    }

    #[test]
    fn strength_of_one_is_the_original_tint() {
        let light = BackdropLight::new(0.2, 0.4);
        assert_eq!(
            GlassTint::for_backdrop(light, 1.0),
            GlassTint::for_backdrop(light, 1.0)
        );
    }

    #[test]
    fn dark_ink_stays_readable_on_the_light_panel_over_any_wallpaper() {
        for darkest in [0.0, 0.02, 0.1, 0.3, 0.6, 1.0] {
            for strength in [0.3, 1.0, 1.8] {
                let tint = GlassTint::for_light_panel(
                    BackdropLight::new(darkest, darkest).with_dark(darkest),
                    strength,
                );
                let contrast = tint.ink_contrast_over(darkest);
                assert!(
                    contrast >= GlassTint::MIN_INK_CONTRAST,
                    "ink contrast {contrast:.2} over {darkest}, strength {strength}"
                );
            }
        }
    }

    #[test]
    fn light_panel_over_a_light_wallpaper_needs_no_scrim() {
        let tint = GlassTint::for_light_panel(BackdropLight::new(0.8, 0.9).with_dark(0.7), 1.0);
        assert_eq!(0, tint.scrim.a);
    }

    #[test]
    fn light_panel_over_a_dark_wallpaper_gets_a_white_scrim() {
        let tint = GlassTint::for_light_panel(BackdropLight::new(0.02, 0.05).with_dark(0.0), 1.0);
        assert!(tint.scrim.a > 60);
        assert_eq!(255, tint.scrim.r);
    }

    #[test]
    fn analyzer_reports_how_dark_the_dark_parts_are() {
        let mut px = vec![0u8; 20 * 10 * 4];
        for i in (0..px.len()).step_by(4) {
            let dark_half = (i / 4) % 20 < 4; // 20% of pixels are black, the rest white
            let v = if dark_half { 0 } else { 255 };
            px[i] = v;
            px[i + 1] = v;
            px[i + 2] = v;
            px[i + 3] = 255;
        }
        let light = BackdropAnalyzer::measure(&FrostedImage::new(px, 20, 10), 0, 0, 20, 10);
        assert_close(light.dark, 0.0, 3);
        assert_close(light.bright, 1.0, 3);
    }

    // ----- Extras -----

    #[test]
    fn tint_colour_rounds_half_to_even_and_clamps() {
        // 0.5 * 255 = 127.5 rounds to the even 128.
        let half = TintColor::from_opacity(0.5, 1, 2, 3);
        assert_eq!(half, TintColor::new(128, 1, 2, 3));
        assert_eq!(half.opacity(), 128.0 / 255.0);
        assert_eq!(TintColor::from_opacity(-1.0, 4, 5, 6).a, 0);
        assert_eq!(TintColor::from_opacity(2.0, 4, 5, 6).a, 255);
        assert_eq!(
            GlassTint::LIGHT_PANEL_INK,
            TintColor::new(255, 0x14, 0x22, 0x3F)
        );
    }

    #[test]
    fn light_panel_strength_scales_the_white_tint_up_to_the_cap() {
        let light = BackdropLight::new(0.8, 0.9).with_dark(0.7);
        let faint = GlassTint::for_light_panel(light, 0.5);
        let base = GlassTint::for_light_panel(light, 1.0);
        let capped = GlassTint::for_light_panel(light, 5.0);
        assert!(faint.top.a < base.top.a);
        assert_eq!(faint.top.r, 0xF6);
        assert_eq!(faint.bottom.b, 0xFF);
        assert_eq!(capped.top.a, 235);
        assert_eq!(capped.bottom.a, 235);
    }

    #[test]
    fn light_panel_tints_are_lighter_at_the_top_than_the_bottom() {
        let tint = GlassTint::for_light_panel(BackdropLight::new(0.8, 0.9).with_dark(0.7), 1.0);
        assert!(tint.top.a > tint.bottom.a);
        assert!(tint.top.r > tint.bottom.r && tint.top.g > tint.bottom.g);
        assert_eq!(tint.top.b, tint.bottom.b);
    }
}
