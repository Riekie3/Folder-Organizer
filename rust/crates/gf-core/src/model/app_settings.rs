//! Port of `Models/AppSettings.cs`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::animation_settings::AnimationSettings;
use super::glass_appearance::GlassAppearance;

/// Which colours Settings, menus and dialogs use (`AppTheme`). The popup keeps
/// the reference's blue glass in every mode. Written as a number in JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(into = "i32", from = "i32")]
#[repr(i32)]
pub enum AppTheme {
    /// Follows the Windows "Choose your mode" setting, and changes with it while the app runs.
    #[default]
    System = 0,
    Light = 1,
    Dark = 2,
    /// A number written by a newer build or by hand; kept as-is so a save never changes it.
    Unknown(i32),
}

impl From<AppTheme> for i32 {
    fn from(value: AppTheme) -> Self {
        match value {
            AppTheme::System => 0,
            AppTheme::Light => 1,
            AppTheme::Dark => 2,
            AppTheme::Unknown(number) => number,
        }
    }
}

impl From<i32> for AppTheme {
    fn from(number: i32) -> Self {
        match number {
            0 => Self::System,
            1 => Self::Light,
            2 => Self::Dark,
            other => Self::Unknown(other),
        }
    }
}

/// Size of app icons in the folder popup (`PopupIconSize`). Written as a number in JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(into = "i32", from = "i32")]
#[repr(i32)]
pub enum PopupIconSize {
    Small = 0,
    #[default]
    Medium = 1,
    Large = 2,
    /// A number written by a newer build or by hand; kept as-is so a save never changes it.
    Unknown(i32),
}

impl From<PopupIconSize> for i32 {
    fn from(value: PopupIconSize) -> Self {
        match value {
            PopupIconSize::Small => 0,
            PopupIconSize::Medium => 1,
            PopupIconSize::Large => 2,
            PopupIconSize::Unknown(number) => number,
        }
    }
}

impl From<i32> for PopupIconSize {
    fn from(number: i32) -> Self {
        match number {
            0 => Self::Small,
            1 => Self::Medium,
            2 => Self::Large,
            other => Self::Unknown(other),
        }
    }
}

/// User settings for GlassFolders.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub schema_version: i32,
    pub popup_columns: i32,
    pub popup_rows: i32,
    pub snap_to_grid: bool,
    pub grid_size: i32,
    pub start_with_windows: bool,
    pub startup_delay_seconds: i32,
    pub log_level: String,
    pub check_missing_targets: bool,

    /// Looks for a newer release on GitHub once a day. Installing it always asks first.
    pub check_for_updates: bool,

    /// Shows how many items each desktop folder holds. Off by default, as in the reference.
    pub show_item_count: bool,

    // Appearance. The numbers are 0-100 sliders, and their defaults give the look tuned against the reference.
    pub theme: AppTheme,

    /// How see-through the glass is. 0 is nearly solid, 100 is mostly clear.
    pub glass_transparency: i32,

    /// How soft the blurred wallpaper behind the glass is.
    pub glass_blur: i32,

    /// How strong the light edge around the glass is. 0 hides it.
    pub glass_border: i32,

    /// How strong the shadow under the glass is. 0 hides it.
    pub glass_shadow: i32,

    /// Corner radius of the folder popup, in device-independent pixels.
    pub corner_radius: i32,

    pub popup_icon_size: PopupIconSize,
    pub animation: AnimationSettings,

    /// Unknown properties from a loaded file, written back unchanged.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl AppSettings {
    pub const CURRENT_SCHEMA_VERSION: i32 = 2;
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: Self::CURRENT_SCHEMA_VERSION,
            popup_columns: 4,
            popup_rows: 2,
            snap_to_grid: true,
            grid_size: 20,
            start_with_windows: true,
            startup_delay_seconds: 0,
            log_level: "Info".to_owned(),
            check_missing_targets: true,
            check_for_updates: true,
            show_item_count: false,
            theme: AppTheme::System,
            glass_transparency: GlassAppearance::DEFAULT_TRANSPARENCY,
            glass_blur: GlassAppearance::DEFAULT_BLUR,
            glass_border: GlassAppearance::DEFAULT_BORDER,
            glass_shadow: GlassAppearance::DEFAULT_SHADOW,
            corner_radius: GlassAppearance::DEFAULT_CORNER_RADIUS,
            popup_icon_size: PopupIconSize::Medium,
            animation: AnimationSettings::default(),
            extra: Map::new(),
        }
    }
}
