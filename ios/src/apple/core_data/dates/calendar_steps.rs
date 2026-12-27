//! Month and year stepping over real per-year month sequences for all `NSCalendar` families.
//!
//! Handles 12-month calendars in O(1) checked arithmetic and 12/13-month calendars (Hebrew,
//! Chinese, Dangi, Coptic, Ethiopic) by walking each year's actual month and leap-month sequence.
//!
//! Used by `super::calendar_math` (re-exported publicly to `calendar` and `component_math`).
//! Uses `super::calendar_math` and `super::world_calendars`.
//!
//! Main parts, in order: `year_months`, signed-year helpers, `add_months_checked` / `add_months`,
//! `add_years_checked`, and `months_between` / `years_between`.

use super::calendar_math::{
    arithmetic_kind, cal_date, cal_wall_checked, cal_wall_leap_checked, split_wall, CalDate, Kind, MAX_CALENDAR_YEAR,
};
use super::world_calendars;

const AMETE_ALEM_OFFSET: i64 = 5500;

/// Returns the ordered `(month_number, is_leap_month, days_in_month)` sequence for `(era, year)`.
pub fn year_months(kind: Kind, era: i64, year: i64) -> Vec<(i64, bool, i64)> {
    match kind {
        Kind::Hebrew => world_calendars::hebrew_year_months(year),
        Kind::Chinese => world_calendars::lunisolar_year_months(era, year, false),
        Kind::Dangi => world_calendars::lunisolar_year_months(era, year, true),
        Kind::Coptic | Kind::Ethiopic => {
            let signed = if era == 0 { 1 - year } else { year };
            world_calendars::alexandrian_year_months(signed)
        }
        Kind::EthiopicAmeteAlem => world_calendars::alexandrian_year_months(year - AMETE_ALEM_OFFSET),
        _ => (1..=12)
            .map(|month| {
                let start = cal_wall_checked(kind, era, year, month, 1, 0, 0, 0, 0)
                    .map(|wall| split_wall(wall).0)
                    .unwrap_or(0);
                let next_year = if month == 12 { year + 1 } else { year };
                let next_month = if month == 12 { 1 } else { month + 1 };
                let end = cal_wall_checked(kind, era, next_year, next_month, 1, 0, 0, 0, 0)
                    .map(|wall| split_wall(wall).0)
                    .unwrap_or(start + 30);
                (month, false, (end - start).clamp(28, 31))
            })
            .collect(),
    }
}

/// Adds `months` using each year's real month sequence, returning `None` on overflow/out-of-range.
pub fn add_months_checked(kind: Kind, wall: f64, months: i64) -> Option<f64> {
    if !wall.is_finite() {
        return None;
    }
    if months == 0 {
        return Some(wall);
    }
    let kind = arithmetic_kind(kind);
    let date = cal_date(kind, wall);
    if is_variable_month_calendar(kind) {
        let mut signed_year = signed_year_of(kind, date.era, date.year)?;
        let mut current_months = year_months(kind, date.era, date.year);
        let mut slot = current_months
            .iter()
            .position(|&(month, is_leap, _)| month == date.month && is_leap == date.is_leap_month)
            .or_else(|| current_months.iter().position(|&(month, _, _)| month == date.month))
            .unwrap_or(0) as i64;
        let mut remaining = i128::from(months);
        if remaining.abs() > i128::from(MAX_CALENDAR_YEAR) * 14 {
            return None;
        }
        while remaining > 0 {
            let left_in_year = i128::from(current_months.len() as i64 - 1 - slot);
            if remaining <= left_in_year {
                slot += remaining as i64;
                remaining = 0;
            } else {
                remaining -= left_in_year + 1;
                signed_year = signed_year.checked_add(1)?;
                if !(-MAX_CALENDAR_YEAR..=MAX_CALENDAR_YEAR).contains(&signed_year) {
                    return None;
                }
                let (next_era, next_year) = era_and_year_of(kind, signed_year);
                current_months = year_months(kind, next_era, next_year);
                slot = 0;
            }
        }
        while remaining < 0 {
            if -remaining <= i128::from(slot) {
                slot += remaining as i64;
                remaining = 0;
            } else {
                remaining += i128::from(slot) + 1;
                signed_year = signed_year.checked_sub(1)?;
                if !(-MAX_CALENDAR_YEAR..=MAX_CALENDAR_YEAR).contains(&signed_year) {
                    return None;
                }
                let (previous_era, previous_year) = era_and_year_of(kind, signed_year);
                current_months = year_months(kind, previous_era, previous_year);
                slot = current_months.len() as i64 - 1;
            }
        }
        let (target_era, target_year) = era_and_year_of(kind, signed_year);
        let (target_month, target_leap, target_length) = current_months[slot as usize];
        let clamped_day = date.day.clamp(1, target_length);
        return cal_wall_leap_checked(
            kind,
            target_era,
            target_year,
            target_month,
            target_leap,
            clamped_day,
            date.hour,
            date.minute,
            date.second,
            date.nanosecond,
        );
    }

    let signed_year = signed_year_of(kind, date.era, date.year)?;
    let total = i128::from(signed_year) * 12 + i128::from(date.month - 1) + i128::from(months);
    let target_signed_year = i64::try_from(total.div_euclid(12)).ok()?;
    if !(-MAX_CALENDAR_YEAR..=MAX_CALENDAR_YEAR).contains(&target_signed_year) {
        return None;
    }
    let (target_era, target_year) = era_and_year_of(kind, target_signed_year);
    let target_month = (total.rem_euclid(12) + 1) as i64;
    let mut day = date.day;
    loop {
        let result = cal_wall_checked(
            kind,
            target_era,
            target_year,
            target_month,
            day,
            date.hour,
            date.minute,
            date.second,
            date.nanosecond,
        )?;
        if cal_date(kind, result).month == target_month || day <= 1 {
            return Some(result);
        }
        day -= 1;
    }
}

/// Adds `months` to `wall`, returning `wall` unchanged if the result exceeds calendar bounds.
pub fn add_months(kind: Kind, wall: f64, months: i64) -> f64 {
    add_months_checked(kind, wall, months).unwrap_or(wall)
}

/// Adds `years` to `wall`, preserving leap months when present and clamping the day to month end.
pub fn add_years_checked(kind: Kind, wall: f64, years: i64) -> Option<f64> {
    if !wall.is_finite() {
        return None;
    }
    if years == 0 {
        return Some(wall);
    }
    let kind = arithmetic_kind(kind);
    if !is_variable_month_calendar(kind) {
        return add_months_checked(kind, wall, years.checked_mul(12)?);
    }
    let date = cal_date(kind, wall);
    let target_signed = signed_year_of(kind, date.era, date.year)?.checked_add(years)?;
    if !(-MAX_CALENDAR_YEAR..=MAX_CALENDAR_YEAR).contains(&target_signed) {
        return None;
    }
    let (target_era, target_year) = era_and_year_of(kind, target_signed);
    let months = year_months(kind, target_era, target_year);
    let &(target_month, target_leap, target_length) = months
        .iter()
        .find(|&&(month, is_leap, _)| month == date.month && is_leap == date.is_leap_month)
        .or_else(|| {
            months
                .iter()
                .find(|&&(month, is_leap, _)| month == date.month && !is_leap)
        })
        .or_else(|| {
            if kind == Kind::Hebrew && date.month == 6 {
                months.iter().find(|&&(month, _, _)| month == 7)
            } else {
                months.last()
            }
        })?;
    let clamped_day = date.day.clamp(1, target_length);
    cal_wall_leap_checked(
        kind,
        target_era,
        target_year,
        target_month,
        target_leap,
        clamped_day,
        date.hour,
        date.minute,
        date.second,
        date.nanosecond,
    )
}

/// Returns the signed count of calendar months between `start` and `end`.
pub fn months_between(kind: Kind, start: &CalDate, end: &CalDate) -> i64 {
    let kind = arithmetic_kind(kind);
    let Some(start_year) = signed_year_of(kind, start.era, start.year) else {
        return 0;
    };
    let Some(end_year) = signed_year_of(kind, end.era, end.year) else {
        return 0;
    };
    if !is_variable_month_calendar(kind) {
        return (end_year - start_year).saturating_mul(12) + (end.month - start.month);
    }
    let slot_in = |era: i64, year: i64, month: i64, is_leap: bool| -> i64 {
        let months = year_months(kind, era, year);
        months
            .iter()
            .position(|&(entry_month, entry_leap, _)| entry_month == month && entry_leap == is_leap)
            .or_else(|| months.iter().position(|&(entry_month, _, _)| entry_month == month))
            .unwrap_or(0) as i64
    };
    let start_slot = slot_in(start.era, start.year, start.month, start.is_leap_month);
    let end_slot = slot_in(end.era, end.year, end.month, end.is_leap_month);
    if start_year == end_year {
        return end_slot - start_slot;
    }
    let (low_year, high_year, sign) = if end_year > start_year {
        (start_year, end_year, 1i64)
    } else {
        (end_year, start_year, -1i64)
    };
    let mut total = 0i64;
    for year in low_year..high_year {
        let (era, calendar_year) = era_and_year_of(kind, year);
        total = total.saturating_add(year_months(kind, era, calendar_year).len() as i64);
    }
    sign * total + (end_slot - start_slot)
}

/// Returns the signed calendar year difference between `start` and `end`.
pub fn years_between(kind: Kind, start: &CalDate, end: &CalDate) -> i64 {
    let kind = arithmetic_kind(kind);
    match (
        signed_year_of(kind, start.era, start.year),
        signed_year_of(kind, end.era, end.year),
    ) {
        (Some(from_year), Some(to_year)) => to_year.saturating_sub(from_year),
        _ => end.year.saturating_sub(start.year),
    }
}

fn is_variable_month_calendar(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Hebrew | Kind::Chinese | Kind::Dangi | Kind::Coptic | Kind::Ethiopic | Kind::EthiopicAmeteAlem
    )
}

fn signed_year_of(kind: Kind, era: i64, year: i64) -> Option<i64> {
    match kind {
        Kind::Chinese | Kind::Dangi => world_calendars::lunisolar_extended_year(era, year),
        Kind::Gregorian | Kind::Iso8601 | Kind::Coptic | Kind::Ethiopic => {
            if era == 0 {
                1i64.checked_sub(year)
            } else {
                Some(year)
            }
        }
        _ => Some(year),
    }
}

fn era_and_year_of(kind: Kind, signed_year: i64) -> (i64, i64) {
    match kind {
        Kind::Chinese | Kind::Dangi => world_calendars::lunisolar_era_and_year(signed_year),
        Kind::Gregorian | Kind::Iso8601 | Kind::Coptic | Kind::Ethiopic => {
            if signed_year > 0 {
                (1, signed_year)
            } else {
                (0, 1 - signed_year)
            }
        }
        _ => (0, signed_year),
    }
}
