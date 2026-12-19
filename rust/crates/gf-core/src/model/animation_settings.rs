//! Port of `Models/AnimationSettings.cs`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The eight animation groups that can be switched off separately (`AnimationCategory`).
/// Written as a number in JSON, though it only appears inside settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(into = "i32", from = "i32")]
#[repr(i32)]
pub enum AnimationCategory {
    #[default]
    FolderOpenClose = 0,
    TileHover = 1,
    ItemPress = 2,
    PageTransition = 3,
    WindowTransition = 4,
    DragGhost = 5,
    Shimmer = 6,
    SettingsNav = 7,
    /// A number written by a newer build or by hand; treated as enabled, as C# does.
    Unknown(i32),
}

impl AnimationCategory {
    pub const ALL: [AnimationCategory; 8] = [
        Self::FolderOpenClose,
        Self::TileHover,
        Self::ItemPress,
        Self::PageTransition,
        Self::WindowTransition,
        Self::DragGhost,
        Self::Shimmer,
        Self::SettingsNav,
    ];
}

impl From<AnimationCategory> for i32 {
    fn from(value: AnimationCategory) -> Self {
        match value {
            AnimationCategory::FolderOpenClose => 0,
            AnimationCategory::TileHover => 1,
            AnimationCategory::ItemPress => 2,
            AnimationCategory::PageTransition => 3,
            AnimationCategory::WindowTransition => 4,
            AnimationCategory::DragGhost => 5,
            AnimationCategory::Shimmer => 6,
            AnimationCategory::SettingsNav => 7,
            AnimationCategory::Unknown(number) => number,
        }
    }
}

impl From<i32> for AnimationCategory {
    fn from(number: i32) -> Self {
        match number {
            0 => Self::FolderOpenClose,
            1 => Self::TileHover,
            2 => Self::ItemPress,
            3 => Self::PageTransition,
            4 => Self::WindowTransition,
            5 => Self::DragGhost,
            6 => Self::Shimmer,
            7 => Self::SettingsNav,
            other => Self::Unknown(other),
        }
    }
}

/// Granular animation controls. Everything is on by default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AnimationSettings {
    pub global_enabled: bool,
    pub follow_windows: bool,
    pub speed_multiplier: f64,
    pub folder_open_close: bool,
    pub tile_hover: bool,
    pub item_press: bool,
    pub page_transition: bool,
    pub window_transition: bool,
    pub drag_ghost: bool,
    pub shimmer: bool,
    pub settings_nav: bool,
    /// Unknown properties from a loaded file, written back unchanged.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for AnimationSettings {
    fn default() -> Self {
        Self {
            global_enabled: true,
            follow_windows: true,
            speed_multiplier: 1.0,
            folder_open_close: true,
            tile_hover: true,
            item_press: true,
            page_transition: true,
            window_transition: true,
            drag_ghost: true,
            shimmer: true,
            settings_nav: true,
            extra: Map::new(),
        }
    }
}

impl AnimationSettings {
    pub fn is_category_enabled(&self, category: AnimationCategory) -> bool {
        match category {
            AnimationCategory::FolderOpenClose => self.folder_open_close,
            AnimationCategory::TileHover => self.tile_hover,
            AnimationCategory::ItemPress => self.item_press,
            AnimationCategory::PageTransition => self.page_transition,
            AnimationCategory::WindowTransition => self.window_transition,
            AnimationCategory::DragGhost => self.drag_ghost,
            AnimationCategory::Shimmer => self.shimmer,
            AnimationCategory::SettingsNav => self.settings_nav,
            AnimationCategory::Unknown(_) => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AppSettings;

    #[test]
    fn default_settings_have_all_animations_enabled() {
        let anim = AnimationSettings::default();
        assert!(anim.global_enabled);
        assert!(anim.follow_windows);
        assert_eq!(anim.speed_multiplier, 1.0);
        for category in AnimationCategory::ALL {
            assert!(anim.is_category_enabled(category));
        }
    }

    #[test]
    fn category_toggles_are_honored_when_global_is_enabled() {
        let anim = AnimationSettings {
            global_enabled: true,
            tile_hover: false,
            shimmer: false,
            ..AnimationSettings::default()
        };

        assert!(!anim.is_category_enabled(AnimationCategory::TileHover));
        assert!(!anim.is_category_enabled(AnimationCategory::Shimmer));
        assert!(anim.is_category_enabled(AnimationCategory::FolderOpenClose));
    }

    #[test]
    fn serialization_and_deserialization_round_trip() {
        let settings = AppSettings {
            animation: AnimationSettings {
                global_enabled: true,
                speed_multiplier: 1.5,
                item_press: false,
                drag_ghost: false,
                ..AnimationSettings::default()
            },
            ..AppSettings::default()
        };

        let json = serde_json::to_string(&settings).unwrap();
        let loaded: AppSettings = serde_json::from_str(&json).unwrap();

        assert!(loaded.animation.global_enabled);
        assert_eq!(loaded.animation.speed_multiplier, 1.5);
        assert!(!loaded.animation.item_press);
        assert!(!loaded.animation.drag_ghost);
        assert!(loaded.animation.folder_open_close);
    }
}
