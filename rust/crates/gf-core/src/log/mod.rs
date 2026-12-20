//! Port of `App/Services/DiagnosticService.cs`: the rolling diagnostic log.
//!
//! One UTF-8 (no BOM) file `glassfolders.log` in the log directory, rolled to
//! `glassfolders.1.log` .. `glassfolders.4.log` when it has reached 1 MB before
//! a write, so at most five files are kept. Lines have the C# shape
//! `[yyyy-MM-dd HH:mm:ss.fff] [INF] message\r\n`; an optional error text
//! follows on its own line before the final `\r\n`.
//!
//! `gf-core` has no Windows dependency and no date crate is in the stack, so
//! the local timestamp comes from an injected [`TimestampClock`]; `gf-app`
//! supplies the Win32 local-time clock in R2.1. The C# static singleton is not
//! ported: `gf-app` owns one `DiagnosticService` instead.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering};

use crate::model::LogLevelSetting;

/// `Environment.NewLine` on Windows, which the app targets.
const LINE_ENDING: &str = "\r\n";
const MAIN_LOG_NAME: &str = "glassfolders.log";

/// `DiagnosticLogLevel`: the numeric order decides which messages pass
/// `CurrentLogLevel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum DiagnosticLogLevel {
    Debug = 0,
    Info = 1,
    Warning = 2,
    Error = 3,
}

impl DiagnosticLogLevel {
    fn ordinal(self) -> i32 {
        self as i32
    }

    fn from_ordinal(value: i32) -> Self {
        match value {
            0 => Self::Debug,
            1 => Self::Info,
            2 => Self::Warning,
            _ => Self::Error,
        }
    }

    /// The bracketed level tag C# writes (`DBG`, `INF`, `WRN`, `ERR`).
    fn tag(self) -> &'static str {
        match self {
            Self::Debug => "DBG",
            Self::Info => "INF",
            Self::Warning => "WRN",
            Self::Error => "ERR",
        }
    }
}

impl fmt::Display for DiagnosticLogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Debug => "Debug",
            Self::Info => "Info",
            Self::Warning => "Warning",
            Self::Error => "Error",
        })
    }
}

/// Local wall-clock timestamps for log lines, formatted like C#
/// `DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss.fff")`.
pub trait TimestampClock: Send + Sync {
    fn timestamp(&self) -> String;
}

impl<F> TimestampClock for F
where
    F: Fn() -> String + Send + Sync,
{
    fn timestamp(&self) -> String {
        self()
    }
}

/// Thread-safe rolling log writer for one log directory.
pub struct DiagnosticService {
    log_dir: PathBuf,
    main_log_file: PathBuf,
    clock: Box<dyn TimestampClock>,
    current_log_level: AtomicI32,
    write_lock: Mutex<()>,
}

impl DiagnosticService {
    /// C# `MaxFileSizeBytes`: a roll happens before a write when the main log
    /// has reached this length.
    pub const MAX_FILE_SIZE_BYTES: u64 = 1024 * 1024;
    /// C# `MaxRollingFiles`: main log plus `glassfolders.1.log` .. `4.log`.
    pub const MAX_ROLLING_FILES: u32 = 5;

    /// C# constructor: remembers the log directory and creates it, ignoring
    /// failures (a later write then fails silently too).
    pub fn new(log_dir: impl Into<PathBuf>, clock: impl TimestampClock + 'static) -> Self {
        let log_dir = log_dir.into();
        let main_log_file = log_dir.join(MAIN_LOG_NAME);
        let _ = fs::create_dir_all(&log_dir);
        Self {
            log_dir,
            main_log_file,
            clock: Box::new(clock),
            current_log_level: AtomicI32::new(DiagnosticLogLevel::Info.ordinal()),
            write_lock: Mutex::new(()),
        }
    }

    /// C# `LevelFor`: maps the level name saved in settings through
    /// [`LogLevelSetting::normalize`], so unknown or missing names mean Info.
    pub fn level_for(setting_name: Option<&str>) -> DiagnosticLogLevel {
        match LogLevelSetting::normalize(setting_name) {
            LogLevelSetting::DEBUG => DiagnosticLogLevel::Debug,
            LogLevelSetting::WARNING => DiagnosticLogLevel::Warning,
            LogLevelSetting::ERROR => DiagnosticLogLevel::Error,
            _ => DiagnosticLogLevel::Info,
        }
    }

    pub fn log_directory(&self) -> &Path {
        &self.log_dir
    }

    pub fn current_log_level(&self) -> DiagnosticLogLevel {
        DiagnosticLogLevel::from_ordinal(self.current_log_level.load(Ordering::Relaxed))
    }

    pub fn set_current_log_level(&self, level: DiagnosticLogLevel) {
        self.current_log_level
            .store(level.ordinal(), Ordering::Relaxed);
    }

    /// C# `Log`: drops messages below `CurrentLogLevel`, then writes the line.
    /// An `error` is appended as C# appends `Exception.ToString()`.
    pub fn log(&self, level: DiagnosticLogLevel, message: &str, error: Option<&str>) {
        if level < self.current_log_level() {
            return;
        }
        let timestamp = self.clock.timestamp();
        let mut line = format!("[{timestamp}] [{}] {message}", level.tag());
        if let Some(error) = error {
            line.push_str(LINE_ENDING);
            line.push_str(error);
        }
        line.push_str(LINE_ENDING);

        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = self.roll_if_necessary();
        let _ = self.append(&line);
    }

    pub fn log_debug(&self, message: &str) {
        self.log(DiagnosticLogLevel::Debug, message, None);
    }

    pub fn log_info(&self, message: &str) {
        self.log(DiagnosticLogLevel::Info, message, None);
    }

    pub fn log_warn(&self, message: &str, error: Option<&str>) {
        self.log(DiagnosticLogLevel::Warning, message, error);
    }

    pub fn log_error(&self, message: &str, error: Option<&str>) {
        self.log(DiagnosticLogLevel::Error, message, error);
    }

    /// C# `RollIfNecessary`: at 1 MB or more, delete `.4`, shift `.3`→`.4`
    /// down to `.1`→`.2`, then move the main log to `.1`. Missing files in
    /// the chain are skipped; the first error stops the roll (C#'s inner
    /// `try/catch` swallows it and the append still runs).
    fn roll_if_necessary(&self) -> io::Result<()> {
        if !self.main_log_file.exists() {
            return Ok(());
        }
        let length = fs::metadata(&self.main_log_file)?.len();
        if length < Self::MAX_FILE_SIZE_BYTES {
            return Ok(());
        }

        let oldest = self
            .log_dir
            .join(format!("glassfolders.{}.log", Self::MAX_ROLLING_FILES - 1));
        if oldest.exists() {
            fs::remove_file(&oldest)?;
        }

        for index in (1..=Self::MAX_ROLLING_FILES - 2).rev() {
            let current = self.log_dir.join(format!("glassfolders.{index}.log"));
            let next = self.log_dir.join(format!("glassfolders.{}.log", index + 1));
            if current.exists() {
                fs::rename(&current, &next)?;
            }
        }

        let first = self.log_dir.join("glassfolders.1.log");
        fs::rename(&self.main_log_file, &first)?;
        Ok(())
    }

    fn append(&self, line: &str) -> io::Result<()> {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.main_log_file)?;
        file.write_all(line.as_bytes())
    }
}

#[cfg(test)]
mod tests;
