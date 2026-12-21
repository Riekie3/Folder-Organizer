//! Local wall-clock timestamps for diagnostic log lines.
//!
//! `DiagnosticService` in C# formats `DateTime.Now` as
//! `yyyy-MM-dd HH:mm:ss.fff`; the Win32 equivalent is `GetLocalTime`.

use gf_core::log::TimestampClock;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::GetLocalTime;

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
