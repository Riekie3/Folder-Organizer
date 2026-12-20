//! Live theme and glass appearance service, ported from
//! `App/Services/AppearanceService.cs`.
//!
//! Tracks `AppTheme::{System, Light, Dark}`, `GlassAppearance`, Windows
//! light/dark mode (`AppsUseLightTheme`), transparency effects
//! (`EnableTransparency`), and high contrast (`SPI_GETHIGHCONTRAST`), notifying
//! subscribed windows whenever settings or `WM_SETTINGCHANGE` alter any of them.

use gf_core::model::{AppSettings, AppTheme, GlassAppearance};
use gf_win::capture;

use crate::theme::ThemeColors;

/// Queries the host OS for colour mode and glass eligibility (injectable for tests).
pub trait SystemAppearance {
    fn apps_use_light_theme(&self) -> bool;
    fn transparency_enabled(&self) -> bool;
    fn high_contrast(&self) -> bool;

    fn glass_allowed(&self) -> bool {
        !self.high_contrast() && self.transparency_enabled()
    }
}

/// Live Windows implementation backed by `gf-win::capture`.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowsSystemAppearance;

impl SystemAppearance for WindowsSystemAppearance {
    fn apps_use_light_theme(&self) -> bool {
        capture::apps_use_light_theme()
    }

    fn transparency_enabled(&self) -> bool {
        capture::is_transparency_enabled()
    }

    fn high_contrast(&self) -> bool {
        capture::is_high_contrast()
    }
}

/// Holds the active theme and glass appearance and notifies listeners on change.
pub struct AppearanceService<S: SystemAppearance = WindowsSystemAppearance> {
    system: S,
    mode: AppTheme,
    is_light: bool,
    glass: GlassAppearance,
    glass_allowed: bool,
    listeners: Vec<Box<dyn FnMut()>>,
}

impl Default for AppearanceService<WindowsSystemAppearance> {
    fn default() -> Self {
        Self::new()
    }
}

impl AppearanceService<WindowsSystemAppearance> {
    pub fn new() -> Self {
        Self::with_system(WindowsSystemAppearance)
    }

    /// Resolves `mode` against the live Windows `AppsUseLightTheme` setting.
    pub fn resolve_light(mode: AppTheme) -> bool {
        Self::resolve_light_with(mode, &WindowsSystemAppearance)
    }
}

impl<S: SystemAppearance> AppearanceService<S> {
    pub fn with_system(system: S) -> Self {
        let is_light = Self::resolve_light_with(AppTheme::System, &system);
        let glass_allowed = system.glass_allowed();
        Self {
            system,
            mode: AppTheme::System,
            is_light,
            glass: GlassAppearance::default(),
            glass_allowed,
            listeners: Vec::new(),
        }
    }

    pub fn mode(&self) -> AppTheme {
        self.mode
    }

    /// True while Settings, menus, and dialogs use [`ThemeColors::LIGHT`].
    pub fn is_light(&self) -> bool {
        self.is_light
    }

    pub fn glass(&self) -> GlassAppearance {
        self.glass
    }

    pub fn is_glass_allowed(&self) -> bool {
        self.glass_allowed
    }

    /// Active chrome colour palette for the current theme.
    pub fn colors(&self) -> &'static ThemeColors {
        ThemeColors::for_light(self.is_light)
    }

    /// Subscribes a UI-thread callback fired whenever theme or glass settings change.
    pub fn add_changed_listener(&mut self, listener: impl FnMut() + 'static) {
        self.listeners.push(Box::new(listener));
    }

    /// Applies `settings` and notifies listeners immediately.
    pub fn apply(&mut self, settings: &AppSettings) {
        self.mode = settings.theme;
        self.glass = GlassAppearance::from_settings(settings);
        self.glass_allowed = self.system.glass_allowed();
        self.is_light = Self::resolve_light_with(self.mode, &self.system);
        self.notify();
    }

    /// Handles a `WM_SETTINGCHANGE` notification (with its optional `lparam`
    /// area string such as `"ImmersiveColorSet"`). Returns `true` and notifies
    /// listeners if light/dark mode or glass eligibility changed.
    pub fn on_setting_change(&mut self, setting_name: Option<&str>) -> bool {
        let relevant = match setting_name {
            None | Some("") => true,
            Some(name) => {
                name.eq_ignore_ascii_case("ImmersiveColorSet")
                    || name.eq_ignore_ascii_case("WindowsThemeElement")
                    || name.eq_ignore_ascii_case("HighContrast")
            }
        };
        if !relevant {
            return false;
        }

        let new_light = Self::resolve_light_with(self.mode, &self.system);
        let new_glass_allowed = self.system.glass_allowed();
        if new_light != self.is_light || new_glass_allowed != self.glass_allowed {
            self.is_light = new_light;
            self.glass_allowed = new_glass_allowed;
            self.notify();
            return true;
        }
        false
    }

    fn resolve_light_with(mode: AppTheme, system: &S) -> bool {
        match mode {
            AppTheme::Light => true,
            AppTheme::Dark => false,
            _ => system.apps_use_light_theme(),
        }
    }

    fn notify(&mut self) {
        for listener in &mut self.listeners {
            listener();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    #[derive(Clone, Default)]
    struct FakeSystem {
        light: Rc<Cell<bool>>,
        transparency: Rc<Cell<bool>>,
        high_contrast: Rc<Cell<bool>>,
    }

    impl FakeSystem {
        fn new(light: bool, transparency: bool, high_contrast: bool) -> Self {
            Self {
                light: Rc::new(Cell::new(light)),
                transparency: Rc::new(Cell::new(transparency)),
                high_contrast: Rc::new(Cell::new(high_contrast)),
            }
        }
    }

    impl SystemAppearance for FakeSystem {
        fn apps_use_light_theme(&self) -> bool {
            self.light.get()
        }
        fn transparency_enabled(&self) -> bool {
            self.transparency.get()
        }
        fn high_contrast(&self) -> bool {
            self.high_contrast.get()
        }
    }

    #[test]
    fn apply_resolves_explicit_and_system_themes_and_notifies() {
        let sys = FakeSystem::new(true, true, false);
        let mut service = AppearanceService::with_system(sys);
        let calls = Rc::new(Cell::new(0));
        let c = Rc::clone(&calls);
        service.add_changed_listener(move || c.set(c.get() + 1));

        let mut settings = AppSettings {
            theme: AppTheme::Dark,
            ..Default::default()
        };
        service.apply(&settings);
        assert!(!service.is_light());
        assert_eq!(service.colors(), &ThemeColors::DARK);
        assert_eq!(calls.get(), 1);

        settings.theme = AppTheme::Light;
        service.apply(&settings);
        assert!(service.is_light());
        assert_eq!(service.colors(), &ThemeColors::LIGHT);
        assert_eq!(calls.get(), 2);

        settings.theme = AppTheme::System;
        service.apply(&settings);
        assert!(service.is_light());
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn immersive_color_set_and_glass_eligibility_changes_trigger_updates() {
        let sys = FakeSystem::new(false, true, false);
        let mut service = AppearanceService::with_system(sys.clone());
        let calls = Rc::new(Cell::new(0));
        let c = Rc::clone(&calls);
        service.add_changed_listener(move || c.set(c.get() + 1));

        assert!(!service.is_light());
        assert!(service.is_glass_allowed());

        // Unrelated setting change is ignored.
        assert!(!service.on_setting_change(Some("Environment")));
        assert_eq!(calls.get(), 0);

        // Windows flips to light mode.
        sys.light.set(true);
        assert!(service.on_setting_change(Some("ImmersiveColorSet")));
        assert!(service.is_light());
        assert_eq!(calls.get(), 1);

        // Repeating with no further change does not double-notify.
        assert!(!service.on_setting_change(Some("ImmersiveColorSet")));
        assert_eq!(calls.get(), 1);

        // Disabling transparency effects disables glass.
        sys.transparency.set(false);
        assert!(service.on_setting_change(Some("ImmersiveColorSet")));
        assert!(!service.is_glass_allowed());
        assert_eq!(calls.get(), 2);

        // High contrast also keeps glass disabled even if transparency is on.
        sys.transparency.set(true);
        sys.high_contrast.set(true);
        assert!(!service.on_setting_change(Some("HighContrast")));
        assert!(!service.is_glass_allowed());

        sys.high_contrast.set(false);
        assert!(service.on_setting_change(None));
        assert!(service.is_glass_allowed());
        assert_eq!(calls.get(), 3);
    }
}
