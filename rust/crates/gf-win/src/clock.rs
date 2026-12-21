//! Local wall-clock timestamps for diagnostic log lines.
//!
//! `DiagnosticService` in C# formats `DateTime.Now` as
//! `yyyy-MM-dd HH:mm:ss.fff`; the Win32 equivalent is `GetLocalTime`.

use gf_core::log::TimestampClock;
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

/// Milliseconds from the FILETIME epoch (1601) to the Unix epoch (1970).
const FILETIME_UNIX_OFFSET_MS: i64 = 11_644_473_600_000;

/// Formats a local `SYSTEMTIME` the way `DiagnosticService` formats
/// `DateTime.Now`: 24-hour clock, zero-padded fields, millisecond fraction.
pub fn format_local_time(time: &SYSTEMTIME) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        time.wYear,
        time.wMonth,
        time.wDay,
        time.wHour,
        time.wMinute,
        time.wSecond,
        time.wMilliseconds
    )
}

/// The local time of day of `unix_ms` (milliseconds since 1970, UTC) as
/// `HH:mm:ss`, or an empty string for a time Windows cannot convert.
pub fn time_of_day(unix_ms: i64) -> String {
    let ticks = unix_ms
        .saturating_add(FILETIME_UNIX_OFFSET_MS)
        .saturating_mul(10_000) as u64;
    let file_time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: both pointers are to live values on this stack frame.
    let converted = unsafe { FileTimeToSystemTime(&file_time, &mut utc) }
        // SAFETY: as above; `None` asks for the current time zone.
        .and_then(|()| unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local) });
    if converted.is_err() {
        return String::new();
    }
    format!(
        "{:02}:{:02}:{:02}",
        local.wHour, local.wMinute, local.wSecond
    )
}

/// The current local time as `yyyy-MM-dd HH:mm:ss.fff`.
pub fn local_timestamp() -> String {
    // SAFETY: GetLocalTime has no preconditions and returns SYSTEMTIME by value.
    let now = unsafe { GetLocalTime() };
    format_local_time(&now)
}

/// [`TimestampClock`] backed by the Win32 local clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalTimeClock;

impl LocalTimeClock {
    /// Returns today's local date formatted as `yyyyMMdd` for backup filenames.
    pub fn today_compact() -> String {
        // SAFETY: GetLocalTime has no preconditions and returns SYSTEMTIME by value.
        let now = unsafe { GetLocalTime() };
        format!("{:04}{:02}{:02}", now.wYear, now.wMonth, now.wDay)
    }
}

impl TimestampClock for LocalTimeClock {
    fn timestamp(&self) -> String {
        local_timestamp()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_the_csharp_timestamp_pattern() {
        let time = SYSTEMTIME {
            wYear: 2026,
            wMonth: 1,
            wDay: 2,
            wDayOfWeek: 5,
            wHour: 3,
            wMinute: 4,
            wSecond: 5,
            wMilliseconds: 6,
        };
        assert_eq!(format_local_time(&time), "2026-01-02 03:04:05.006");
    }

    #[test]
    fn time_of_day_is_the_local_time_and_survives_bad_input() {
        let before = local_timestamp();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let after = local_timestamp();
        let shown = time_of_day(now);
        assert!(
            [&before[11..19], &after[11..19]].contains(&shown.as_str()),
            "{shown} is not at {before} or {after}"
        );
        assert_eq!(time_of_day(i64::MIN), "");
    }

    #[test]
    fn local_timestamp_has_the_fixed_width_shape() {
        let stamp = local_timestamp();
        assert_eq!(stamp.len(), 23);
        for (index, byte) in stamp.bytes().enumerate() {
            let expected = match index {
                4 | 7 => b'-',
                10 => b' ',
                13 | 16 => b':',
                19 => b'.',
                _ => {
                    assert!(byte.is_ascii_digit(), "unexpected byte at {index}");
                    continue;
                }
            };
            assert_eq!(byte, expected, "unexpected byte at {index}");
        }
        let year: u16 = stamp[..4].parse().expect("year digits");
        assert!(year >= 2024);
    }
}
