//! Tests for the R1.11 recovery state machine: the C# event sequences, logs
//! and the backoff/timing rules with an injected clock.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
struct LogEntry {
    level: DiagnosticLogLevel,
    message: String,
    error: Option<String>,
}

#[derive(Default)]
struct Recording {
    now_ms: i64,
    logs: Vec<LogEntry>,
    state_changes: Vec<RecoveryState>,
}

#[derive(Clone)]
struct TestHost(Rc<RefCell<Recording>>);

impl TestHost {
    fn new(now_ms: i64) -> Self {
        Self(Rc::new(RefCell::new(Recording {
            now_ms,
            ..Recording::default()
        })))
    }

    fn advance(&self, delta_ms: i64) {
        self.0.borrow_mut().now_ms += delta_ms;
    }

    fn set_now(&self, now_ms: i64) {
        self.0.borrow_mut().now_ms = now_ms;
    }

    fn now(&self) -> i64 {
        self.0.borrow().now_ms
    }

    fn logs(&self) -> Vec<LogEntry> {
        self.0.borrow().logs.clone()
    }

    fn log_messages(&self) -> Vec<String> {
        self.0
            .borrow()
            .logs
            .iter()
            .map(|entry| entry.message.clone())
            .collect()
    }

    fn state_changes(&self) -> Vec<RecoveryState> {
        self.0.borrow().state_changes.clone()
    }

    fn machine(&self) -> RecoveryMachine {
        RecoveryMachine::new(Box::new(self.clone()))
    }
}

impl RecoveryHost for TestHost {
    fn now_ms(&self) -> i64 {
        self.0.borrow().now_ms
    }

    fn log(&mut self, level: DiagnosticLogLevel, message: &str, error: Option<&str>) {
        self.0.borrow_mut().logs.push(LogEntry {
            level,
            message: message.to_owned(),
            error: error.map(str::to_owned),
        });
    }

    fn state_changed(&mut self, state: RecoveryState) {
        self.0.borrow_mut().state_changes.push(state);
    }
}

fn info(message: &str) -> LogEntry {
    LogEntry {
        level: DiagnosticLogLevel::Info,
        message: message.to_owned(),
        error: None,
    }
}

fn warn(message: &str) -> LogEntry {
    LogEntry {
        level: DiagnosticLogLevel::Warning,
        message: message.to_owned(),
        error: None,
    }
}

#[test]
fn new_starts_healthy_with_initialized_event_and_state_names() {
    let host = TestHost::new(5_000);
    let machine = host.machine();
    assert_eq!(machine.state(), RecoveryState::Healthy);
    assert_eq!(machine.last_event_message(), "Initialized");
    assert_eq!(machine.last_event_time_ms(), 5_000);
    assert_eq!(machine.reattach_count(), 0);
    assert!(!machine.is_paused());
    assert!(!machine.is_shutting_down());
    assert!(host.logs().is_empty());
    assert!(host.state_changes().is_empty());

    for (state, name) in [
        (RecoveryState::Healthy, "Healthy"),
        (RecoveryState::ShellLost, "ShellLost"),
        (RecoveryState::WaitingForShell, "WaitingForShell"),
        (RecoveryState::Reattaching, "Reattaching"),
        (RecoveryState::Verifying, "Verifying"),
        (RecoveryState::Failed, "Failed"),
        (RecoveryState::Paused, "Paused"),
    ] {
        assert_eq!(state.to_string(), name);
        assert_eq!(state.name(), name);
    }
}

#[test]
fn shell_lost_records_the_event_and_arms_the_250ms_timer() {
    let host = TestHost::new(1_000);
    let mut machine = host.machine();
    let wait = machine.notify_shell_lost().expect("loop should start");
    assert_eq!(wait.delay_ms, 250);
    assert_eq!(wait.token, 1);
    assert_eq!(machine.state(), RecoveryState::WaitingForShell);
    assert_eq!(
        machine.last_event_message(),
        "Shell lost (Progman destroyed)"
    );
    assert_eq!(machine.last_event_time_ms(), 1_000);
    assert_eq!(
        host.state_changes(),
        [RecoveryState::ShellLost, RecoveryState::WaitingForShell]
    );
    assert_eq!(
        host.logs(),
        [
            info("[ExplorerRecovery] Shell lost (Progman destroyed)"),
            info("Recovery state changed to: ShellLost"),
            info("Recovery state changed to: WaitingForShell"),
        ]
    );
}

#[test]
fn record_event_updates_message_time_and_logs() {
    let host = TestHost::new(2_000);
    let mut machine = host.machine();
    host.advance(250);
    machine.record_event("Startup complete, desktop ready");
    assert_eq!(
        machine.last_event_message(),
        "Startup complete, desktop ready"
    );
    assert_eq!(machine.last_event_time_ms(), 2_250);
    assert_eq!(
        host.logs(),
        [info("[ExplorerRecovery] Startup complete, desktop ready")]
    );
    assert!(host.state_changes().is_empty());
    assert_eq!(machine.state(), RecoveryState::Healthy);
}

#[test]
fn shell_ready_arms_the_100ms_immediate_timer() {
    let host = TestHost::new(3_000);
    let mut machine = host.machine();
    let wait = machine.notify_shell_ready().expect("loop should start");
    assert_eq!(wait.delay_ms, 100);
    assert_eq!(machine.state(), RecoveryState::WaitingForShell);
    assert_eq!(
        machine.last_event_message(),
        "Shell ready signal received (TaskbarCreated)"
    );
    assert_eq!(machine.last_event_time_ms(), 3_000);
    assert_eq!(host.state_changes(), [RecoveryState::WaitingForShell]);
    assert_eq!(
        host.logs(),
        [
            info("[ExplorerRecovery] Shell ready signal received (TaskbarCreated)"),
            info("Recovery state changed to: WaitingForShell"),
        ]
    );
}

#[test]
fn recover_now_arms_the_immediate_loop_and_only_shutdown_blocks_it() {
    let host = TestHost::new(0);
    let mut machine = host.machine();
    let wait = machine.recover_now().expect("manual recovery starts");
    assert_eq!(wait.delay_ms, 100);
    assert_eq!(machine.state(), RecoveryState::WaitingForShell);
    assert_eq!(machine.last_event_message(), "Manual recovery requested");
    assert_eq!(host.state_changes(), [RecoveryState::WaitingForShell]);
    assert_eq!(
        host.logs(),
        [
            info("[ExplorerRecovery] Manual recovery requested"),
            info("Recovery state changed to: WaitingForShell"),
        ]
    );

    // RecoverNow has no pause guard, unlike the pause flag on the others.
    assert_eq!(machine.set_paused(true), None);
    assert!(machine.is_paused());
    assert_eq!(machine.state(), RecoveryState::Paused);
    let wait = machine.recover_now().expect("recover now ignores pause");
    assert_eq!(wait.delay_ms, 100);
    assert_eq!(machine.state(), RecoveryState::WaitingForShell);
    assert!(machine.is_paused());

    machine.dispose();
    let before = host.logs();
    assert_eq!(machine.recover_now(), None);
    assert_eq!(host.logs(), before);
    assert_eq!(machine.state(), RecoveryState::WaitingForShell);
}

#[test]
fn pause_cancels_the_timer_and_resume_restarts_the_loop() {
    let host = TestHost::new(1_000);
    let mut machine = host.machine();
    let wait = machine.notify_shell_lost().unwrap();
    let calls = Rc::new(Cell::new(0u32));
    let reattach_calls = Rc::clone(&calls);
    let verify_calls = Rc::clone(&calls);

    // Pausing twice is a no-op the second time.
    assert_eq!(machine.set_paused(true), None);
    assert!(machine.is_paused());
    assert_eq!(machine.state(), RecoveryState::Paused);
    assert_eq!(machine.last_event_message(), "Paused by user");
    let logs_after_pause = host.logs();
    let tail: Vec<LogEntry> = logs_after_pause[logs_after_pause.len() - 2..].to_vec();
    assert_eq!(
        tail,
        [
            info("[ExplorerRecovery] Paused by user"),
            info("Recovery state changed to: Paused"),
        ]
    );
    assert_eq!(machine.set_paused(true), None);
    assert_eq!(host.logs(), logs_after_pause);

    // The cancelled timer tick is ignored and no callback runs.
    assert_eq!(
        machine.on_wait_elapsed(
            wait.token,
            || {
                reattach_calls.set(reattach_calls.get() + 1);
                true
            },
            || {
                verify_calls.set(verify_calls.get() + 1);
                true
            },
        ),
        None
    );
    assert_eq!(calls.get(), 0);
    assert_eq!(machine.state(), RecoveryState::Paused);

    // While paused all shell/resume entry points are ignored.
    assert_eq!(machine.notify_shell_lost(), None);
    assert_eq!(machine.notify_shell_ready(), None);
    assert_eq!(
        machine.notify_system_resume(|| {
            calls.set(calls.get() + 1);
            true
        }),
        None
    );
    assert_eq!(
        machine.verify_or_recover(|| {
            calls.set(calls.get() + 1);
            true
        }),
        None
    );
    assert_eq!(calls.get(), 0);
    assert_eq!(host.logs(), logs_after_pause);

    // Resuming records "Resumed by user", marks Healthy, then RecoverNow starts
    // the immediate loop: event, WaitingForShell state and a new 100 ms timer.
    let resumed = machine.set_paused(false).expect("resume starts recovery");
    assert_eq!(resumed.delay_ms, 100);
    assert_ne!(resumed.token, wait.token);
    assert!(!machine.is_paused());
    assert_eq!(machine.state(), RecoveryState::WaitingForShell);
    assert_eq!(machine.last_event_message(), "Manual recovery requested");
    let tail: Vec<LogEntry> = host.logs()[logs_after_pause.len()..].to_vec();
    assert_eq!(
        tail,
        [
            info("[ExplorerRecovery] Resumed by user"),
            info("Recovery state changed to: Healthy"),
            info("[ExplorerRecovery] Manual recovery requested"),
            info("Recovery state changed to: WaitingForShell"),
        ]
    );
    let changes = host.state_changes();
    let tail: Vec<RecoveryState> = changes[changes.len() - 3..].to_vec();
    assert_eq!(
        tail,
        [
            RecoveryState::Paused,
            RecoveryState::Healthy,
            RecoveryState::WaitingForShell,
        ]
    );
}

#[test]
fn successful_reattach_verifies_and_counts_the_recovery() {
    let host = TestHost::new(1_000);
    let mut machine = host.machine();
    let wait = machine.notify_shell_lost().unwrap();
    host.advance(250);
    let order = Rc::new(RefCell::new(Vec::new()));
    let reattach_order = Rc::clone(&order);
    let verify_order = Rc::clone(&order);
    let next = machine.on_wait_elapsed(
        wait.token,
        || {
            reattach_order.borrow_mut().push("reattach");
            true
        },
        || {
            verify_order.borrow_mut().push("verify");
            true
        },
    );
    assert_eq!(next, None);
    assert_eq!(*order.borrow(), ["reattach", "verify"]);
    assert_eq!(machine.state(), RecoveryState::Healthy);
    assert_eq!(machine.reattach_count(), 1);
    assert_eq!(
        machine.last_event_message(),
        "Successfully recovered and verified (Attempt count: 1)"
    );
    assert_eq!(machine.last_event_time_ms(), 1_250);
    assert_eq!(
        host.state_changes(),
        [
            RecoveryState::ShellLost,
            RecoveryState::WaitingForShell,
            RecoveryState::Reattaching,
            RecoveryState::Verifying,
            RecoveryState::Healthy,
        ]
    );
    assert_eq!(
        host.logs(),
        [
            info("[ExplorerRecovery] Shell lost (Progman destroyed)"),
            info("Recovery state changed to: ShellLost"),
            info("Recovery state changed to: WaitingForShell"),
            info("Recovery state changed to: Reattaching"),
            info("Recovery state changed to: Verifying"),
            info("[ExplorerRecovery] Successfully recovered and verified (Attempt count: 1)"),
            info("Recovery state changed to: Healthy"),
        ]
    );

    // A later recovery increments the attempt counter again.
    host.advance(100);
    let wait = machine.notify_shell_ready().unwrap();
    host.advance(100);
    assert_eq!(machine.on_wait_elapsed(wait.token, || true, || true), None);
    assert_eq!(machine.reattach_count(), 2);
    assert_eq!(
        machine.last_event_message(),
        "Successfully recovered and verified (Attempt count: 2)"
    );
    assert_eq!(machine.last_event_time_ms(), 1_450);
}

#[test]
fn failed_reattach_skips_verify_and_doubles_the_backoff() {
    let host = TestHost::new(0);
    let mut machine = host.machine();
    let mut wait = machine.notify_shell_lost().unwrap();
    assert_eq!(wait.delay_ms, 250);
    let verify_called = Rc::new(Cell::new(false));
    let verify_flag = Rc::clone(&verify_called);
    let mut delays = Vec::new();
    for _ in 0..8 {
        host.advance(wait.delay_ms as i64);
        let next = machine.on_wait_elapsed(
            wait.token,
            || false,
            || {
                verify_flag.set(true);
                true
            },
        );
        assert_eq!(machine.state(), RecoveryState::WaitingForShell);
        let next = next.expect("still inside the two minute window");
        delays.push(next.delay_ms);
        wait = next;
    }
    assert_eq!(
        delays,
        [500, 1_000, 2_000, 4_000, 8_000, 8_000, 8_000, 8_000]
    );
    assert!(!verify_called.get());
    assert_eq!(machine.reattach_count(), 0);
    let changes = host.state_changes();
    let head: Vec<RecoveryState> = changes[..5].to_vec();
    assert_eq!(
        head,
        [
            RecoveryState::ShellLost,
            RecoveryState::WaitingForShell,
            RecoveryState::Reattaching,
            RecoveryState::WaitingForShell,
            RecoveryState::Reattaching,
        ]
    );
    assert!(!changes.contains(&RecoveryState::Verifying));
}

#[test]
fn failed_verify_also_doubles_the_backoff() {
    let host = TestHost::new(0);
    let mut machine = host.machine();
    let wait = machine.notify_shell_ready().unwrap();
    assert_eq!(wait.delay_ms, 100);
    host.advance(100);
    let mut reattach_calls = 0;
    let next = machine
        .on_wait_elapsed(
            wait.token,
            || {
                reattach_calls += 1;
                true
            },
            || false,
        )
        .expect("next wait");
    assert_eq!(reattach_calls, 1);
    assert_eq!(next.delay_ms, 200);
    assert_eq!(machine.state(), RecoveryState::WaitingForShell);
    assert_eq!(machine.reattach_count(), 0);
    assert_eq!(
        host.state_changes(),
        [
            RecoveryState::WaitingForShell,
            RecoveryState::Reattaching,
            RecoveryState::Verifying,
            RecoveryState::WaitingForShell,
        ]
    );
    // A failed verify is not a recorded event.
    assert_eq!(
        machine.last_event_message(),
        "Shell ready signal received (TaskbarCreated)"
    );
    assert_eq!(machine.last_event_time_ms(), 0);
}

#[test]
fn backoff_sequence_times_out_after_two_minutes_and_twenty_attempts() {
    let host = TestHost::new(0);
    let mut machine = host.machine();
    let mut wait = machine.notify_shell_lost().unwrap();
    let mut returned_delays = vec![wait.delay_ms];
    let mut attempt_times = Vec::new();
    loop {
        host.advance(wait.delay_ms as i64);
        attempt_times.push(host.now());
        let attempts = attempt_times.len();
        let next = machine.on_wait_elapsed(
            wait.token,
            || false,
            || panic!("verify must not run after a failed reattach"),
        );
        match next {
            Some(next_wait) => {
                assert!(attempts < 20, "the loop should end on attempt 20");
                returned_delays.push(next_wait.delay_ms);
                wait = next_wait;
            }
            None => break,
        }
    }
    assert_eq!(attempt_times.len(), 20);
    assert_eq!(
        attempt_times,
        [
            250, 750, 1_750, 3_750, 7_750, 15_750, 23_750, 31_750, 39_750, 47_750, 55_750, 63_750,
            71_750, 79_750, 87_750, 95_750, 103_750, 111_750, 119_750, 127_750,
        ]
    );
    let mut expected_delays = vec![250, 500, 1_000, 2_000, 4_000];
    expected_delays.extend([8_000; 15]);
    assert_eq!(returned_delays, expected_delays);
    assert_eq!(machine.state(), RecoveryState::Failed);
    assert_eq!(
        machine.last_event_message(),
        "Recovery timed out after 2 minutes"
    );
    assert_eq!(machine.last_event_time_ms(), 127_750);
    let messages = host.log_messages();
    let tail: Vec<&str> = messages[messages.len() - 3..]
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(
        tail,
        [
            "Recovery state changed to: WaitingForShell",
            "[ExplorerRecovery] Recovery timed out after 2 minutes",
            "Recovery state changed to: Failed",
        ]
    );
}

#[test]
fn a_timer_armed_before_the_deadline_still_runs_its_attempt() {
    let host = TestHost::new(1_000);
    let mut machine = host.machine();
    let wait = machine.notify_shell_lost().unwrap();
    host.advance(200_000);
    let mut reattach_called = false;
    let next = machine.on_wait_elapsed(
        wait.token,
        || {
            reattach_called = true;
            false
        },
        || true,
    );
    assert_eq!(next, None);
    assert!(reattach_called);
    assert_eq!(machine.state(), RecoveryState::Failed);
    assert_eq!(
        machine.last_event_message(),
        "Recovery timed out after 2 minutes"
    );
    assert_eq!(machine.last_event_time_ms(), 201_000);
}

#[test]
fn timeout_is_checked_after_a_failed_attempt_at_exactly_two_minutes() {
    // One millisecond before the deadline a new wait is still armed.
    let host = TestHost::new(0);
    let mut machine = host.machine();
    let wait = machine.notify_shell_lost().unwrap();
    host.set_now(119_999);
    let next = machine
        .on_wait_elapsed(wait.token, || false, || true)
        .expect("1 ms before the deadline");
    assert_eq!(next.delay_ms, 500);
    assert_eq!(machine.state(), RecoveryState::WaitingForShell);

    // At exactly two minutes the loop gives up after the attempt.
    let host = TestHost::new(0);
    let mut machine = host.machine();
    let wait = machine.notify_shell_lost().unwrap();
    host.set_now(120_000);
    assert_eq!(machine.on_wait_elapsed(wait.token, || false, || true), None);
    assert_eq!(machine.state(), RecoveryState::Failed);
    assert_eq!(
        machine.last_event_message(),
        "Recovery timed out after 2 minutes"
    );
}

#[test]
fn immediate_recovery_doubles_from_100ms_to_the_8s_cap() {
    let host = TestHost::new(0);
    let mut machine = host.machine();
    let mut wait = machine.notify_shell_ready().unwrap();
    let mut delays = vec![wait.delay_ms];
    for _ in 0..8 {
        host.advance(wait.delay_ms as i64);
        let next = machine
            .on_wait_elapsed(wait.token, || false, || true)
            .expect("still inside two minutes");
        delays.push(next.delay_ms);
        wait = next;
    }
    assert_eq!(
        delays,
        [100, 200, 400, 800, 1_600, 3_200, 6_400, 8_000, 8_000]
    );
}

#[test]
fn system_resume_logs_and_verifies_or_recovers() {
    // Verified: only the resume log and the recorded event.
    let host = TestHost::new(10_000);
    let mut machine = host.machine();
    assert_eq!(machine.notify_system_resume(|| true), None);
    assert_eq!(machine.state(), RecoveryState::Healthy);
    assert_eq!(
        machine.last_event_message(),
        "System resume / session unlock"
    );
    assert_eq!(machine.last_event_time_ms(), 10_000);
    assert_eq!(
        host.logs(),
        [
            info("System resume / session unlock detected. Verifying desktop attachments..."),
            info("[ExplorerRecovery] System resume / session unlock"),
        ]
    );
    assert!(host.state_changes().is_empty());

    // Not verified: warning, "Manual recovery requested", immediate loop.
    host.advance(500);
    let wait = machine
        .notify_system_resume(|| false)
        .expect("recovery starts");
    assert_eq!(wait.delay_ms, 100);
    assert_eq!(machine.state(), RecoveryState::WaitingForShell);
    assert_eq!(machine.last_event_message(), "Manual recovery requested");
    assert_eq!(machine.last_event_time_ms(), 10_500);
    let logs = host.logs();
    let tail: Vec<LogEntry> = logs[2..].to_vec();
    assert_eq!(
        tail,
        [
            info("System resume / session unlock detected. Verifying desktop attachments..."),
            info("[ExplorerRecovery] System resume / session unlock"),
            warn("Desktop verification failed. Initiating recovery..."),
            info("[ExplorerRecovery] Manual recovery requested"),
            info("Recovery state changed to: WaitingForShell"),
        ]
    );
    assert_eq!(host.state_changes(), [RecoveryState::WaitingForShell]);
}

#[test]
fn verify_or_recover_checks_guards_and_recovers_when_verification_fails() {
    let host = TestHost::new(500);
    let mut machine = host.machine();

    // Already healthy and verified: no state change and no log.
    assert_eq!(machine.verify_or_recover(|| true), None);
    assert_eq!(machine.state(), RecoveryState::Healthy);
    assert!(host.logs().is_empty());
    assert!(host.state_changes().is_empty());

    // Verification failed: warning, manual recovery event, immediate timer.
    let wait = machine
        .verify_or_recover(|| false)
        .expect("recovery starts");
    assert_eq!(wait.delay_ms, 100);
    assert_eq!(machine.state(), RecoveryState::WaitingForShell);
    assert_eq!(machine.last_event_message(), "Manual recovery requested");
    assert_eq!(
        host.logs(),
        [
            warn("Desktop verification failed. Initiating recovery..."),
            info("[ExplorerRecovery] Manual recovery requested"),
            info("Recovery state changed to: WaitingForShell"),
        ]
    );

    // Paused and shutting down skip the callback entirely.
    assert_eq!(machine.set_paused(true), None);
    let called = Rc::new(Cell::new(false));
    assert_eq!(
        machine.verify_or_recover(|| {
            called.set(true);
            true
        }),
        None
    );
    assert!(!called.get());

    let resumed = machine.set_paused(false).expect("resume starts recovery");
    assert_eq!(resumed.delay_ms, 100);
    machine.dispose();
    assert_eq!(
        machine.verify_or_recover(|| {
            called.set(true);
            true
        }),
        None
    );
    assert_eq!(
        machine.notify_system_resume(|| {
            called.set(true);
            true
        }),
        None
    );
    assert!(!called.get());
}

#[test]
fn dispose_cancels_the_loop_and_blocks_recovery_entry_points() {
    let host = TestHost::new(1_000);
    let mut machine = host.machine();
    let wait = machine.notify_shell_lost().unwrap();
    machine.dispose();
    assert!(machine.is_shutting_down());
    assert_eq!(machine.state(), RecoveryState::WaitingForShell);
    let logs = host.logs();
    let changes = host.state_changes();
    let calls = Rc::new(Cell::new(0u32));
    let reattach_calls = Rc::clone(&calls);
    let verify_calls = Rc::clone(&calls);

    assert_eq!(
        machine.on_wait_elapsed(
            wait.token,
            || {
                reattach_calls.set(reattach_calls.get() + 1);
                true
            },
            || {
                verify_calls.set(verify_calls.get() + 1);
                true
            },
        ),
        None
    );
    assert_eq!(machine.notify_shell_lost(), None);
    assert_eq!(machine.notify_shell_ready(), None);
    assert_eq!(
        machine.notify_system_resume(|| {
            calls.set(calls.get() + 1);
            true
        }),
        None
    );
    assert_eq!(
        machine.verify_or_recover(|| {
            calls.set(calls.get() + 1);
            true
        }),
        None
    );
    assert_eq!(machine.recover_now(), None);
    assert_eq!(calls.get(), 0);
    assert_eq!(host.logs(), logs);
    assert_eq!(host.state_changes(), changes);

    // Dispose is idempotent.
    machine.dispose();
    assert!(machine.is_shutting_down());
    assert_eq!(host.logs(), logs);

    // C# SetPaused has no shutdown guard: it still records the event and sets
    // the state, and resuming goes Healthy without starting a loop.
    assert_eq!(machine.set_paused(true), None);
    assert_eq!(machine.state(), RecoveryState::Paused);
    assert_eq!(machine.last_event_message(), "Paused by user");
    let logs_paused = host.logs();
    assert_eq!(machine.set_paused(false), None);
    assert!(!machine.is_paused());
    assert_eq!(machine.state(), RecoveryState::Healthy);
    assert_eq!(machine.last_event_message(), "Resumed by user");
    let tail: Vec<LogEntry> = host.logs()[logs_paused.len()..].to_vec();
    assert_eq!(
        tail,
        [
            info("[ExplorerRecovery] Resumed by user"),
            info("Recovery state changed to: Healthy"),
        ]
    );
}

#[test]
fn stale_timer_ticks_are_ignored_and_restarting_resets_the_backoff() {
    let host = TestHost::new(0);
    let mut machine = host.machine();
    let first = machine.notify_shell_lost().unwrap();
    let calls = Rc::new(Cell::new(0u32));
    let count = Rc::clone(&calls);

    // Wrong token: nothing happens.
    assert_eq!(
        machine.on_wait_elapsed(
            first.token + 1,
            || {
                count.set(count.get() + 1);
                true
            },
            || {
                count.set(count.get() + 1);
                true
            },
        ),
        None
    );
    assert_eq!(calls.get(), 0);
    assert_eq!(machine.state(), RecoveryState::WaitingForShell);

    // One failed attempt grows the delay to 500 ms; a new loop resets it.
    host.advance(250);
    let next = machine
        .on_wait_elapsed(first.token, || false, || true)
        .unwrap();
    assert_eq!(next.delay_ms, 500);
    let restarted = machine.notify_shell_ready().unwrap();
    assert_eq!(restarted.delay_ms, 100);
    assert_ne!(restarted.token, next.token);

    // The old timer tick is stale now.
    assert_eq!(
        machine.on_wait_elapsed(
            next.token,
            || {
                count.set(count.get() + 1);
                true
            },
            || {
                count.set(count.get() + 1);
                true
            },
        ),
        None
    );
    assert_eq!(calls.get(), 0);

    host.advance(100);
    assert_eq!(
        machine.on_wait_elapsed(restarted.token, || true, || true),
        None
    );
    assert_eq!(machine.state(), RecoveryState::Healthy);
    assert_eq!(machine.reattach_count(), 1);

    // Replaying a tick that already fired is ignored too.
    let logs = host.logs();
    assert_eq!(
        machine.on_wait_elapsed(
            restarted.token,
            || panic!("must not run"),
            || panic!("must not run"),
        ),
        None
    );
    assert_eq!(host.logs(), logs);
    assert_eq!(machine.reattach_count(), 1);
}
