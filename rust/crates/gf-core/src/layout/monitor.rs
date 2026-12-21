//! Port of `Layout/MonitorModels.cs` (`MonitorDescriptor`, `FolderPlacement`)
//! and `Layout/MonitorDisplacementManager.cs`.
//!
//! Manages multi-monitor folder placement, home monitor persistence, and
//! graceful displacement/restoration. When a secondary monitor is unplugged or
//! turned off, folders are temporarily displayed on the primary monitor with a
//! displaced flag. When the monitor is reconnected, folders automatically
//! return home.

use std::collections::HashMap;
use std::fmt;

use super::{PositionMath, RectInt};

#[derive(Debug, Clone, PartialEq)]
pub struct MonitorDescriptor {
    pub key: String,
    pub name: String,
    pub bounds: RectInt,
    pub work_area: RectInt,
    pub is_primary: bool,
    pub dpi_scale: f64,
}

impl Default for MonitorDescriptor {
    fn default() -> Self {
        Self {
            key: String::new(),
            name: String::new(),
            bounds: RectInt::default(),
            work_area: RectInt::default(),
            is_primary: false,
            dpi_scale: 1.0,
        }
    }
}

impl fmt::Display for MonitorDescriptor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} [{}] {}{}",
            self.name,
            self.key,
            if self.is_primary { "(Primary) " } else { "" },
            self.work_area
        )
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FolderPlacement {
    pub folder_id: String,
    pub home_monitor_key: String,
    pub relative_x: f64,
    pub relative_y: f64,
    pub absolute_x: i32,
    pub absolute_y: i32,
    pub is_displaced: bool,
    /// The exact spot the folder was put in on its home monitor.
    pub home_spot: Option<HomeSpot>,
}

/// An exact position and the work area it was chosen in. The relative position
/// can't express it: a tile window is larger than its desktop cell, so in a cell
/// at the screen's edge its transparent margin reaches past the work area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HomeSpot {
    pub x: i32,
    pub y: i32,
    pub work_area: RectInt,
}

#[derive(Debug, Default)]
pub struct MonitorDisplacementManager {
    /// Keyed by the folder id in lowercase, like C#'s `OrdinalIgnoreCase` dictionary.
    placements: HashMap<String, FolderPlacement>,
}

impl MonitorDisplacementManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn placements(&self) -> impl Iterator<Item = &FolderPlacement> {
        self.placements.values()
    }

    pub fn get_placement(&self, folder_id: &str) -> Option<&FolderPlacement> {
        self.placements.get(&key(folder_id))
    }

    /// Registers a folder and calculates its position. Returns a copy of the
    /// stored placement; call [`MonitorDisplacementManager::get_placement`] to
    /// see it after later monitor changes.
    // C# parity: the signature carries eight parameters; collapsing them into
    // a struct here would make call sites diverge from the C# code.
    #[allow(clippy::too_many_arguments)]
    pub fn register_folder(
        &mut self,
        folder_id: &str,
        home_monitor_key: Option<&str>,
        rel_x: f64,
        rel_y: f64,
        active_monitors: &[MonitorDescriptor],
        tile_width: i32,
        tile_height: i32,
    ) -> FolderPlacement {
        let primary = active_monitors
            .iter()
            .find(|monitor| monitor.is_primary)
            .or_else(|| active_monitors.first());
        let resolved_home = match home_monitor_key {
            Some(key) if !key.trim().is_empty() => key.to_owned(),
            _ => primary
                .map(|monitor| monitor.key.clone())
                .unwrap_or_else(|| "PRIMARY".to_owned()),
        };

        let mut placement = FolderPlacement {
            folder_id: folder_id.to_owned(),
            home_monitor_key: resolved_home,
            relative_x: rel_x.clamp(0.0, 1.0),
            relative_y: rel_y.clamp(0.0, 1.0),
            absolute_x: 0,
            absolute_y: 0,
            is_displaced: false,
            home_spot: None,
        };

        Self::recalculate_single(&mut placement, active_monitors, tile_width, tile_height);
        self.placements.insert(key(folder_id), placement.clone());
        placement
    }

    /// Recalculates positions for all tracked folders when the active monitor
    /// configuration changes.
    pub fn update_monitors(
        &mut self,
        active_monitors: &[MonitorDescriptor],
        tile_width: i32,
        tile_height: i32,
    ) {
        if active_monitors.is_empty() {
            return;
        }

        for placement in self.placements.values_mut() {
            Self::recalculate_single(placement, active_monitors, tile_width, tile_height);
        }
    }

    fn recalculate_single(
        placement: &mut FolderPlacement,
        active_monitors: &[MonitorDescriptor],
        tile_width: i32,
        tile_height: i32,
    ) {
        let home_monitor = active_monitors.iter().find(|monitor| {
            monitor
                .key
                .eq_ignore_ascii_case(&placement.home_monitor_key)
        });
        // C# calls First() here and throws on an empty list; leave the placement
        // untouched instead of panicking.
        let Some(primary_monitor) = active_monitors
            .iter()
            .find(|monitor| monitor.is_primary)
            .or_else(|| active_monitors.first())
        else {
            return;
        };

        if let Some(home) = home_monitor {
            // Home monitor is online: restore to home position.
            placement.is_displaced = false;
            // Nothing changed for this folder, or its monitor is back as it was.
            if let Some(spot) = placement.home_spot
                && spot.work_area == home.work_area
            {
                placement.absolute_x = spot.x;
                placement.absolute_y = spot.y;
                return;
            }
            let (x, y) = PositionMath::to_absolute(
                placement.relative_x,
                placement.relative_y,
                home.work_area,
                tile_width,
                tile_height,
            );
            placement.absolute_x = x;
            placement.absolute_y = y;
        } else {
            // Home monitor is offline: displace onto primary/fallback monitor
            // without modifying the home layout.
            placement.is_displaced = true;
            let (x, y) = PositionMath::to_absolute(
                placement.relative_x,
                placement.relative_y,
                primary_monitor.work_area,
                tile_width,
                tile_height,
            );
            placement.absolute_x = x;
            placement.absolute_y = y;
        }
    }

    /// Updates the position of a folder after dragging. If displaced and
    /// `keep_here` is false, stores a temporary position without overwriting the
    /// home layout. If `keep_here` is true, re-homes the folder to the new
    /// monitor.
    // C# parity: eight parameters, as above.
    #[allow(clippy::too_many_arguments)]
    pub fn set_position(
        &mut self,
        folder_id: &str,
        pixel_x: i32,
        pixel_y: i32,
        active_monitors: &[MonitorDescriptor],
        tile_width: i32,
        tile_height: i32,
        keep_here: bool,
    ) {
        let Some(placement) = self.placements.get_mut(&key(folder_id)) else {
            return;
        };

        // Unlike C#, the centre decides: the corner of a tile in the top row is
        // above its own monitor.
        let (center_x, center_y) = (pixel_x + tile_width / 2, pixel_y + tile_height / 2);
        let monitor_under_center = active_monitors
            .iter()
            .find(|monitor| monitor.bounds.contains(center_x, center_y));
        let monitor_under_point = monitor_under_center
            .or_else(|| active_monitors.iter().find(|monitor| monitor.is_primary))
            .or_else(|| active_monitors.first());
        let Some(monitor) = monitor_under_point else {
            return;
        };

        let (clamped_x, clamped_y) = PositionMath::clamp_to_work_area(
            pixel_x,
            pixel_y,
            tile_width,
            tile_height,
            monitor.work_area,
        );

        // Keep the exact spot unless the folder would be off every screen.
        let (x, y) = if monitor_under_center.is_some() {
            (pixel_x, pixel_y)
        } else {
            (clamped_x, clamped_y)
        };
        placement.absolute_x = x;
        placement.absolute_y = y;

        // A displaced folder dragged on the fallback monitor only updates its
        // coordinates and keeps its home saved.
        if !placement.is_displaced || keep_here {
            // Re-home or normal move.
            placement.home_monitor_key = monitor.key.clone();
            placement.is_displaced = false;
            placement.home_spot = Some(HomeSpot {
                x,
                y,
                work_area: monitor.work_area,
            });

            let (rel_x, rel_y) = PositionMath::to_relative(
                clamped_x,
                clamped_y,
                monitor.work_area,
                tile_width,
                tile_height,
            );
            placement.relative_x = rel_x;
            placement.relative_y = rel_y;
        }
    }

    /// Forgets a deleted folder, so its home monitor and temporary placement
    /// don't linger.
    pub fn unregister_folder(&mut self, folder_id: &str) -> bool {
        self.placements.remove(&key(folder_id)).is_some()
    }

    /// Explicitly moves a folder to a target monitor ("Move to Monitor"), updating
    /// its home assignment.
    pub fn move_to_monitor(
        &mut self,
        folder_id: &str,
        target_monitor_key: &str,
        active_monitors: &[MonitorDescriptor],
        tile_width: i32,
        tile_height: i32,
    ) -> bool {
        let Some(placement) = self.placements.get_mut(&key(folder_id)) else {
            return false;
        };
        let Some(target) = active_monitors
            .iter()
            .find(|monitor| monitor.key.eq_ignore_ascii_case(target_monitor_key))
        else {
            return false;
        };

        placement.home_monitor_key = target.key.clone();
        placement.is_displaced = false;

        let (x, y) = PositionMath::to_absolute(
            placement.relative_x,
            placement.relative_y,
            target.work_area,
            tile_width,
            tile_height,
        );
        placement.absolute_x = x;
        placement.absolute_y = y;
        placement.home_spot = Some(HomeSpot {
            x,
            y,
            work_area: target.work_area,
        });
        true
    }
}

fn key(folder_id: &str) -> String {
    folder_id.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TILE_W: i32 = 104;
    const TILE_H: i32 = 112;

    fn monitor1() -> MonitorDescriptor {
        MonitorDescriptor {
            key: "DISPLAY1".to_owned(),
            name: "Primary Display".to_owned(),
            bounds: RectInt::new(0, 0, 1920, 1080),
            work_area: RectInt::new(0, 0, 1920, 1040),
            is_primary: true,
            dpi_scale: 1.0,
        }
    }

    fn monitor2() -> MonitorDescriptor {
        MonitorDescriptor {
            key: "DISPLAY2".to_owned(),
            name: "Secondary Display Right".to_owned(),
            bounds: RectInt::new(1920, 0, 1920, 1080),
            work_area: RectInt::new(1920, 0, 1920, 1080),
            is_primary: false,
            dpi_scale: 1.0,
        }
    }

    fn monitor3() -> MonitorDescriptor {
        MonitorDescriptor {
            key: "DISPLAY3".to_owned(),
            name: "Tertiary Display Left".to_owned(),
            bounds: RectInt::new(-1920, 0, 1920, 1080),
            work_area: RectInt::new(-1920, 0, 1920, 1080),
            is_primary: false,
            dpi_scale: 1.0,
        }
    }

    #[test]
    fn model_defaults_and_display_match_csharp() {
        let monitor = MonitorDescriptor::default();
        assert_eq!(monitor.dpi_scale, 1.0);
        assert_eq!(monitor.bounds, RectInt::default());
        assert_eq!(monitor.to_string(), " [] (0,0)-(0,0) 0x0");
        assert_eq!(
            monitor1().to_string(),
            "Primary Display [DISPLAY1] (Primary) (0,0)-(1920,1040) 1920x1040"
        );

        let placement = FolderPlacement::default();
        assert!(!placement.is_displaced);
        assert_eq!(placement.folder_id, "");
    }

    #[test]
    fn single_monitor_normal_registration_and_placement() {
        let mut mgr = MonitorDisplacementManager::new();
        let m1 = monitor1();
        let monitors = [m1.clone()];

        let p = mgr.register_folder("work", Some(&m1.key), 0.5, 0.5, &monitors, TILE_W, TILE_H);

        assert!(!p.is_displaced);
        assert_eq!(p.home_monitor_key, m1.key);
        assert!(p.absolute_x > 0 && p.absolute_x < 1920);
        assert_eq!(mgr.get_placement("work"), Some(&p));
    }

    #[test]
    fn secondary_monitor_placement_is_active_when_online() {
        let mut mgr = MonitorDisplacementManager::new();
        let m1 = monitor1();
        let m2 = monitor2();
        let monitors = [m1, m2.clone()];

        let p = mgr.register_folder("games", Some(&m2.key), 0.1, 0.1, &monitors, TILE_W, TILE_H);

        assert!(!p.is_displaced);
        assert_eq!(p.home_monitor_key, m2.key);
        assert!(
            p.absolute_x >= 1920,
            "Should be placed in secondary monitor coordinate space"
        );
    }

    #[test]
    fn secondary_monitor_disconnect_displaces_to_primary_preserving_home() {
        let mut mgr = MonitorDisplacementManager::new();
        let m1 = monitor1();
        let m2 = monitor2();
        let monitors = [m1.clone(), m2.clone()];

        let _ = mgr.register_folder("games", Some(&m2.key), 0.5, 0.5, &monitors, TILE_W, TILE_H);
        assert!(!mgr.get_placement("games").unwrap().is_displaced);

        // Disconnect Monitor2: active is now only Monitor1.
        mgr.update_monitors(std::slice::from_ref(&m1), TILE_W, TILE_H);

        let p = mgr.get_placement("games").unwrap();
        assert!(p.is_displaced);
        assert_eq!(p.home_monitor_key, m2.key); // Preserved!
        assert!(
            p.absolute_x >= 0 && p.absolute_x < 1920,
            "Displaced onto primary monitor"
        );
    }

    #[test]
    fn secondary_monitor_reconnect_restores_home_position() {
        let mut mgr = MonitorDisplacementManager::new();
        let m1 = monitor1();
        let m2 = monitor2();
        let two_monitors = [m1.clone(), m2.clone()];
        let one_monitor = [m1];

        let _ = mgr.register_folder(
            "games",
            Some(&m2.key),
            0.2,
            0.3,
            &two_monitors,
            TILE_W,
            TILE_H,
        );
        let (initial_x, initial_y) = {
            let p = mgr.get_placement("games").unwrap();
            (p.absolute_x, p.absolute_y)
        };

        // Disconnect.
        mgr.update_monitors(&one_monitor, TILE_W, TILE_H);
        assert!(mgr.get_placement("games").unwrap().is_displaced);

        // Reconnect.
        mgr.update_monitors(&two_monitors, TILE_W, TILE_H);
        let p = mgr.get_placement("games").unwrap();
        assert!(!p.is_displaced);
        assert_eq!((p.absolute_x, p.absolute_y), (initial_x, initial_y));
    }

    #[test]
    fn dragging_displaced_folder_is_temporary_unless_keep_here_is_true() {
        let mut mgr = MonitorDisplacementManager::new();
        let m1 = monitor1();
        let m2 = monitor2();
        let active = [m1.clone()];
        let _ = mgr.register_folder("games", Some(&m2.key), 0.5, 0.5, &active, TILE_W, TILE_H);
        assert!(mgr.get_placement("games").unwrap().is_displaced);

        // Drag on fallback monitor without keepHere.
        mgr.set_position("games", 300, 300, &active, TILE_W, TILE_H, false);
        let p = mgr.get_placement("games").unwrap();
        assert!(p.is_displaced);
        assert_eq!(p.home_monitor_key, m2.key); // Home preserved
        assert_eq!(p.absolute_x, 300);

        // Drag with keepHere = true.
        mgr.set_position("games", 400, 400, &active, TILE_W, TILE_H, true);
        let p = mgr.get_placement("games").unwrap();
        assert!(!p.is_displaced);
        assert_eq!(p.home_monitor_key, m1.key); // Re-homed to Monitor1
        assert_eq!((p.absolute_x, p.absolute_y), (400, 400));
    }

    #[test]
    fn edge_folder_keeps_its_exact_spot_when_its_monitor_is_unchanged() {
        let mut mgr = MonitorDisplacementManager::new();
        let (m1, m2) = (monitor1(), monitor2());
        let both = [m1.clone(), m2.clone()];
        for (id, x) in [("work", 241), ("games", 2200)] {
            mgr.register_folder(id, None, 0.0, 0.0, &both, TILE_W, TILE_H);
            mgr.set_position(id, x, -31, &both, TILE_W, TILE_H, true);
        }
        let spot = |mgr: &MonitorDisplacementManager, id: &str| {
            let p = mgr.get_placement(id).unwrap();
            (p.home_monitor_key.clone(), p.absolute_x, p.absolute_y)
        };
        let work_home = ("DISPLAY1".to_owned(), 241, -31);
        let games_home = ("DISPLAY2".to_owned(), 2200, -31);
        assert_eq!(spot(&mgr, "work"), work_home);
        assert_eq!(spot(&mgr, "games"), games_home);

        // A settings change that leaves the monitors alone, even when it is
        // reported with another folder size.
        mgr.update_monitors(&both, TILE_W + 40, TILE_H + 40);
        assert_eq!(spot(&mgr, "work"), work_home);

        // Unplugging the second monitor moves only the folder that was on it.
        mgr.update_monitors(std::slice::from_ref(&m1), TILE_W, TILE_H);
        assert_eq!(spot(&mgr, "work"), work_home);
        assert!(mgr.get_placement("games").unwrap().is_displaced);
        mgr.update_monitors(&both, TILE_W, TILE_H);
        assert_eq!(spot(&mgr, "games"), games_home);

        // A smaller resolution fits the folder in; the old one brings it back.
        let small = MonitorDescriptor {
            bounds: RectInt::new(0, 0, 1280, 720),
            work_area: RectInt::new(0, 0, 1280, 680),
            ..m1.clone()
        };
        mgr.update_monitors(&[small], TILE_W, TILE_H);
        assert_eq!(mgr.get_placement("work").unwrap().absolute_y, 0);
        mgr.update_monitors(&both, TILE_W, TILE_H);
        assert_eq!(spot(&mgr, "work"), work_home);

        // A spot on no screen at all is brought back onto the primary one.
        mgr.set_position("work", 9000, 300, &both, TILE_W, TILE_H, true);
        assert_eq!(
            spot(&mgr, "work"),
            ("DISPLAY1".to_owned(), 1920 - TILE_W, 300)
        );
    }

    #[test]
    fn three_monitors_reorder_and_primary_swap() {
        let mut mgr = MonitorDisplacementManager::new();
        let m1 = monitor1();
        let m2 = monitor2();
        let m3 = monitor3();
        let all_three = [m3.clone(), m1.clone(), m2.clone()];

        let p3 = mgr.register_folder("code", Some(&m3.key), 0.5, 0.5, &all_three, TILE_W, TILE_H);
        assert!(!p3.is_displaced);
        assert!(
            p3.absolute_x < 0,
            "Placed on left monitor (negative coordinates)"
        );

        // Swap primary from Monitor1 to Monitor2.
        let swapped = [
            MonitorDescriptor {
                is_primary: false,
                ..m1
            },
            MonitorDescriptor {
                is_primary: true,
                ..m2
            },
            m3,
        ];

        mgr.update_monitors(&swapped, TILE_W, TILE_H);
        let p = mgr.get_placement("code").unwrap();
        assert!(!p.is_displaced);
        assert!(
            p.absolute_x < 0,
            "Left monitor position remains stable across primary swap"
        );
    }

    #[test]
    fn move_to_monitor_updates_home_and_repositions() {
        let mut mgr = MonitorDisplacementManager::new();
        let m1 = monitor1();
        let m2 = monitor2();
        let monitors = [m1.clone(), m2.clone()];

        let p = mgr.register_folder("media", Some(&m1.key), 0.5, 0.5, &monitors, TILE_W, TILE_H);
        assert_eq!(p.home_monitor_key, m1.key);

        let moved = mgr.move_to_monitor("media", &m2.key, &monitors, TILE_W, TILE_H);
        assert!(moved);
        let p = mgr.get_placement("media").unwrap();
        assert_eq!(p.home_monitor_key, m2.key);
        assert!(!p.is_displaced);
        assert!(p.absolute_x >= 1920);
    }

    #[test]
    fn unregister_folder_forgets_only_the_deleted_folder() {
        let mut mgr = MonitorDisplacementManager::new();
        let m1 = monitor1();
        let monitors = [m1.clone()];

        mgr.register_folder("work", Some(&m1.key), 0.5, 0.5, &monitors, TILE_W, TILE_H);
        mgr.register_folder("games", Some(&m1.key), 0.2, 0.2, &monitors, TILE_W, TILE_H);

        assert!(mgr.unregister_folder("work"));

        assert!(mgr.get_placement("work").is_none());
        assert!(mgr.get_placement("games").is_some());
        assert!(!mgr.unregister_folder("work"));
    }

    #[test]
    fn home_defaults_to_the_primary_monitor_when_missing_or_blank() {
        let mut mgr = MonitorDisplacementManager::new();
        let monitors = [monitor2(), monitor3(), monitor1()];

        let p = mgr.register_folder("a", None, 0.5, 0.5, &monitors, TILE_W, TILE_H);
        assert_eq!(p.home_monitor_key, "DISPLAY1");
        let p = mgr.register_folder("b", Some("   "), 0.5, 0.5, &monitors, TILE_W, TILE_H);
        assert_eq!(p.home_monitor_key, "DISPLAY1");
        // Without any primary, the first monitor in the list is the fallback.
        let p = mgr.register_folder("c", Some(""), 0.5, 0.5, &monitors[..2], TILE_W, TILE_H);
        assert_eq!(p.home_monitor_key, "DISPLAY2");
    }

    #[test]
    fn folder_ids_are_matched_case_insensitively() {
        let mut mgr = MonitorDisplacementManager::new();
        let m1 = monitor1();
        let monitors = [m1.clone()];
        mgr.register_folder("Work", Some(&m1.key), 0.5, 0.5, &monitors, TILE_W, TILE_H);

        assert!(mgr.get_placement("work").is_some());
        assert!(mgr.move_to_monitor("WORK", &m1.key, &monitors, TILE_W, TILE_H));
        assert!(mgr.unregister_folder("wOrK"));
        assert_eq!(mgr.placements().count(), 0);
    }

    #[test]
    fn unknown_folders_and_monitors_are_ignored() {
        let mut mgr = MonitorDisplacementManager::new();
        let m1 = monitor1();
        let monitors = [m1.clone()];
        mgr.update_monitors(&[], TILE_W, TILE_H); // no-op, does not panic
        mgr.set_position("missing", 1, 2, &monitors, TILE_W, TILE_H, false);
        assert!(!mgr.move_to_monitor("missing", &m1.key, &monitors, TILE_W, TILE_H));

        mgr.register_folder("work", Some(&m1.key), 0.5, 0.5, &monitors, TILE_W, TILE_H);
        assert!(!mgr.move_to_monitor("work", "NOPE", &monitors, TILE_W, TILE_H));
        let before = mgr.get_placement("work").unwrap().clone();
        mgr.set_position("work", 100, 100, &[], TILE_W, TILE_H, false);
        assert_eq!(mgr.get_placement("work").unwrap(), &before); // untouched: no monitor at all
    }
}
