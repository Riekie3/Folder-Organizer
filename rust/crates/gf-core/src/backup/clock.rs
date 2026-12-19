//! UTC timestamps in the shapes .NET writes (`DateTime.UtcNow.Ticks`,
//! `ToString("yyyyMMdd-HHmmss")` and ISO 8601 with seven fractional digits).

/// 100 ns intervals between 0001-01-01 and 1970-01-01.
pub(crate) const TICKS_AT_UNIX_EPOCH: u64 = 621_355_968_000_000_000;

/// C# `DateTime.UtcNow.Ticks`.
pub(crate) fn utc_now_ticks() -> u64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    TICKS_AT_UNIX_EPOCH + since.as_secs() * 10_000_000 + u64::from(since.subsec_nanos()) / 100
}

/// `DateTime.UtcNow` the way `System.Text.Json` writes it:
/// `yyyy-MM-ddTHH:mm:ss.fffffffZ`.
pub(crate) fn utc_now_iso8601() -> String {
    format_iso8601(utc_now_ticks())
}

/// `DateTime.UtcNow.ToString("yyyyMMdd-HHmmss")`.
pub(crate) fn utc_now_file_timestamp() -> String {
    format_file_timestamp(utc_now_ticks())
}

pub(crate) fn format_iso8601(ticks: u64) -> String {
    let (year, month, day, hour, minute, second, fraction) = parts(ticks);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{fraction:07}Z")
}

pub(crate) fn format_file_timestamp(ticks: u64) -> String {
    let (year, month, day, hour, minute, second, _) = parts(ticks);
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

fn parts(ticks: u64) -> (i64, u32, u32, u32, u32, u32, u32) {
    let delta = i128::from(ticks) - i128::from(TICKS_AT_UNIX_EPOCH);
    let seconds = delta.div_euclid(10_000_000);
    let fraction = delta.rem_euclid(10_000_000) as u32;
    let days = seconds.div_euclid(86_400);
    let second_of_day = seconds.rem_euclid(86_400) as u32;
    let (year, month, day) = civil_from_days(days as i64);
    let hour = second_of_day / 3_600;
    let minute = (second_of_day % 3_600) / 60;
    let second = second_of_day % 60;
    (year, month, day, hour, minute, second, fraction)
}

/// Days since 1970-01-01 to a proleptic Gregorian calendar date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let day_of_year = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_the_unix_epoch_like_dotnet() {
        assert_eq!(
            format_iso8601(TICKS_AT_UNIX_EPOCH),
            "1970-01-01T00:00:00.0000000Z"
        );
        assert_eq!(
            format_file_timestamp(TICKS_AT_UNIX_EPOCH),
            "19700101-000000"
        );
    }

    #[test]
    fn keeps_seven_fractional_digits_and_leap_days() {
        let ticks = TICKS_AT_UNIX_EPOCH + 1_709_164_800 * 10_000_000 + 1_234_567;
        assert_eq!(format_iso8601(ticks), "2024-02-29T00:00:00.1234567Z");
        assert_eq!(format_file_timestamp(ticks), "20240229-000000");
    }

    #[test]
    fn formats_a_known_new_years_midnight() {
        let ticks = TICKS_AT_UNIX_EPOCH + 1_767_225_599 * 10_000_000 + 9_999_999;
        assert_eq!(format_iso8601(ticks), "2025-12-31T23:59:59.9999999Z");
        assert_eq!(format_file_timestamp(ticks), "20251231-235959");
    }
}
