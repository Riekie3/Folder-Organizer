//! Port of `Models/GlassAppearance.cs`.
//!
//! The Appearance sliders turned into what the glass needs: tint strength, blur
//! radius, edge and shadow opacity, corner radius and icon size. Pure maths, so
//! the mapping can be tested. The defaults reproduce the look that was tuned
//! against the reference image.

use super::app_settings::{AppSettings, PopupIconSize};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassAppearance {
    pub tint_strength: f64,
    pub blur_radius: i32,
    pub rim_opacity: f64,
    pub shadow_opacity: f64,
    pub corner_radius: f64,
    pub icon_size: f64,
    pub low_resolution_icon_size: f64,
}

impl GlassAppearance {
    pub const DEFAULT_TRANSPARENCY: i32 = 50;
    pub const DEFAULT_BLUR: i32 = 50;
    pub const DEFAULT_BORDER: i32 = 70;
    pub const DEFAULT_SHADOW: i32 = 60;
    pub const DEFAULT_CORNER_RADIUS: i32 = 40;

    pub const MIN_CORNER_RADIUS: i32 = 16;
    pub const MAX_CORNER_RADIUS: i32 = 48;

    /// Settings, menus and dialogs round their corners less than the popup, in
    /// the ratio the Stage 3 look used (28 to 40).
    pub const CHROME_RADIUS_RATIO: f64 = 0.7;

    /// Shadow opacity at the default slider position.
    const DEFAULT_SHADOW_OPACITY: f64 = 0.38;

    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            tint_strength: Self::tint_strength_for(settings.glass_transparency),
            blur_radius: Self::blur_radius_for(settings.glass_blur),
            rim_opacity: percent(settings.glass_border),
            shadow_opacity: (Self::DEFAULT_SHADOW_OPACITY
                * clamp(settings.glass_shadow, 0, 100) as f64
                / Self::DEFAULT_SHADOW as f64)
                .min(0.7),
            corner_radius: clamp(
                settings.corner_radius,
                Self::MIN_CORNER_RADIUS,
                Self::MAX_CORNER_RADIUS,
            ) as f64,
            icon_size: Self::icon_size_for(settings.popup_icon_size),
            low_resolution_icon_size: Self::low_resolution_icon_size_for(settings.popup_icon_size),
        }
    }

    /// Corner radius for Settings, menus and dialogs.
    pub fn chrome_corner_radius(&self) -> f64 {
        // C# Math.Round with no mode is banker's rounding (half to even).
        (self.corner_radius * Self::CHROME_RADIUS_RATIO).round_ties_even()
    }

    /// A multiplier for the tint's opacity: 1 at the default, up to 1.8 when
    /// the glass is made nearly solid, down to 0.3 when it is made mostly clear.
    pub fn tint_strength_for(transparency: i32) -> f64 {
        let t = clamp(transparency, 0, 100);
        if t <= Self::DEFAULT_TRANSPARENCY {
            1.0 + (Self::DEFAULT_TRANSPARENCY - t) as f64 / 50.0 * 0.8
        } else {
            1.0 - (t - Self::DEFAULT_TRANSPARENCY) as f64 / 50.0 * 0.7
        }
    }

    /// Box blur radius in snapshot pixels: 1 at 0, 3 at the default, 5 at 100.
    pub fn blur_radius_for(blur: i32) -> i32 {
        // C# uses MidpointRounding.AwayFromZero here, which is Rust's `round`.
        (1.0 + 4.0 * clamp(blur, 0, 100) as f64 / 100.0).round() as i32
    }

    pub fn icon_size_for(size: PopupIconSize) -> f64 {
        match size {
            PopupIconSize::Small => 80.0,
            PopupIconSize::Large => 104.0,
            _ => 96.0,
        }
    }

    pub fn low_resolution_icon_size_for(size: PopupIconSize) -> f64 {
        match size {
            PopupIconSize::Small => 50.0,
            PopupIconSize::Large => 64.0,
            _ => 60.0,
        }
    }
}

impl Default for GlassAppearance {
    fn default() -> Self {
        Self::from_settings(&AppSettings::default())
    }
}

fn percent(value: i32) -> f64 {
    clamp(value, 0, 100) as f64 / 100.0
}

fn clamp(value: i32, min: i32, max: i32) -> i32 {
    value.clamp(min, max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass::FrostSettings;
    use crate::model::LogLevelSetting;
    use crate::popup::PopupMetrics;

    #[test]
    fn defaults_give_the_look_tuned_against_the_reference() {
        let a = GlassAppearance::default();
        assert!((a.tint_strength - 1.0).abs() < 1e-6);
        assert_eq!(FrostSettings::DEFAULT_BLUR_RADIUS, a.blur_radius);
        assert!((a.rim_opacity - 0.7).abs() < 1e-6);
        assert!((a.shadow_opacity - 0.38).abs() < 1e-6);
        assert_eq!(a.corner_radius, 40.0);
        assert_eq!(a.icon_size, 96.0);
        assert_eq!(a.low_resolution_icon_size, 60.0);
        // Settings and dialogs were 28 against the popup's 40 before this was a setting.
        assert_eq!(a.chrome_corner_radius(), 28.0);
    }

    #[test]
    fn transparency_scales_the_tint_both_ways_and_never_flips() {
        let mut previous = f64::MAX;
        for t in (0..=100).step_by(5) {
            let s = GlassAppearance::tint_strength_for(t);
            assert!(s < previous, "tint strength did not fall at {t}");
            assert!(s > 0.0);
            previous = s;
        }
        assert!((GlassAppearance::tint_strength_for(0) - 1.8).abs() < 1e-6);
        assert!((GlassAppearance::tint_strength_for(100) - 0.3).abs() < 1e-6);
    }

    #[test]
    fn blur_radius_spans_one_to_five_and_clamps() {
        for (slider, radius) in [(0, 1), (50, 3), (100, 5), (-20, 1), (400, 5)] {
            assert_eq!(
                GlassAppearance::blur_radius_for(slider),
                radius,
                "slider {slider}"
            );
        }
    }

    #[test]
    fn shadow_and_border_can_be_switched_off() {
        let a = GlassAppearance::from_settings(&AppSettings {
            glass_shadow: 0,
            glass_border: 0,
            ..AppSettings::default()
        });
        assert_eq!(a.shadow_opacity, 0.0);
        assert_eq!(a.rim_opacity, 0.0);
    }

    #[test]
    fn shadow_never_gets_harsher_than_seventy_percent() {
        let a = GlassAppearance::from_settings(&AppSettings {
            glass_shadow: 100,
            ..AppSettings::default()
        });
        assert!(a.shadow_opacity <= 0.7);
    }

    #[test]
    fn corner_radius_stays_in_the_range_that_looks_right() {
        for (setting, expected) in [(0, 16.0), (30, 30.0), (999, 48.0)] {
            let a = GlassAppearance::from_settings(&AppSettings {
                corner_radius: setting,
                ..AppSettings::default()
            });
            assert_eq!(a.corner_radius, expected, "setting {setting}");
        }
    }

    #[test]
    fn icon_sizes_grow_with_the_choice() {
        let small = GlassAppearance::icon_size_for(PopupIconSize::Small);
        let medium = GlassAppearance::icon_size_for(PopupIconSize::Medium);
        let large = GlassAppearance::icon_size_for(PopupIconSize::Large);
        assert!(small < medium && medium < large);

        // The popup cell: 10 above the icon, the icon, 9 above the label, two label lines (2 x 23.5) and 4 below.
        assert!(10.0 + large + 9.0 + 47.0 + 4.0 <= PopupMetrics::CELL_HEIGHT);
        assert!(
            GlassAppearance::low_resolution_icon_size_for(PopupIconSize::Small)
                < GlassAppearance::low_resolution_icon_size_for(PopupIconSize::Large)
        );
    }

    #[test]
    fn known_names_are_recognised_in_any_case() {
        for (saved, expected) in [
            ("Error", "Error"),
            ("error", "Error"),
            (" WARN ", "Warning"),
            ("warning", "Warning"),
            ("Info", "Info"),
            ("debug", "Debug"),
            ("Verbose", "Debug"),
        ] {
            assert_eq!(
                LogLevelSetting::normalize(Some(saved)),
                expected,
                "{saved:?}"
            );
        }
    }

    #[test]
    fn unknown_or_missing_names_mean_info_so_the_log_is_never_silenced() {
        for saved in [None, Some(""), Some("loud")] {
            assert_eq!(LogLevelSetting::normalize(saved), "Info", "{saved:?}");
        }
    }

    #[test]
    fn the_default_setting_is_info() {
        assert_eq!(
            LogLevelSetting::normalize(Some(AppSettings::default().log_level.as_str())),
            "Info"
        );
    }
}
