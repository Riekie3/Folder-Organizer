//! State machine logic of `App/Services/ExplorerRecoveryService.cs` (R1.11).
//!
//! The C# service runs the recovery loop in a background task with
//! `Task.Delay`, marshals the desktop callbacks through the WPF dispatcher and
//! logs to `DiagnosticService.Instance`. This core port keeps the same states,
//! events, log lines and timings (100 ms first delay for immediate recoveries,
//! 250 ms otherwise, doubling to 8 s, giving up after 2 minutes) and leaves
//! timers, callbacks, logging and UI notification to a [`RecoveryHost`] plus a
//! driver (`gf-app::recovery` in R4.2):
//!
//! * Methods return `Some(RecoveryWait)` when a timer must be armed. When it
//!   fires, the driver calls [`RecoveryMachine::on_wait_elapsed`] with the
//!   returned token and the two desktop callbacks.
//! * [`RecoveryMachine::notify_system_resume`] and
//!   [`RecoveryMachine::verify_or_recover`] take the verify callback directly;
//!   it only runs after the C# pause/shutdown guards pass.

use std::fmt;

use crate::log::DiagnosticLogLevel;

/// C# `delayMs = immediate ? 100 : 250`.
const INITIAL_DELAY_MS: u64 = 100;
const BACKOFF_DELAY_MS: u64 = 250;
/// C# `maxDelayMs`.
const MAX_DELAY_MS: u64 = 8_000;
/// C# `TimeSpan.FromMinutes(2)`.
const MAX_TIMEOUT_MS: i64 = 2 * 60 * 1_000;

/// `RecoveryState`; `Display` prints the C# enum name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecoveryState {
    Healthy,
    ShellLost,
    WaitingForShell,
    Reattaching,
    Verifying,
    Failed,
    Paused,
}

impl RecoveryState {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Healthy => "Healthy",
            Self::ShellLost => "ShellLost",
            Self::WaitingForShell => "WaitingForShell",
            Self::Reattaching => "Reattaching",
            Self::Verifying => "Verifying",
            Self::Failed => "Failed",
            Self::Paused => "Paused",
        }
    }
}

impl fmt::Display for RecoveryState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The environment around the state machine: the injectable clock, the
/// `DiagnosticService` lines the C# service writes, and `StateChanged`.
pub trait RecoveryHost {
    /// Current time in milliseconds; only differences matter for the 2 minute
    /// timeout. The value is also stored as the last event time.
    fn now_ms(&self) -> i64;

    /// A line the C# service passes to `DiagnosticService`.
    fn log(&mut self, level: DiagnosticLogLevel, message: &str, error: Option<&str>) {
        let _ = (level, message, error);
    }

    /// C# `StateChanged`, which WPF delivers through the dispatcher.
    fn state_changed(&mut self, state: RecoveryState) {
        let _ = state;
    }
}

/// A timer the driver must arm; when it fires, call
/// [`RecoveryMachine::on_wait_elapsed`] with `token`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryWait {
    /// The C# `delayMs` for the next attempt.
    pub delay_ms: u64,
    /// Identifies this timer; ticks with another token are ignored.
    pub token: u64,
}

/// Pure state machine behind `ExplorerRecoveryService`.
pub struct RecoveryMachine {
    host: Box<dyn RecoveryHost>,
    state: RecoveryState,
    last_event_message: String,
    last_event_time_ms: i64,
    reattach_count: u32,
    is_paused: bool,
    is_shutting_down: bool,
    disposed: bool,
    awaiting_timer: bool,
    wait_token: u64,
    next_token: u64,
    loop_start_ms: i64,
    delay_ms: u64,
}

impl RecoveryMachine {
    /// C# constructor: Healthy, `LastEventMessage = "Initialized"`,
    /// `LastEventTime = now`, nothing logged.
    pub fn new(host: Box<dyn RecoveryHost>) -> Self {
        let now_ms = host.now_ms();
        Self {
            host,
            state: RecoveryState::Healthy,
            last_event_message: "Initialized".to_owned(),
            last_event_time_ms: now_ms,
            reattach_count: 0,
            is_paused: false,
            is_shutting_down: false,
            disposed: false,
            awaiting_timer: false,
            wait_token: 0,
            next_token: 0,
            loop_start_ms: 0,
            delay_ms: 0,
        }
    }

    pub fn state(&self) -> RecoveryState {
        self.state
    }

    pub fn last_event_message(&self) -> &str {
        &self.last_event_message
    }

    pub fn last_event_time_ms(&self) -> i64 {
        self.last_event_time_ms
    }

    pub fn reattach_count(&self) -> u32 {
        self.reattach_count
    }

    pub fn is_paused(&self) -> bool {
        self.is_paused
    }

    pub fn is_shutting_down(&self) -> bool {
        self.is_shutting_down
    }

    fn set_state(&mut self, state: RecoveryState) {
        if self.state != state {
            self.state = state;
            let line = format!("Recovery state changed to: {state}");
            self.host.log(DiagnosticLogLevel::Info, &line, None);
            self.host.state_changed(state);
        }
    }

    fn arm_timer(&mut self) -> Option<RecoveryWait> {
        self.next_token = self.next_token.wrapping_add(1);
        self.wait_token = self.next_token;
        self.awaiting_timer = true;
        Some(RecoveryWait {
            delay_ms: self.delay_ms,
            token: self.wait_token,
        })
    }

    fn cancel_active_recovery(&mut self) {
        self.awaiting_timer = false;
    }
}

impl RecoveryMachine {
    /// C# `RecordEvent`: updates the last event text and time, and logs it.
    pub fn record_event(&mut self, message: &str) {
        self.last_event_message = message.to_owned();
        self.last_event_time_ms = self.host.now_ms();
        let line = format!("[ExplorerRecovery] {message}");
        self.host.log(DiagnosticLogLevel::Info, &line, None);
    }

    /// C# `SetPaused`: a change records "Paused by user"/"Resumed by user";
    /// pausing cancels the loop and enters `Paused`, resuming goes `Healthy`
    /// and calls [`RecoveryMachine::recover_now`].
    pub fn set_paused(&mut self, paused: bool) -> Option<RecoveryWait> {
        if self.is_paused == paused {
            return None;
        }
        self.is_paused = paused;
        self.record_event(if paused {
            "Paused by user"
        } else {
            "Resumed by user"
        });
        if paused {
            self.cancel_active_recovery();
            self.set_state(RecoveryState::Paused);
            None
        } else {
            self.set_state(RecoveryState::Healthy);
            self.recover_now()
        }
    }

    /// C# `NotifyShellLost`: ignored while shutting down or paused.
    pub fn notify_shell_lost(&mut self) -> Option<RecoveryWait> {
        if self.is_shutting_down || self.is_paused {
            return None;
        }
        self.record_event("Shell lost (Progman destroyed)");
        self.set_state(RecoveryState::ShellLost);
        self.start_recovery_loop(false)
    }

    /// C# `NotifyShellReady`: ignored while shutting down or paused.
    pub fn notify_shell_ready(&mut self) -> Option<RecoveryWait> {
        if self.is_shutting_down || self.is_paused {
            return None;
        }
        self.record_event("Shell ready signal received (TaskbarCreated)");
        self.start_recovery_loop(true)
    }

    /// C# `NotifySystemResume`: verifies the desktop and starts recovery when
    /// `verify` returns false. Ignored while shutting down or paused, so
    /// `verify` then does not run.
    pub fn notify_system_resume(&mut self, verify: impl FnOnce() -> bool) -> Option<RecoveryWait> {
        if self.is_shutting_down || self.is_paused {
            return None;
        }
        self.host.log(
            DiagnosticLogLevel::Info,
            "System resume / session unlock detected. Verifying desktop attachments...",
            None,
        );
        self.record_event("System resume / session unlock");
        self.verify_or_recover_checked(verify)
    }

    /// C# `RecoverNow`: starts the immediate (`100 ms`) loop. C# checks only
    /// `IsShuttingDown` here, not `IsPaused`.
    pub fn recover_now(&mut self) -> Option<RecoveryWait> {
        if self.is_shutting_down {
            return None;
        }
        self.record_event("Manual recovery requested");
        self.start_recovery_loop(true)
    }

    /// C# `VerifyOrRecover`: ignored while shutting down or paused, so
    /// `verify` then does not run. `verify` returning true enters `Healthy`;
    /// false logs the warning and calls [`RecoveryMachine::recover_now`].
    pub fn verify_or_recover(&mut self, verify: impl FnOnce() -> bool) -> Option<RecoveryWait> {
        if self.is_shutting_down || self.is_paused {
            return None;
        }
        self.verify_or_recover_checked(verify)
    }

    fn verify_or_recover_checked(&mut self, verify: impl FnOnce() -> bool) -> Option<RecoveryWait> {
        if verify() {
            self.set_state(RecoveryState::Healthy);
            None
        } else {
            self.host.log(
                DiagnosticLogLevel::Warning,
                "Desktop verification failed. Initiating recovery...",
                None,
            );
            self.recover_now()
        }
    }

    /// Called when the armed timer fires. Ignores stale ticks (wrong token,
    /// or nothing armed). Otherwise runs the C# loop body: `Reattaching`,
    /// `reattach()`, and only when it returns true `Verifying`, `verify()`;
    /// success records the attempt and enters `Healthy`, anything else
    /// doubles the delay and either arms the next timer or, once two minutes
    /// have passed, records "Recovery timed out after 2 minutes" and enters
    /// `Failed`.
    pub fn on_wait_elapsed(
        &mut self,
        token: u64,
        reattach: impl FnOnce() -> bool,
        verify: impl FnOnce() -> bool,
    ) -> Option<RecoveryWait> {
        if !self.awaiting_timer || token != self.wait_token {
            return None;
        }
        self.awaiting_timer = false;

        self.set_state(RecoveryState::Reattaching);
        if reattach() {
            self.set_state(RecoveryState::Verifying);
            if verify() {
                self.reattach_count += 1;
                let message = format!(
                    "Successfully recovered and verified (Attempt count: {})",
                    self.reattach_count
                );
                self.record_event(&message);
                self.set_state(RecoveryState::Healthy);
                return None;
            }
        }

        self.delay_ms = (self.delay_ms * 2).min(MAX_DELAY_MS);
        self.set_state(RecoveryState::WaitingForShell);
        self.continue_or_time_out()
    }

    fn start_recovery_loop(&mut self, immediate: bool) -> Option<RecoveryWait> {
        self.cancel_active_recovery();
        self.loop_start_ms = self.host.now_ms();
        self.delay_ms = if immediate {
            INITIAL_DELAY_MS
        } else {
            BACKOFF_DELAY_MS
        };
        self.set_state(RecoveryState::WaitingForShell);
        if self.is_shutting_down {
            return None;
        }
        self.arm_timer()
    }

    fn continue_or_time_out(&mut self) -> Option<RecoveryWait> {
        // C# loop condition: `!ct.IsCancellationRequested && UtcNow - start < maxTimeout`.
        let elapsed = self.host.now_ms() - self.loop_start_ms;
        if elapsed >= MAX_TIMEOUT_MS {
            self.record_event("Recovery timed out after 2 minutes");
            self.set_state(RecoveryState::Failed);
            return None;
        }
        // C# `if (IsShuttingDown) return;` at the top of the loop.
        if self.is_shutting_down {
            return None;
        }
        self.arm_timer()
    }

    /// C# `Dispose`: marks the service as shutting down and cancels the active
    /// loop (no state change). Calling it again does nothing.
    pub fn dispose(&mut self) {
        if self.disposed {
            return;
        }
        self.disposed = true;
        self.is_shutting_down = true;
        self.cancel_active_recovery();
    }
}

#[cfg(test)]
mod tests;
