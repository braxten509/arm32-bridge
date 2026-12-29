//! Dates as the game writes them: `2026-12-29 21:30:00 +0000`.
//!
//! Used by every module that reads or answers a time. Uses only the standard library.
//! Main parts, in order: `now`, `write` (seconds to text), `read` (text to seconds) and the calendar sums.

use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const HOUR: i64 = 3600;
pub(super) const DAY: i64 = 24 * HOUR;

/// Seconds since 1970.
pub(super) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |gone| gone.as_secs() as i64)
}

/// Seconds since 1970 as the text the game reads.
pub(super) fn write(seconds: i64) -> String {
    let (year, month, day) = date_of(seconds.div_euclid(DAY));
    let rest = seconds.rem_euclid(DAY);
    let (hour, minute, second) = (rest / HOUR, rest % HOUR / 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} +0000")
}

/// The game's text as seconds since 1970; nothing for any other text.
pub(super) fn read(text: &str) -> Option<i64> {
    let mut parts = text.split_whitespace();
    let numbers =
        |part: &str, mark: char| -> Option<Vec<i64>> { part.split(mark).map(|part| part.parse().ok()).collect() };
    let date = numbers(parts.next()?, '-')?;
    let time = numbers(parts.next()?, ':')?;
    let (&[year, month, day], &[hour, minute, second]) = (date.as_slice(), time.as_slice()) else {
        return None;
    };
    let zone: i64 = parts.next().and_then(|zone| zone.parse().ok()).unwrap_or(0);
    let ahead = (zone / 100 * 60 + zone % 100) * 60;
    Some(days_to(year, month, day) * DAY + hour * HOUR + minute * 60 + second - ahead)
}

/// Days from 1970-01-01 to a date (Howard Hinnant's public-domain calendar sums).
fn days_to(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// The date that many days after 1970-01-01.
fn date_of(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days - era * 146_097;
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * of_year + 2) / 153;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    (year + era * 400 + i64::from(month <= 2), month, day)
}
