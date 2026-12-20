//! Multi-monitor change service and desktop tile displacement wiring.
//!
//! Ports `App/Services/MonitorService.cs` (300 ms debounced refresh over
//! `gf_win::monitors::enumerate_monitors`) and the `OnMonitorsChanged` wiring
//! from `App/Poc/PocController.cs` using
//! `gf_core::layout::MonitorDisplacementManager`.

use std::sync::Arc;

use gf_core::layout::{
    FolderPlacement, MonitorDescriptor, MonitorDisplacementManager, PositionMath, RectInt,
};
use gf_core::log::DiagnosticService;
use gf_win::message_window::{kill_timer, set_timer};
use gf_win::monitors::enumerate_monitors;
use windows::Win32::Foundation::HWND;

use crate::desktop::{DesktopHost, DesktopSurface};

/// Win32 timer identifier on the hidden message window for debouncing display
/// change notifications.
pub const MONITOR_DEBOUNCE_TIMER_ID: usize = 0x4746_0202;

/// Coalesces bursts of `WM_DISPLAYCHANGE` / `WM_DPICHANGED` / `WM_SETTINGCHANGE`
/// notifications, matching `MonitorService.cs` (`300 ms`).
pub const MONITOR_DEBOUNCE_MS: u32 = 300;

type MonitorEnumerator = Box<dyn Fn() -> Vec<MonitorDescriptor>>;

/// Tracks active monitors and debounces display/DPI/setting notifications.
pub struct MonitorService {
    cached_monitors: Vec<MonitorDescriptor>,
    timer_hwnd: Option<HWND>,
    timer_armed: bool,
    log: Arc<DiagnosticService>,
    enumerator: MonitorEnumerator,
}

impl MonitorService {
    /// Creates the service and performs an immediate monitor enumeration.
    pub fn new(timer_hwnd: Option<HWND>, log: Arc<DiagnosticService>) -> Self {
        Self::with_enumerator(timer_hwnd, log, Box::new(enumerate_monitors))
    }

    /// Creates the service with a custom enumerator (for deterministic tests).
    pub fn with_enumerator(
        timer_hwnd: Option<HWND>,
        log: Arc<DiagnosticService>,
        enumerator: MonitorEnumerator,
    ) -> Self {
        let mut service = Self {
            cached_monitors: Vec::new(),
            timer_hwnd,
            timer_armed: false,
            log,
            enumerator,
        };
        service.refresh_monitors();
        service
    }

    /// Returns the most recently enumerated list of monitors.
    pub fn monitors(&self) -> &[MonitorDescriptor] {
        &self.cached_monitors
    }

    /// Returns the primary monitor, matching `MonitorService.PrimaryMonitor`.
    pub fn primary_monitor(&self) -> MonitorDescriptor {
        self.cached_monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| self.cached_monitors.first())
            .cloned()
            .unwrap_or_else(|| MonitorDescriptor {
                key: "PRIMARY".to_owned(),
                name: "Primary Display".to_owned(),
                bounds: RectInt::new(0, 0, 1920, 1080),
                work_area: RectInt::new(0, 0, 1920, 1040),
                is_primary: true,
                dpi_scale: 1.0,
            })
    }

    /// Schedules a debounced monitor refresh (300 ms), resetting any pending
    /// timer so rapid bursts collapse into a single enumeration.
    pub fn notify_display_changed(&mut self) {
        self.cancel_timer();
        if let Some(hwnd) = self.timer_hwnd {
            set_timer(hwnd, MONITOR_DEBOUNCE_TIMER_ID, MONITOR_DEBOUNCE_MS);
        }
        self.timer_armed = true;
    }

    /// Handles a `WM_TIMER` tick on the hidden message window. Returns the
    /// refreshed monitor list when the debounce timer fires.
    pub fn on_timer(&mut self, timer_id: usize) -> Option<&[MonitorDescriptor]> {
        if timer_id != MONITOR_DEBOUNCE_TIMER_ID || !self.timer_armed {
            return None;
        }
        self.cancel_timer();
        Some(self.refresh_monitors())
    }

    /// Immediately enumerates monitors, updates the cache, and logs the summary
    /// using the exact message format of `MonitorService.cs`.
    pub fn refresh_monitors(&mut self) -> &[MonitorDescriptor] {
        let list = (self.enumerator)();
        let keys: Vec<&str> = list.iter().map(|m| m.key.as_str()).collect();
        self.log.log_info(&format!(
            "Monitors refreshed: {} active monitor(s) detected: [{}]",
            list.len(),
            keys.join(", ")
        ));
        self.cached_monitors = list;
        &self.cached_monitors
    }

    /// Cancels any pending debounce timer.
    pub fn dispose(&mut self) {
        self.cancel_timer();
    }

    fn cancel_timer(&mut self) {
        if let Some(hwnd) = self.timer_hwnd {
            kill_timer(hwnd, MONITOR_DEBOUNCE_TIMER_ID);
        }
        self.timer_armed = false;
    }
}

impl Drop for MonitorService {
    fn drop(&mut self) {
        self.cancel_timer();
    }
}

/// Registers a folder tile with [`MonitorDisplacementManager`], mirroring
/// `PocController.CreateTile`: finds the monitor containing the tile centre
/// (or falls back to `primary`) and stores its work-area-relative coordinates.
pub fn register_folder_placement(
    displacement: &mut MonitorDisplacementManager,
    folder_id: &str,
    x: i32,
    y: i32,
    tile_size_px: (i32, i32),
    monitors: &[MonitorDescriptor],
    primary: &MonitorDescriptor,
) -> FolderPlacement {
    let (tile_w, tile_h) = tile_size_px;
    let cx = x + tile_w / 2;
    let cy = y + tile_h / 2;
    let home = monitors
        .iter()
        .find(|m| {
            cx >= m.bounds.left
                && cx < m.bounds.right()
                && cy >= m.bounds.top
                && cy < m.bounds.bottom()
        })
        .unwrap_or(primary);
    let (rel_x, rel_y) = PositionMath::to_relative(x, y, home.work_area, tile_w, tile_h);
    displacement.register_folder(
        folder_id,
        Some(&home.key),
        rel_x,
        rel_y,
        monitors,
        tile_w,
        tile_h,
    )
}

/// Applies an updated monitor topology to all tracked desktop surfaces:
/// recalculates every placement via [`MonitorDisplacementManager::update_monitors`]
/// and moves each surface via [`DesktopHost::move_surface`].
pub fn apply_monitors_changed(
    displacement: &mut MonitorDisplacementManager,
    monitors: &[MonitorDescriptor],
    tile_w: i32,
    tile_h: i32,
    host: &dyn DesktopHost,
    surfaces: &[DesktopSurface],
) {
    displacement.update_monitors(monitors, tile_w, tile_h);
    for surface in surfaces {
        if let Some(placement) = displacement.get_placement(surface.id()) {
            host.move_surface(surface, placement.absolute_x, placement.absolute_y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use gf_core::log::TimestampClock;
    use gf_ui::window::{WindowHandler, WindowOptions};
    use gf_win::desktop::DesktopWindows;
    use gf_win::message_window::MessageWindow;

    use crate::desktop::DesktopError;

    struct FixedClock;
    impl TimestampClock for FixedClock {
        fn timestamp(&self) -> String {
            "2026-01-01 00:00:00.000".to_owned()
        }
    }

    struct StubHost {
        moves: RefCell<Vec<(String, i32, i32)>>,
    }

    impl StubHost {
        fn new() -> Self {
            Self {
                moves: RefCell::new(Vec::new()),
            }
        }
    }

    impl DesktopHost for StubHost {
        fn name(&self) -> &'static str {
            "stub"
        }
        fn desktop(&self) -> Option<DesktopWindows> {
            None
        }
        fn refresh_desktop(&mut self) -> bool {
            true
        }
        fn create_surface(
            &mut self,
            id: &str,
            handler: Box<dyn WindowHandler>,
            x: i32,
            y: i32,
            size_dips: (f32, f32),
        ) -> Result<DesktopSurface, DesktopError> {
            let mut opts = WindowOptions::new("stub", x, y, size_dips.0, size_dips.1);
            opts.ex_style = windows::Win32::UI::WindowsAndMessaging::WS_EX_TOOLWINDOW
                | windows::Win32::UI::WindowsAndMessaging::WS_EX_NOACTIVATE;
            let win = gf_ui::window::LayeredWindow::new_boxed(opts, handler)?;
            Ok(DesktopSurface::from_window(id.to_owned(), win))
        }
        fn reattach(&mut self, _surface: &DesktopSurface) -> bool {
            true
        }
        fn move_surface(&self, surface: &DesktopSurface, x: i32, y: i32) {
            self.moves
                .borrow_mut()
                .push((surface.id().to_owned(), x, y));
            if let Some(win) = surface.window() {
                let _ = win.set_position(x, y);
            }
        }
        fn is_attached(&self, _surface: &DesktopSurface) -> bool {
            true
        }
    }

    struct EmptyHandler;
    impl WindowHandler for EmptyHandler {
        fn paint(&mut self, _canvas: &mut gf_ui::graphics::Canvas<'_>) {}
    }

    fn make_monitor(key: &str, x: i32, is_primary: bool) -> MonitorDescriptor {
        MonitorDescriptor {
            key: key.to_owned(),
            name: if is_primary {
                "Display 1 (Primary)".to_owned()
            } else {
                "Display 2".to_owned()
            },
            bounds: RectInt::new(x, 0, 1920, 1080),
            work_area: RectInt::new(x, 0, 1920, 1040),
            is_primary,
            dpi_scale: 1.0,
        }
    }

    #[test]
    fn debounce_coalesces_display_changes_and_refreshes_on_timer() {
        let dir = std::env::temp_dir().join(format!(
            "gf-mon-debounce-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let log = Arc::new(DiagnosticService::new(&dir, FixedClock));
        let msg_win = MessageWindow::create().expect("message window");

        let count = Arc::new(AtomicUsize::new(0));
        let topology = Arc::new(Mutex::new(vec![make_monitor("DISPLAY1", 0, true)]));
        let count_cb = Arc::clone(&count);
        let topo_cb = Arc::clone(&topology);

        let mut service = MonitorService::with_enumerator(
            Some(msg_win.hwnd()),
            log,
            Box::new(move || {
                count_cb.fetch_add(1, Ordering::SeqCst);
                topo_cb.lock().unwrap().clone()
            }),
        );
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(service.monitors().len(), 1);

        // Multiple display-change bursts before the timer fires coalesce.
        topology
            .lock()
            .unwrap()
            .push(make_monitor("DISPLAY2", 1920, false));
        service.notify_display_changed();
        service.notify_display_changed();
        service.notify_display_changed();
        assert_eq!(count.load(Ordering::SeqCst), 1);

        // Unrelated timer IDs are ignored.
        assert!(service.on_timer(0xDEAD).is_none());
        assert_eq!(count.load(Ordering::SeqCst), 1);

        // Firing the debounce timer enumerates once and updates cache.
        let updated = service
            .on_timer(MONITOR_DEBOUNCE_TIMER_ID)
            .expect("refreshed");
        assert_eq!(updated.len(), 2);
        assert_eq!(count.load(Ordering::SeqCst), 2);
        // Second tick without a new notification is a no-op.
        assert!(service.on_timer(MONITOR_DEBOUNCE_TIMER_ID).is_none());
        assert_eq!(count.load(Ordering::SeqCst), 2);

        service.dispose();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unplugging_secondary_monitor_displaces_and_reconnect_restores_tile() {
        let primary = make_monitor("DISPLAY1", 0, true);
        let secondary = make_monitor("DISPLAY2", 1920, false);
        let both = vec![primary.clone(), secondary.clone()];
        let primary_only = vec![primary.clone()];

        let mut displacement = MonitorDisplacementManager::new();
        let initial = register_folder_placement(
            &mut displacement,
            "work",
            2200,
            240,
            (100, 100),
            &both,
            &primary,
        );
        assert!(!initial.is_displaced);
        assert_eq!(initial.home_monitor_key, "DISPLAY2");
        assert!(initial.absolute_x >= 1920);
        let home_pos = (initial.absolute_x, initial.absolute_y);

        let mut host = StubHost::new();
        let surface = host
            .create_surface(
                "work",
                Box::new(EmptyHandler),
                initial.absolute_x,
                initial.absolute_y,
                (100.0, 100.0),
            )
            .expect("surface");
        let surfaces = vec![surface];

        // Secondary monitor unplugged → displaced onto primary monitor.
        apply_monitors_changed(&mut displacement, &primary_only, 100, 100, &host, &surfaces);
        let displaced = displacement.get_placement("work").unwrap();
        assert!(displaced.is_displaced);
        assert!(displaced.absolute_x < 1920);
        assert_eq!(
            host.moves
                .borrow()
                .last()
                .map(|(id, x, y)| (id.as_str(), *x, *y)),
            Some(("work", displaced.absolute_x, displaced.absolute_y))
        );

        // Secondary monitor reconnected → restored back to its home position.
        apply_monitors_changed(&mut displacement, &both, 100, 100, &host, &surfaces);
        let restored = displacement.get_placement("work").unwrap();
        assert!(!restored.is_displaced);
        assert_eq!((restored.absolute_x, restored.absolute_y), home_pos);
        assert_eq!(
            host.moves
                .borrow()
                .last()
                .map(|(id, x, y)| (id.as_str(), *x, *y)),
            Some(("work", home_pos.0, home_pos.1))
        );
    }
}
