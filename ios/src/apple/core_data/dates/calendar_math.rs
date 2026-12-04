//! Pure calendar arithmetic for Gregorian, ISO 8601, Buddhist, Japanese, ROC, and Islamic calendars.
//!
//! Used by `super` (re-exported publicly), `super::{calendar, component_math, format_pattern,
//! parse_pattern}`, and sibling `core_data::plist` (for `days_from_civil` and `civil_from_days`).
//! Has no Objective-C runtime dependencies.
//!
//! Main parts, in order: time and era constants, `Kind` and `CalDate` types, public Gregorian/era
//! conversions and month/week math, and private wall-clock and Islamic-calendar helpers.

pub(super) const SECONDS_PER_DAY: i64 = 86_400;
pub(super) const SECONDS_PER_HOUR: i64 = 3600;
pub(super) const SECONDS_PER_MINUTE: i64 = 60;
pub(super) const NANOS_PER_SECOND: i64 = 1_000_000_000;
pub(super) const JULIAN_UNIX_EPOCH: i64 = 2_440_588;

const ISLAMIC_EPOCH_JULIAN: i64 = 1_948_439;
const BUDDHIST_YEAR_OFFSET: i64 = 543;
const ROC_BASE_YEAR: i64 = 1911;

/// Japanese eras: `(Gregorian start year, month, day, Apple era number, era name)`.
pub(super) const JAPANESE_ERAS: [(i64, i64, i64, i64, &str); 5] = [
    (1868, 9, 8, 232, "Meiji"),
    (1912, 7, 30, 233, "Taishō"),
    (1926, 12, 25, 234, "Shōwa"),
    (1989, 1, 8, 235, "Heisei"),
    (2019, 5, 1, 236, "Reiwa"),
];

/// Supported Apple `NSCalendar` families.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Gregorian,
    Iso8601,
    Buddhist,
    Japanese,
    RepublicOfChina,
    IslamicCivil,
    /// Chinese, Hebrew, Indian, astronomical Islamic, Persian, Coptic, and Ethiopic.
    Other,
}

/// A wall-clock timestamp decomposed into a specific calendar's era, date, and time fields.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CalDate {
    pub era: i64,
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    pub nanosecond: i64,
    /// Days since 1970-01-01.
    pub days: i64,
    /// The Gregorian year (for day-of-year and week numbers).
    pub gregorian_year: i64,
}

/// Converts a proleptic Gregorian `(year, month, day)` date to days since 1970-01-01.
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let adjusted_year = if month <= 2 { year - 1 } else { year };
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Converts days since 1970-01-01 to a proleptic Gregorian `(year, month, day)` triple.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Returns the Apple weekday number (`1 = Sunday` through `7 = Saturday`) for `days`.
pub fn weekday_of(days: i64) -> i64 {
    (days + 4).rem_euclid(7) + 1
}

/// Maps an Apple `NSCalendarIdentifier` string to its [`Kind`], or `None` if unknown.
pub fn kind_of(identifier: &str) -> Option<Kind> {
    Some(match identifier {
        "gregorian" => Kind::Gregorian,
        "iso8601" => Kind::Iso8601,
        "buddhist" => Kind::Buddhist,
        "japanese" => Kind::Japanese,
        "roc" => Kind::RepublicOfChina,
        "islamic-civil" | "islamic-tbla" => Kind::IslamicCivil,
        "chinese"
        | "hebrew"
        | "indian"
        | "islamic"
        | "islamic-umalqura"
        | "persian"
        | "coptic"
        | "ethiopic"
        | "ethiopic-amete-alem" => Kind::Other,
        _ => return None,
    })
}

/// Decomposes wall-clock seconds since 1970 into a [`CalDate`] in `kind`.
pub fn cal_date(kind: Kind, wall: f64) -> CalDate {
    let (days, hour, minute, second, nanosecond) = split_wall(wall);
    let (gregorian_year, gregorian_month, gregorian_day) = civil_from_days(days);
    let (era, year, month, day) = match kind {
        Kind::Gregorian | Kind::Iso8601 | Kind::Other => {
            if gregorian_year > 0 {
                (1, gregorian_year, gregorian_month, gregorian_day)
            } else {
                (0, 1 - gregorian_year, gregorian_month, gregorian_day)
            }
        }
        Kind::Buddhist => (0, gregorian_year + BUDDHIST_YEAR_OFFSET, gregorian_month, gregorian_day),
        Kind::RepublicOfChina => {
            if gregorian_year >= ROC_BASE_YEAR + 1 {
                (1, gregorian_year - ROC_BASE_YEAR, gregorian_month, gregorian_day)
            } else {
                (0, ROC_BASE_YEAR + 1 - gregorian_year, gregorian_month, gregorian_day)
            }
        }
        Kind::Japanese => {
            let entry = JAPANESE_ERAS
                .iter()
                .rev()
                .find(|(start_year, start_month, start_day, _, _)| {
                    days >= days_from_civil(*start_year, *start_month, *start_day)
                })
                .unwrap_or(&JAPANESE_ERAS[0]);
            (entry.3, gregorian_year - entry.0 + 1, gregorian_month, gregorian_day)
        }
        Kind::IslamicCivil => {
            let (islamic_year, islamic_month, islamic_day) = islamic_from_days(days);
            (0, islamic_year, islamic_month, islamic_day)
        }
    };
    CalDate {
        era,
        year,
        month,
        day,
        hour,
        minute,
        second,
        nanosecond,
        days,
        gregorian_year,
    }
}

/// Computes wall-clock seconds for a calendar date, rolling out-of-range months and days over.
#[allow(clippy::too_many_arguments)]
pub fn cal_wall(
    kind: Kind,
    era: i64,
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    nanosecond: i64,
) -> f64 {
    let zero_based_month = month - 1;
    let year = year + zero_based_month.div_euclid(12);
    let month = zero_based_month.rem_euclid(12) + 1;
    let first = match kind {
        Kind::IslamicCivil => islamic_to_julian_day(year, month, 1) - JULIAN_UNIX_EPOCH,
        _ => {
            let gregorian_year = match kind {
                Kind::Buddhist => year - BUDDHIST_YEAR_OFFSET,
                Kind::RepublicOfChina => {
                    if era == 0 {
                        ROC_BASE_YEAR + 1 - year
                    } else {
                        year + ROC_BASE_YEAR
                    }
                }
                Kind::Japanese => {
                    let start = JAPANESE_ERAS
                        .iter()
                        .find(|entry| entry.3 == era)
                        .unwrap_or(&JAPANESE_ERAS[JAPANESE_ERAS.len() - 1]);
                    start.0 + year - 1
                }
                _ => {
                    if era == 0 {
                        1 - year
                    } else {
                        year
                    }
                }
            };
            days_from_civil(gregorian_year, month, 1)
        }
    };
    wall_of(first + day - 1, hour, minute, second, nanosecond)
}

/// Adds `months` to `wall`, preserving time of day and clamping the day to the target month's end.
pub fn add_months(kind: Kind, wall: f64, months: i64) -> f64 {
    if months == 0 {
        return wall;
    }
    let kind = arithmetic_kind(kind);
    let date = cal_date(kind, wall);
    let total = date.year * 12 + date.month - 1 + months;
    let (year, month) = (total.div_euclid(12), total.rem_euclid(12) + 1);
    let mut day = date.day;
    loop {
        let result = cal_wall(
            kind,
            date.era,
            year,
            month,
            day,
            date.hour,
            date.minute,
            date.second,
            date.nanosecond,
        );
        if cal_date(kind, result).month == month || day <= 1 {
            return result;
        }
        day -= 1;
    }
}

/// Returns `(week_of_year, year_for_week_of_year)` for `days` under the given week rules.
pub fn week_of_year(days: i64, first_weekday: i64, min_days: i64) -> (i64, i64) {
    let (year, _, _) = civil_from_days(days);
    for candidate in [year + 1, year, year - 1] {
        let start = week_one_start(candidate, first_weekday, min_days);
        if days >= start {
            return ((days - start) / 7 + 1, candidate);
        }
    }
    (1, year)
}

/// Returns the week-of-month number for `date` under the given week rules.
pub fn week_of_month(date: &CalDate, first_weekday: i64, min_days: i64) -> i64 {
    let first = date.days - date.day + 1;
    let back = (weekday_of(first) - first_weekday).rem_euclid(7);
    let week = (date.day - 1 + back) / 7 + 1;
    if 7 - back >= min_days {
        week
    } else {
        week - 1
    }
}

/// Computes wall-clock seconds since 1970 for a day count and time of day.
pub(super) fn wall_of(days: i64, hour: i64, minute: i64, second: i64, nanosecond: i64) -> f64 {
    (days * SECONDS_PER_DAY + hour * SECONDS_PER_HOUR + minute * SECONDS_PER_MINUTE + second) as f64
        + nanosecond as f64 / NANOS_PER_SECOND as f64
}

/// Splits wall-clock seconds since 1970 into `(days, hour, minute, second, nanosecond)`.
pub(super) fn split_wall(wall: f64) -> (i64, i64, i64, i64, i64) {
    let mut whole = wall.floor() as i64;
    let mut nanos = ((wall - wall.floor()) * NANOS_PER_SECOND as f64).round() as i64;
    if nanos >= NANOS_PER_SECOND {
        whole += 1;
        nanos -= NANOS_PER_SECOND;
    }
    let rest = whole.rem_euclid(SECONDS_PER_DAY);
    (
        whole.div_euclid(SECONDS_PER_DAY),
        rest / SECONDS_PER_HOUR,
        rest / SECONDS_PER_MINUTE % SECONDS_PER_MINUTE,
        rest % SECONDS_PER_MINUTE,
        nanos,
    )
}

/// Maps Gregorian-family calendars onto `Kind::Gregorian` for month addition and subtraction.
pub(super) fn arithmetic_kind(kind: Kind) -> Kind {
    if kind == Kind::IslamicCivil {
        kind
    } else {
        Kind::Gregorian
    }
}

/// Returns the first day (since 1970-01-01) of week 1 of Gregorian `year`.
pub(super) fn week_one_start(year: i64, first_weekday: i64, min_days: i64) -> i64 {
    let jan_first = days_from_civil(year, 1, 1);
    let back = (weekday_of(jan_first) - first_weekday).rem_euclid(7);
    let start = jan_first - back;
    if 7 - back >= min_days {
        start
    } else {
        start + 7
    }
}

fn islamic_to_julian_day(year: i64, month: i64, day: i64) -> i64 {
    day + (29.5 * (month - 1) as f64).ceil() as i64
        + (year - 1) * 354
        + (3 + 11 * year).div_euclid(30)
        + ISLAMIC_EPOCH_JULIAN
}

fn islamic_from_days(days: i64) -> (i64, i64, i64) {
    let julian_day = days + JULIAN_UNIX_EPOCH;
    let year = (30 * (julian_day - (ISLAMIC_EPOCH_JULIAN + 1)) + 10_646).div_euclid(10_631);
    let month = (((julian_day - 29 - islamic_to_julian_day(year, 1, 1)) as f64 / 29.5).ceil() as i64 + 1).clamp(1, 12);
    (year, month, julian_day - islamic_to_julian_day(year, month, 1) + 1)
}
