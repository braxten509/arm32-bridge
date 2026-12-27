//! Pure calendar arithmetic for all supported `NSCalendar` families.
//!
//! Handles Gregorian, ISO 8601, Buddhist, Japanese, ROC, Islamic, Persian, Hebrew, Indian,
//! Coptic, Ethiopic, Chinese, and Dangi calendars with checked arithmetic and leap-month support.
//!
//! Used by `super` (re-exported publicly), `super::{calendar, component_math, format_pattern,
//! parse_pattern}`, and sibling `core_data::plist` (for `days_from_civil` and `civil_from_days`).
//! Delegates non-Gregorian world calendar math to `super::world_calendars` and month/year
//! stepping to `super::calendar_steps`.
//!
//! Main parts, in order: time/range/era constants, `Kind` and `CalDate` types, public Gregorian
//! and calendar conversions, week math, and private wall-clock and Islamic/Persian helpers.

pub use super::calendar_steps::{
    add_months, add_months_checked, add_years_checked, months_between, year_months, years_between,
};
use super::world_calendars;

pub(super) const SECONDS_PER_DAY: i64 = 86_400;
pub(super) const SECONDS_PER_HOUR: i64 = 3600;
pub(super) const SECONDS_PER_MINUTE: i64 = 60;
pub(super) const NANOS_PER_SECOND: i64 = 1_000_000_000;
pub(super) const JULIAN_UNIX_EPOCH: i64 = 2_440_588;
pub(super) const MAX_CALENDAR_YEAR: i64 = 1_000_000;
pub(super) const MIN_CALENDAR_DAYS: i64 = -365_242_500;
pub(super) const MAX_CALENDAR_DAYS: i64 = 365_242_500;

const ISLAMIC_EPOCH_JULIAN: i64 = 1_948_439;
const PERSIAN_EPOCH_JULIAN: i64 = 1_948_321;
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
    IslamicTabular,
    IslamicUmmAlQura,
    Persian,
    Hebrew,
    Indian,
    Coptic,
    Ethiopic,
    EthiopicAmeteAlem,
    Chinese,
    Dangi,
}

/// A wall-clock timestamp decomposed into a specific calendar's era, date, and time fields.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CalDate {
    pub era: i64,
    pub year: i64,
    pub month: i64,
    pub is_leap_month: bool,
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

/// First day of the Gregorian reform (1582-10-15) as days since 1970-01-01.
const GREGORIAN_CUTOVER_DAYS: i64 = -141_427;

/// Converts a Julian `(year, month, day)` date to days since 1970-01-01.
fn days_from_julian(year: i64, month: i64, day: i64) -> i64 {
    let adjusted_year = i128::from(year) - i128::from(month <= 2);
    let era = adjusted_year.div_euclid(4);
    let year_of_era = adjusted_year - era * 4;
    let shifted_month = (i128::from(month) + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + i128::from(day) - 1;
    (era * 1461 + year_of_era * 365 + day_of_year - 719_470) as i64
}

/// Converts days since 1970-01-01 to a Julian `(year, month, day)` triple.
fn julian_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = i128::from(days) + 719_470;
    let era = shifted.div_euclid(1461);
    let day_of_era = shifted - era * 1461;
    let year_of_era = (day_of_era - day_of_era / 1460) / 365;
    let day_of_year = day_of_era - 365 * year_of_era;
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 4;
    (
        (if month <= 2 { year + 1 } else { year }) as i64,
        month as i64,
        day as i64,
    )
}

/// Converts `(year, month, day)` to days since 1970 using Apple's 1582-10-15 Julian cutover.
pub fn days_from_apple_gregorian(year: i64, month: i64, day: i64) -> i64 {
    if (year, month, day) < (1582, 10, 15) {
        days_from_julian(year, month, day)
    } else {
        days_from_civil(year, month, day)
    }
}

/// Converts days since 1970 to `(year, month, day)` using Apple's 1582-10-15 Julian cutover.
pub fn apple_gregorian_from_days(days: i64) -> (i64, i64, i64) {
    if days < GREGORIAN_CUTOVER_DAYS {
        julian_from_days(days)
    } else {
        civil_from_days(days)
    }
}

/// Converts a proleptic Gregorian `(year, month, day)` date to days since 1970-01-01.
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let adjusted_year = i128::from(year) - i128::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let shifted_month = (i128::from(month) + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + i128::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    (era * 146_097 + day_of_era - 719_468) as i64
}

/// Converts days since 1970-01-01 to a proleptic Gregorian `(year, month, day)` triple.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = i128::from(days) + 719_468;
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
    (
        (if month <= 2 { year + 1 } else { year }) as i64,
        month as i64,
        day as i64,
    )
}

/// Returns the Apple weekday number (`1 = Sunday` through `7 = Saturday`) for `days`.
pub fn weekday_of(days: i64) -> i64 {
    (i128::from(days) + 4).rem_euclid(7) as i64 + 1
}

/// Maps an Apple `NSCalendarIdentifier` string to its [`Kind`], or `None` if unknown.
pub fn kind_of(identifier: &str) -> Option<Kind> {
    Some(match identifier {
        "gregorian" => Kind::Gregorian,
        "iso8601" => Kind::Iso8601,
        "buddhist" => Kind::Buddhist,
        "japanese" => Kind::Japanese,
        "roc" => Kind::RepublicOfChina,
        "islamic" | "islamic-civil" => Kind::IslamicCivil,
        "islamic-tbla" => Kind::IslamicTabular,
        "islamic-umalqura" => Kind::IslamicUmmAlQura,
        "persian" => Kind::Persian,
        "hebrew" => Kind::Hebrew,
        "indian" => Kind::Indian,
        "coptic" => Kind::Coptic,
        "ethiopic" => Kind::Ethiopic,
        "ethiopic-amete-alem" => Kind::EthiopicAmeteAlem,
        "chinese" => Kind::Chinese,
        "dangi" => Kind::Dangi,
        _ => return None,
    })
}

/// Decomposes wall-clock seconds since 1970 into a [`CalDate`] in `kind`.
pub fn cal_date(kind: Kind, wall: f64) -> CalDate {
    let (days, hour, minute, second, nanosecond) = split_wall(wall);
    let (gregorian_year, gregorian_month, gregorian_day) = if kind == Kind::Iso8601 {
        civil_from_days(days)
    } else {
        apple_gregorian_from_days(days)
    };
    let (era, year, month, day, is_leap_month) = match kind {
        Kind::Gregorian | Kind::Iso8601 => {
            if gregorian_year > 0 {
                (1, gregorian_year, gregorian_month, gregorian_day, false)
            } else {
                (0, 1 - gregorian_year, gregorian_month, gregorian_day, false)
            }
        }
        Kind::Buddhist => (
            0,
            gregorian_year + BUDDHIST_YEAR_OFFSET,
            gregorian_month,
            gregorian_day,
            false,
        ),
        Kind::RepublicOfChina => {
            if gregorian_year > ROC_BASE_YEAR {
                (1, gregorian_year - ROC_BASE_YEAR, gregorian_month, gregorian_day, false)
            } else {
                (
                    0,
                    ROC_BASE_YEAR + 1 - gregorian_year,
                    gregorian_month,
                    gregorian_day,
                    false,
                )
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
            (
                entry.3,
                gregorian_year - entry.0 + 1,
                gregorian_month,
                gregorian_day,
                false,
            )
        }
        Kind::IslamicCivil => {
            let (islamic_year, islamic_month, islamic_day) = islamic_from_days(days);
            (0, islamic_year, islamic_month, islamic_day, false)
        }
        Kind::IslamicTabular => {
            let (era, year, month, day) = world_calendars::islamic_tabular_from_days(days);
            (era, year, month, day, false)
        }
        Kind::IslamicUmmAlQura => {
            let (era, year, month, day) = world_calendars::umm_al_qura_from_days(days);
            (era, year, month, day, false)
        }
        Kind::Persian => {
            let (persian_year, persian_month, persian_day) = persian_from_days(days);
            (0, persian_year, persian_month, persian_day, false)
        }
        Kind::Hebrew => {
            let (era, year, month, day) = world_calendars::hebrew_from_days(days);
            (era, year, month, day, false)
        }
        Kind::Indian => {
            let (era, year, month, day) = world_calendars::indian_from_days(days);
            (era, year, month, day, false)
        }
        Kind::Coptic => {
            let (era, year, month, day) = world_calendars::coptic_from_days(days);
            (era, year, month, day, false)
        }
        Kind::Ethiopic => {
            let (era, year, month, day) = world_calendars::ethiopic_from_days(days, false);
            (era, year, month, day, false)
        }
        Kind::EthiopicAmeteAlem => {
            let (era, year, month, day) = world_calendars::ethiopic_from_days(days, true);
            (era, year, month, day, false)
        }
        Kind::Chinese => world_calendars::lunisolar_from_days(days, false),
        Kind::Dangi => world_calendars::lunisolar_from_days(days, true),
    };
    CalDate {
        era,
        year,
        month,
        is_leap_month,
        day,
        hour,
        minute,
        second,
        nanosecond,
        days,
        gregorian_year,
    }
}

/// Computes wall-clock seconds for a calendar date (with optional leap month), or `None` if out of range.
#[allow(clippy::too_many_arguments)]
pub fn cal_wall_leap_checked(
    kind: Kind,
    era: i64,
    year: i64,
    month: i64,
    is_leap_month: bool,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    nanosecond: i64,
) -> Option<f64> {
    let days = match kind {
        Kind::Hebrew => world_calendars::hebrew_to_days_checked(year, month, day)?,
        Kind::Coptic => world_calendars::coptic_to_days_checked(era, year, month, day)?,
        Kind::Ethiopic => world_calendars::ethiopic_to_days_checked(era, year, month, day, false)?,
        Kind::EthiopicAmeteAlem => world_calendars::ethiopic_to_days_checked(era, year, month, day, true)?,
        Kind::Chinese => world_calendars::lunisolar_to_days_checked(era, year, month, is_leap_month, day, false)?,
        Kind::Dangi => world_calendars::lunisolar_to_days_checked(era, year, month, is_leap_month, day, true)?,
        Kind::Indian => world_calendars::indian_to_days_checked(year, month, day)?,
        Kind::IslamicUmmAlQura => world_calendars::umm_al_qura_to_days_checked(year, month, day)?,
        Kind::IslamicTabular => world_calendars::islamic_tabular_to_days_checked(year, month, day)?,
        _ => {
            let zero_month = i128::from(month) - 1;
            let adjusted_year = i128::from(year) + zero_month.div_euclid(12);
            let rolled_year = i64::try_from(adjusted_year).ok()?;
            if !(-MAX_CALENDAR_YEAR..=MAX_CALENDAR_YEAR).contains(&rolled_year) {
                return None;
            }
            let rolled_month = (zero_month.rem_euclid(12) + 1) as i64;
            let first = match kind {
                Kind::IslamicCivil => {
                    i128::from(islamic_to_julian_day(rolled_year, rolled_month, 1)) - i128::from(JULIAN_UNIX_EPOCH)
                }
                Kind::Persian => {
                    i128::from(persian_to_julian_day(rolled_year, rolled_month, 1)) - i128::from(JULIAN_UNIX_EPOCH)
                }
                _ => {
                    let gregorian_year = match kind {
                        Kind::Buddhist => rolled_year.checked_sub(BUDDHIST_YEAR_OFFSET)?,
                        Kind::RepublicOfChina => {
                            if era == 0 {
                                (ROC_BASE_YEAR + 1).checked_sub(rolled_year)?
                            } else {
                                rolled_year.checked_add(ROC_BASE_YEAR)?
                            }
                        }
                        Kind::Japanese => {
                            let start = JAPANESE_ERAS
                                .iter()
                                .find(|entry| entry.3 == era)
                                .unwrap_or(&JAPANESE_ERAS[JAPANESE_ERAS.len() - 1]);
                            start.0.checked_add(rolled_year)?.checked_sub(1)?
                        }
                        _ => {
                            if era == 0 {
                                1i64.checked_sub(rolled_year)?
                            } else {
                                rolled_year
                            }
                        }
                    };
                    if !(-MAX_CALENDAR_YEAR..=MAX_CALENDAR_YEAR).contains(&gregorian_year) {
                        return None;
                    }
                    let first_day = if kind == Kind::Iso8601 {
                        days_from_civil(gregorian_year, rolled_month, 1)
                    } else {
                        days_from_apple_gregorian(gregorian_year, rolled_month, 1)
                    };
                    i128::from(first_day)
                }
            };
            let total_days = first + i128::from(day) - 1;
            if !(i128::from(MIN_CALENDAR_DAYS)..=i128::from(MAX_CALENDAR_DAYS)).contains(&total_days) {
                return None;
            }
            total_days as i64
        }
    };
    wall_of_checked(days, hour, minute, second, nanosecond)
}

/// Checked wall-clock conversion for non-leap months.
#[allow(clippy::too_many_arguments)]
pub fn cal_wall_checked(
    kind: Kind,
    era: i64,
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    nanosecond: i64,
) -> Option<f64> {
    cal_wall_leap_checked(kind, era, year, month, false, day, hour, minute, second, nanosecond)
}

/// Computes wall-clock seconds for a known-valid calendar date, falling back to `0.0` if out of range.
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
    cal_wall_checked(kind, era, year, month, day, hour, minute, second, nanosecond).unwrap_or(0.0)
}

/// Returns `(week_of_year, year_for_week_of_year)` for `days` under the given week rules.
pub fn week_of_year(days: i64, first_weekday: i64, min_days: i64) -> (i64, i64) {
    let (year, _, _) = apple_gregorian_from_days(days);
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
    wall_of_checked(days, hour, minute, second, nanosecond).unwrap_or(0.0)
}

fn wall_of_checked(days: i64, hour: i64, minute: i64, second: i64, nanosecond: i64) -> Option<f64> {
    let whole_seconds = i128::from(days)
        .checked_mul(i128::from(SECONDS_PER_DAY))?
        .checked_add(i128::from(hour).checked_mul(i128::from(SECONDS_PER_HOUR))?)?
        .checked_add(i128::from(minute).checked_mul(i128::from(SECONDS_PER_MINUTE))?)?
        .checked_add(i128::from(second))?;
    let min_seconds = i128::from(MIN_CALENDAR_DAYS) * i128::from(SECONDS_PER_DAY);
    let max_seconds = i128::from(MAX_CALENDAR_DAYS) * i128::from(SECONDS_PER_DAY);
    if !(min_seconds..=max_seconds).contains(&whole_seconds) {
        return None;
    }
    let result = whole_seconds as f64 + nanosecond as f64 / NANOS_PER_SECOND as f64;
    result.is_finite().then_some(result)
}

/// Splits wall-clock seconds since 1970 into `(days, hour, minute, second, nanosecond)`.
pub(super) fn split_wall(wall: f64) -> (i64, i64, i64, i64, i64) {
    let min_seconds = (MIN_CALENDAR_DAYS as f64) * (SECONDS_PER_DAY as f64);
    let max_seconds = (MAX_CALENDAR_DAYS as f64) * (SECONDS_PER_DAY as f64);
    let clamped = if wall.is_finite() {
        wall.clamp(min_seconds, max_seconds)
    } else {
        0.0
    };
    let mut whole = clamped.floor() as i64;
    let mut nanos = ((clamped - clamped.floor()) * NANOS_PER_SECOND as f64).round() as i64;
    if nanos >= NANOS_PER_SECOND {
        whole = whole.saturating_add(1);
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
    match kind {
        Kind::Gregorian | Kind::Iso8601 | Kind::Buddhist | Kind::Japanese | Kind::RepublicOfChina => Kind::Gregorian,
        other => other,
    }
}

/// Returns the first day (since 1970-01-01) of week 1 of Gregorian `year`.
pub(super) fn week_one_start(year: i64, first_weekday: i64, min_days: i64) -> i64 {
    let jan_first = days_from_apple_gregorian(year, 1, 1);
    let back = (weekday_of(jan_first) - first_weekday).rem_euclid(7);
    let start = jan_first - back;
    if 7 - back >= min_days {
        start
    } else {
        start + 7
    }
}

pub(super) fn islamic_to_julian_day(year: i64, month: i64, day: i64) -> i64 {
    let wide_year = i128::from(year);
    (i128::from(day)
        + (29.5 * (month - 1) as f64).ceil() as i128
        + (wide_year - 1) * 354
        + (3 + 11 * wide_year).div_euclid(30)
        + i128::from(ISLAMIC_EPOCH_JULIAN)) as i64
}

pub(super) fn islamic_from_days(days: i64) -> (i64, i64, i64) {
    let julian_day = i128::from(days) + i128::from(JULIAN_UNIX_EPOCH);
    let year = ((30 * (julian_day - i128::from(ISLAMIC_EPOCH_JULIAN + 1)) + 10_646).div_euclid(10_631)) as i64;
    let month =
        (((julian_day as i64 - 29 - islamic_to_julian_day(year, 1, 1)) as f64 / 29.5).ceil() as i64 + 1).clamp(1, 12);
    (
        year,
        month,
        julian_day as i64 - islamic_to_julian_day(year, month, 1) + 1,
    )
}

fn persian_to_julian_day(year: i64, month: i64, day: i64) -> i64 {
    let wide_year = i128::from(year);
    let epoch_base = wide_year - if wide_year >= 0 { 474 } else { 473 };
    let epoch_year = 474 + epoch_base.rem_euclid(2820);
    let month_days = if month <= 7 {
        (i128::from(month) - 1) * 31
    } else {
        (i128::from(month) - 1) * 30 + 6
    };
    (i128::from(day)
        + month_days
        + (epoch_year * 682 - 110).div_euclid(2816)
        + (epoch_year - 1) * 365
        + epoch_base.div_euclid(2820) * 1_029_983
        + i128::from(PERSIAN_EPOCH_JULIAN - 1)) as i64
}

fn persian_from_days(days: i64) -> (i64, i64, i64) {
    let julian_day = i128::from(days) + i128::from(JULIAN_UNIX_EPOCH);
    let since_epoch = julian_day - i128::from(persian_to_julian_day(475, 1, 1));
    let cycle = since_epoch.div_euclid(1_029_983);
    let cycle_day = since_epoch.rem_euclid(1_029_983);
    let year_in_cycle = if cycle_day == 1_029_982 {
        2820
    } else {
        let leap_blocks = cycle_day / 366;
        let remainder = cycle_day % 366;
        (2134 * leap_blocks + 2816 * remainder + 2815) / 1_028_522 + leap_blocks + 1
    };
    let mut year = (year_in_cycle + 2820 * cycle + 474) as i64;
    if year <= 0 {
        year -= 1;
    }
    let day_of_year = julian_day as i64 - persian_to_julian_day(year, 1, 1) + 1;
    let month = if day_of_year <= 186 {
        (day_of_year + 30) / 31
    } else {
        (day_of_year - 6 + 29) / 30
    };
    let day = julian_day as i64 - persian_to_julian_day(year, month, 1) + 1;
    (year, month, day)
}
