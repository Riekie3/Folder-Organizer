//! Port of `Glass/LabelContrast.cs`.
//!
//! Chooses a folder label's look from the brightness behind it.

/// The ink a folder label is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LabelInk {
    /// White text with a dark shadow, as Windows draws desktop labels.
    Light,
    /// Near-black text with a soft white glow, for light glass.
    Dark,
}

/// How a folder label is drawn: its ink and how strong its shadow or glow is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelStyle {
    pub ink: LabelInk,
    pub shadow_opacity: f64,
    pub shadow_blur: f64,
}

/// Chooses a folder label's look from the brightness behind it (relative
/// luminance, 0 to 1). On the bare wallpaper labels stay white, as Windows' own
/// do, with a firmer shadow on bright wallpapers. On the frosted plate the ink
/// flips to dark once the plate is light enough, as in the reference.
pub struct LabelContrast;

impl LabelContrast {
    /// Opacity of the plate's light cyan veil where the label sits.
    pub const PLATE_VEIL: f64 = 0.3;

    /// Relative luminance of the veil's colour, #BFE9FF.
    pub const VEIL_LUMINANCE: f64 = 0.76;

    /// Wallpaper brightness above which white labels get the firmer shadow.
    pub const BRIGHT_WALLPAPER: f64 = 0.4;

    /// Plate brightness above which dark ink reads better than white.
    pub const DARK_INK_FROM: f64 = 0.32;

    pub fn on_wallpaper(luminance: f64) -> LabelStyle {
        if luminance >= Self::BRIGHT_WALLPAPER {
            LabelStyle {
                ink: LabelInk::Light,
                shadow_opacity: 0.95,
                shadow_blur: 2.5,
            }
        } else {
            LabelStyle {
                ink: LabelInk::Light,
                shadow_opacity: 0.65,
                shadow_blur: 4.0,
            }
        }
    }

    pub fn on_plate(wallpaper_luminance: f64) -> LabelStyle {
        let behind = Self::plate_luminance(wallpaper_luminance);
        if behind >= Self::DARK_INK_FROM {
            LabelStyle {
                ink: LabelInk::Dark,
                shadow_opacity: 0.55,
                shadow_blur: 3.0,
            }
        } else {
            LabelStyle {
                ink: LabelInk::Light,
                shadow_opacity: 0.65,
                shadow_blur: 4.0,
            }
        }
    }

    /// Brightness under the label once the plate's veil is laid over the
    /// wallpaper.
    pub fn plate_luminance(wallpaper_luminance: f64) -> f64 {
        wallpaper_luminance.clamp(0.0, 1.0) * (1.0 - Self::PLATE_VEIL)
            + Self::PLATE_VEIL * Self::VEIL_LUMINANCE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ----- LabelContrastTests -----

    #[test]
    fn labels_on_the_wallpaper_stay_white_like_windows() {
        assert_eq!(LabelContrast::on_wallpaper(0.05).ink, LabelInk::Light);
        assert_eq!(LabelContrast::on_wallpaper(0.9).ink, LabelInk::Light);
    }

    #[test]
    fn bright_wallpaper_gets_a_firmer_shadow() {
        let dark = LabelContrast::on_wallpaper(0.1);
        let bright = LabelContrast::on_wallpaper(0.7);
        assert!(bright.shadow_opacity > dark.shadow_opacity);
        assert!(bright.shadow_blur < dark.shadow_blur);
    }

    #[test]
    fn the_plate_turns_the_label_dark_on_a_light_wallpaper() {
        // The reference: a light blue wallpaper, "Work" in dark ink on its
        // frosted plate.
        assert_eq!(LabelContrast::on_plate(0.7).ink, LabelInk::Dark);
        // A near-black wallpaper keeps the plate dim, so the label stays white.
        assert_eq!(LabelContrast::on_plate(0.0).ink, LabelInk::Light);
    }

    #[test]
    fn dark_ink_is_chosen_only_where_it_reads_better() {
        let mut l = 0.0;
        while l <= 1.0001 {
            let plate = LabelContrast::plate_luminance(l);
            let white = 1.05 / (plate + 0.05);
            let dark = (plate + 0.05) / (0.016 + 0.05);
            if LabelContrast::on_plate(l).ink == LabelInk::Dark {
                assert!(dark > white, "at {l:.2}");
            }
            l += 0.05;
        }
    }

    // ----- Extras -----

    #[test]
    fn label_styles_carry_the_shadow_values_from_the_reference() {
        assert_eq!(
            LabelContrast::on_wallpaper(0.4),
            LabelStyle {
                ink: LabelInk::Light,
                shadow_opacity: 0.95,
                shadow_blur: 2.5,
            }
        );
        assert_eq!(
            LabelContrast::on_wallpaper(0.3999),
            LabelStyle {
                ink: LabelInk::Light,
                shadow_opacity: 0.65,
                shadow_blur: 4.0,
            }
        );
        assert_eq!(
            LabelContrast::on_plate(0.5),
            LabelStyle {
                ink: LabelInk::Dark,
                shadow_opacity: 0.55,
                shadow_blur: 3.0,
            }
        );
        assert_eq!(
            LabelContrast::on_plate(0.1),
            LabelStyle {
                ink: LabelInk::Light,
                shadow_opacity: 0.65,
                shadow_blur: 4.0,
            }
        );
    }

    #[test]
    fn plate_luminance_clamps_the_wallpaper_brightness() {
        assert_eq!(
            LabelContrast::plate_luminance(-1.0),
            LabelContrast::plate_luminance(0.0)
        );
        assert_eq!(
            LabelContrast::plate_luminance(2.0),
            LabelContrast::plate_luminance(1.0)
        );
        // 0 is lifted by the veil; 1 becomes 0.3 * 0.76 + 0.7 * 1 = 0.928.
        assert!((LabelContrast::plate_luminance(0.0) - 0.228).abs() < 1e-9);
        assert!((LabelContrast::plate_luminance(1.0) - 0.928).abs() < 1e-9);
        // The flip point on the plate is 0.32: 0.32 = 0.7 * l + 0.228.
        assert_eq!(LabelContrast::on_plate(0.131).ink, LabelInk::Light);
        assert_eq!(LabelContrast::on_plate(0.132).ink, LabelInk::Dark);
    }
}
