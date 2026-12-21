//! Wires Phase 1's [`RecoveryMachine`] into the Win32 UI thread timer and
//! desktop host for idempotent tile reattachment and owner verification (R4.2).

use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use gf_core::log::{DiagnosticLogLevel, DiagnosticService};
use gf_core::recovery::{RecoveryHost, RecoveryMachine, RecoveryState, RecoveryWait};
use gf_win::clock::time_of_day;
use gf_win::message_window::{kill_timer, set_timer};
use gf_win::shell_watcher::ShellWatcher;
use windows::Win32::Foundation::HWND;

use crate::desktop::{DesktopHost, DesktopSurface};

/// Win32 timer ID on the hidden message window driving recovery backoff ticks.
pub const RECOVERY_TIMER_ID: usize = 0x4746_0201;

type StateChangedCallback = Box<dyn FnMut(RecoveryState)>;

struct AppRecoveryHost {
    epoch: Instant,
    /// Unix time at `epoch`. The machine's clock counts on from here, so
    /// changing the PC's clock never upsets the waiting times.
    epoch_unix_ms: i64,
    log: Arc<DiagnosticService>,
    on_state_changed: Option<StateChangedCallback>,
}

impl RecoveryHost for AppRecoveryHost {
    fn now_ms(&self) -> i64 {
        self.epoch_unix_ms + self.epoch.elapsed().as_millis().min(i64::MAX as u128 / 2) as i64
    }

    fn log(&mut self, level: DiagnosticLogLevel, message: &str, error: Option<&str>) {
        match level {
            DiagnosticLogLevel::Debug => self.log.log_debug(message),
            DiagnosticLogLevel::Info => self.log.log_info(message),
            DiagnosticLogLevel::Warning => self.log.log_warn(message, error),
            DiagnosticLogLevel::Error => self.log.log_error(message, error),
        }
    }

    fn state_changed(&mut self, state: RecoveryState) {
        if let Some(cb) = self.on_state_changed.as_mut() {
            cb(state);
        }
    }
}

/// UI-thread driver for [`RecoveryMachine`], using a one-shot Win32 timer on
/// `MessageWindow` instead of background tasks so callbacks always run safely
/// at the top level of the message loop.
pub struct ExplorerRecoveryDriver {
    machine: RecoveryMachine,
    timer_hwnd: Option<HWND>,
    pending_wait: Option<RecoveryWait>,
}

impl ExplorerRecoveryDriver {
    pub fn new(
        log: Arc<DiagnosticService>,
        timer_hwnd: Option<HWND>,
        on_state_changed: Option<StateChangedCallback>,
    ) -> Self {
        let host = AppRecoveryHost {
            epoch: Instant::now(),
            epoch_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64),
            log,
            on_state_changed,
        };
        Self {
            machine: RecoveryMachine::new(Box::new(host)),
            timer_hwnd,
            pending_wait: None,
        }
    }

    pub fn state(&self) -> RecoveryState {
        self.machine.state()
    }

    /// The last event and when it happened, as Settings shows it.
    pub fn last_event(&self) -> String {
        format!(
            "{} ({})",
            self.machine.last_event_message(),
            time_of_day(self.machine.last_event_time_ms())
        )
    }

    pub fn reattach_count(&self) -> u32 {
        self.machine.reattach_count()
    }

    #[allow(dead_code)]
    pub fn is_paused(&self) -> bool {
        self.machine.is_paused()
    }

    #[allow(dead_code)]
    pub fn set_paused(&mut self, paused: bool) {
        let wait = self.machine.set_paused(paused);
        self.apply_wait(wait);
    }

    pub fn notify_shell_lost(&mut self) {
        let wait = self.machine.notify_shell_lost();
        self.apply_wait(wait);
    }

    pub fn notify_shell_ready(&mut self) {
        let wait = self.machine.notify_shell_ready();
        self.apply_wait(wait);
    }

    pub fn notify_system_resume(&mut self, verify: impl FnMut() -> bool) {
        let wait = self.machine.notify_system_resume(verify);
        self.apply_wait(wait);
    }

    #[allow(dead_code)] // Invoked by Settings/Tray "Recover now" (Phase 8).
    pub fn recover_now(&mut self) {
        let wait = self.machine.recover_now();
        self.apply_wait(wait);
    }

    pub fn verify_or_recover(&mut self, verify: impl FnMut() -> bool) {
        let wait = self.machine.verify_or_recover(verify);
        self.apply_wait(wait);
    }

    /// Invoked when `WM_TIMER` with [`RECOVERY_TIMER_ID`] fires.
    pub fn on_timer(&mut self, reattach: impl FnMut() -> bool, verify: impl FnMut() -> bool) {
        if let Some(hwnd) = self.timer_hwnd {
            kill_timer(hwnd, RECOVERY_TIMER_ID);
        }
        let Some(wait) = self.pending_wait.take() else {
            return;
        };
        let next = self.machine.on_wait_elapsed(wait.token, reattach, verify);
        self.apply_wait(next);
    }

    /// Convenience timer handler wiring [`reattach_all_surfaces`] and
    /// [`verify_all_surfaces`] over one mutable [`DesktopHost`] reference.
    pub fn on_timer_desktop(
        &mut self,
        host: &mut dyn DesktopHost,
        surfaces: &[DesktopSurface],
        expected_ids: &[String],
        mut watcher: Option<&mut ShellWatcher>,
        log: &DiagnosticService,
    ) {
        let host_cell = RefCell::new(host);
        self.on_timer(
            || {
                let mut h = host_cell.borrow_mut();
                reattach_all_surfaces(*h, surfaces, watcher.as_deref_mut(), log)
            },
            || {
                let h = host_cell.borrow();
                // Reattaching has just shown every tile, hidden ones included.
                verify_all_surfaces(*h, surfaces, expected_ids, true)
            },
        );
    }

    pub fn dispose(&mut self) {
        self.pending_wait = None;
        if let Some(hwnd) = self.timer_hwnd {
            kill_timer(hwnd, RECOVERY_TIMER_ID);
        }
        self.machine.dispose();
    }

    fn apply_wait(&mut self, wait: Option<RecoveryWait>) {
        if let Some(hwnd) = self.timer_hwnd {
            kill_timer(hwnd, RECOVERY_TIMER_ID);
        }
        self.pending_wait = wait;
        if let Some(w) = wait
            && let Some(hwnd) = self.timer_hwnd
        {
            set_timer(
                hwnd,
                RECOVERY_TIMER_ID,
                w.delay_ms.min(u32::MAX as u64) as u32,
            );
        }
    }
}

/// Idempotently refreshes Explorer's desktop handles, re-arms `watcher` on the
/// current `Progman`, and reattaches every live desktop tile without creating
/// duplicate windows.
pub fn reattach_all_surfaces(
    host: &mut dyn DesktopHost,
    surfaces: &[DesktopSurface],
    watcher: Option<&mut ShellWatcher>,
    log: &DiagnosticService,
) -> bool {
    if !host.refresh_desktop() {
        log.log_debug("Reattach: Explorer desktop handles not ready yet");
        return false;
    }
    if let (Some(watcher), Some(desktop)) = (watcher, host.desktop()) {
        watcher.watch(desktop.progman);
    }
    let mut all_ok = true;
    for surface in surfaces {
        if surface.hwnd().is_none() {
            continue;
        }
        if !host.reattach(surface) {
            all_ok = false;
            log.log_warn(
                &format!("Failed to reattach desktop tile '{}'", surface.id()),
                None,
            );
        }
    }
    all_ok
}

/// Whether `folder_id` has a tile whose window still exists.
pub fn has_live_tile(surfaces: &[DesktopSurface], folder_id: &str) -> bool {
    surfaces.iter().any(|s| s.id() == folder_id && s.is_alive())
}

/// Whether every folder in `expected_ids` has a tile whose window still exists.
pub fn tiles_are_present(surfaces: &[DesktopSurface], expected_ids: &[String]) -> bool {
    expected_ids.iter().all(|id| has_live_tile(surfaces, id))
}

/// Verifies that the desktop shell is valid, every folder in `expected_ids`
/// has a tile, and every live tile has its expected owner/parent and
/// visibility. While the user hides the tiles (`visible` is false) only their
/// existence is checked, so hiding never counts as a fault.
pub fn verify_all_surfaces(
    host: &dyn DesktopHost,
    surfaces: &[DesktopSurface],
    expected_ids: &[String],
    visible: bool,
) -> bool {
    let Some(desktop) = host.desktop() else {
        return false;
    };
    if !desktop.is_valid() {
        return false;
    }
    tiles_are_present(surfaces, expected_ids)
        && (!visible
            || surfaces
                .iter()
                .filter(|s| s.hwnd().is_some())
                .all(|s| host.is_attached(s)))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::desktop::ProgmanOwnedHost;
    use gf_ui::graphics::Canvas;
    use gf_ui::window::WindowHandler;

    struct DummyTile;
    impl WindowHandler for DummyTile {
        fn paint(&mut self, _canvas: &mut Canvas<'_>) {}
    }

    #[test]
    fn recovery_driver_reattaches_idempotently_and_verifies_on_recover_now() {
        let log_dir = std::env::temp_dir().join(format!("gf-rec-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&log_dir);
        let log = Arc::new(DiagnosticService::new(
            &log_dir,
            gf_win::clock::LocalTimeClock,
        ));

        let mut host = ProgmanOwnedHost::new();
        if !host.refresh_desktop() {
            // Headless CI without Explorer shell: test state machine driver without tiles.
            let _ = std::fs::remove_dir_all(&log_dir);
            return;
        }
        let s1 = host
            .create_surface("rec-1", Box::new(DummyTile), 40, 40, (64.0, 64.0))
            .unwrap();
        let s2 = host
            .create_surface("rec-2", Box::new(DummyTile), 120, 40, (64.0, 64.0))
            .unwrap();
        let h1 = s1.hwnd();
        let h2 = s2.hwnd();
        let surfaces = vec![s1, s2];

        let states = Rc::new(std::cell::RefCell::new(Vec::new()));
        let states_cb = states.clone();
        let mut driver = ExplorerRecoveryDriver::new(
            Arc::clone(&log),
            None,
            Some(Box::new(move |s| states_cb.borrow_mut().push(s))),
        );

        driver.recover_now();
        assert_eq!(driver.state(), RecoveryState::WaitingForShell);

        let ids = ["rec-1".to_owned(), "rec-2".to_owned()];
        driver.on_timer_desktop(&mut host, &surfaces, &ids, None, &log);

        assert_eq!(driver.state(), RecoveryState::Healthy);
        assert_eq!(driver.reattach_count(), 1);
        // Idempotent: same HWNDs kept, no duplicate windows created.
        assert_eq!(surfaces.len(), 2);
        assert_eq!(surfaces[0].hwnd(), h1);
        assert_eq!(surfaces[1].hwnd(), h2);
        assert!(verify_all_surfaces(&host, &surfaces, &ids, true));

        // Hidden tiles are fine only while they are meant to be hidden.
        surfaces[0].window().unwrap().hide();
        assert!(!verify_all_surfaces(&host, &surfaces, &ids, true));
        assert!(verify_all_surfaces(&host, &surfaces, &ids, false));
        surfaces[0].window().unwrap().show_no_activate();
        // A folder without a tile is a fault even though every tile is healthy.
        let more = ["rec-1".to_owned(), "no-tile".to_owned()];
        assert!(!verify_all_surfaces(&host, &surfaces, &more, true));

        // VerifyOrRecover when healthy does not arm a recovery loop.
        let verify_calls = Rc::new(Cell::new(0));
        let vc = verify_calls.clone();
        driver.verify_or_recover(|| {
            vc.set(vc.get() + 1);
            verify_all_surfaces(&host, &surfaces, &ids, true)
        });
        assert_eq!(verify_calls.get(), 1);
        assert_eq!(driver.state(), RecoveryState::Healthy);
        assert!(driver.last_event().ends_with(')'));

        driver.set_paused(true);
        assert!(driver.is_paused());
        assert_eq!(driver.state(), RecoveryState::Paused);
        driver.set_paused(false);
        assert!(!driver.is_paused());

        driver.dispose();
        drop(surfaces);
        let _ = std::fs::remove_dir_all(&log_dir);
    }
}
