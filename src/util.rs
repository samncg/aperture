use std::time::{SystemTime, UNIX_EPOCH};

use poise::serenity_prelude as serenity;

/// Current Unix time in seconds.
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// Reads an environment variable, treating a blank value (`NAME=` in `.env`) as unset.
pub fn env_var(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub const MINUTE: u64 = 60;
pub const HOUR: u64 = 60 * MINUTE;
pub const DAY: u64 = 24 * HOUR;
pub const WEEK: u64 = 7 * DAY;

/// Parses human durations such as `10m`, `1h30m`, `2 days` or `1w`.
/// A bare number is read as minutes. Returns the total in seconds.
pub fn parse_duration(input: &str) -> Option<u64> {
    let input = input.trim().to_lowercase();
    if input.is_empty() {
        return None;
    }
    if let Ok(minutes) = input.parse::<u64>() {
        return minutes.checked_mul(MINUTE).filter(|s| *s > 0);
    }

    let mut total: u64 = 0;
    let mut chars = input.chars().peekable();
    let mut parsed_any = false;

    while chars.peek().is_some() {
        while chars.peek().is_some_and(|c| c.is_whitespace() || *c == ',') {
            chars.next();
        }
        let mut number = String::new();
        while let Some(c) = chars.peek().copied().filter(char::is_ascii_digit) {
            number.push(c);
            chars.next();
        }
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        let mut unit = String::new();
        while let Some(c) = chars.peek().copied().filter(|c| c.is_alphabetic()) {
            unit.push(c);
            chars.next();
        }
        if number.is_empty() && unit.is_empty() {
            break;
        }
        let value: u64 = number.parse().ok()?;
        let multiplier = match unit.as_str() {
            "s" | "sec" | "secs" | "second" | "seconds" => 1,
            "m" | "min" | "mins" | "minute" | "minutes" => MINUTE,
            "h" | "hr" | "hrs" | "hour" | "hours" => HOUR,
            "d" | "day" | "days" => DAY,
            "w" | "wk" | "wks" | "week" | "weeks" => WEEK,
            _ => return None,
        };
        total = total.checked_add(value.checked_mul(multiplier)?)?;
        parsed_any = true;
    }

    (parsed_any && total > 0).then_some(total)
}

/// Formats seconds as up to two readable units: "1 hour 30 minutes", "2 weeks".
pub fn format_duration(secs: u64) -> String {
    if secs == 0 {
        return "0 seconds".to_string();
    }
    let units = [
        (WEEK, "week"),
        (DAY, "day"),
        (HOUR, "hour"),
        (MINUTE, "minute"),
        (1, "second"),
    ];
    let mut parts = Vec::new();
    let mut rest = secs;
    for (size, name) in units {
        if rest >= size {
            let count = rest / size;
            rest %= size;
            parts.push(if count == 1 {
                format!("1 {name}")
            } else {
                format!("{count} {name}s")
            });
        }
        if parts.len() == 2 {
            break;
        }
    }
    parts.join(" ")
}

/// The Discord JSON error code from a failed API call, if there is one.
/// Common codes: 50013 missing permissions, 10007 unknown member, 10026 unknown ban,
/// 50007 cannot DM user.
pub fn discord_error_code(error: &serenity::Error) -> Option<isize> {
    match error {
        serenity::Error::Http(serenity::HttpError::UnsuccessfulRequest(response)) => {
            Some(response.error.code)
        }
        _ => None,
    }
}

pub const MISSING_PERMISSIONS: isize = 50013;
pub const UNKNOWN_MEMBER: isize = 10007;
pub const UNKNOWN_BAN: isize = 10026;

/// Parses a UTC date like `2026-12-31` or `2026-12-31 18:30` into Unix seconds.
pub fn parse_utc_datetime(input: &str) -> Option<i64> {
    let input = input
        .trim()
        .trim_end_matches("UTC")
        .trim_end_matches("utc")
        .trim();
    let (date, time) = match input.split_once([' ', 'T']) {
        Some((date, time)) => (date, Some(time.trim())),
        None => (input, None),
    };
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (hour, minute) = match time {
        Some(time) => {
            let (h, m) = time.split_once(':')?;
            (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?)
        }
        None => (0, 0),
    };
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) {
        return None;
    }
    // Days since 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60)
}

/// The UTC calendar date (year, month, day) of a Unix time.
pub fn utc_date(unix: i64) -> (i64, i64, i64) {
    // Howard Hinnant's civil_from_days.
    let z = unix.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

pub fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_durations() {
        assert_eq!(parse_duration("30s"), Some(30));
        assert_eq!(parse_duration("10m"), Some(600));
        assert_eq!(parse_duration("1h30m"), Some(5400));
        assert_eq!(parse_duration("1h 30m"), Some(5400));
        assert_eq!(parse_duration("2 days"), Some(2 * DAY));
        assert_eq!(parse_duration("1w"), Some(WEEK));
        assert_eq!(parse_duration("15"), Some(15 * MINUTE));
        assert_eq!(parse_duration(""), None);
        assert_eq!(parse_duration("soon"), None);
        assert_eq!(parse_duration("0m"), None);
        assert_eq!(parse_duration("5 lightyears"), None);
    }

    #[test]
    fn converts_dates() {
        assert_eq!(utc_date(0), (1970, 1, 1));
        assert_eq!(utc_date(1_796_169_600 + 66_600), (2026, 12, 2));
        assert_eq!(utc_date(951_782_400), (2000, 2, 29));
        assert!(is_leap_year(2000) && !is_leap_year(1900) && is_leap_year(2028));
    }

    #[test]
    fn parses_dates() {
        assert_eq!(parse_utc_datetime("1970-01-01"), Some(0));
        assert_eq!(parse_utc_datetime("2026-12-02"), Some(1_796_169_600));
        assert_eq!(
            parse_utc_datetime("2026-12-02 18:30"),
            Some(1_796_169_600 + 66_600)
        );
        assert_eq!(
            parse_utc_datetime("2026-12-02 18:30 UTC"),
            Some(1_796_169_600 + 66_600)
        );
        assert_eq!(parse_utc_datetime("2026-13-01"), None);
        assert_eq!(parse_utc_datetime("tomorrow"), None);
    }

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration(45), "45 seconds");
        assert_eq!(format_duration(60), "1 minute");
        assert_eq!(format_duration(5400), "1 hour 30 minutes");
        assert_eq!(format_duration(DAY + HOUR + MINUTE), "1 day 1 hour");
        assert_eq!(format_duration(2 * WEEK), "2 weeks");
    }
}
