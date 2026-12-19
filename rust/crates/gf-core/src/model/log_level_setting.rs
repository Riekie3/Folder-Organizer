//! Port of `Models/LogLevelSetting.cs`.

/// The log level names stored in settings. Settings files written by hand or by
/// an older build may hold anything, so unknown or empty names become Info
/// rather than silencing the log.
pub struct LogLevelSetting;

impl LogLevelSetting {
    pub const ERROR: &'static str = "Error";
    pub const WARNING: &'static str = "Warning";
    pub const INFO: &'static str = "Info";
    pub const DEBUG: &'static str = "Debug";

    pub fn normalize(name: Option<&str>) -> &'static str {
        match name.map(|value| value.trim().to_lowercase()).as_deref() {
            Some("debug" | "dbg" | "verbose" | "trace") => Self::DEBUG,
            Some("warning" | "warn" | "wrn") => Self::WARNING,
            Some("error" | "err" | "errors") => Self::ERROR,
            _ => Self::INFO,
        }
    }
}
