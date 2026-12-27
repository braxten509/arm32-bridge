//! Calendar unit bitmasks, component slot tables, and pure component arithmetic.
//!
//! Used by `super` (re-exporting `components_of`, `difference`, `wall_from_components`),
//! `super::{calendar, components, date_formatter, parse_pattern}`, and unit tests. Uses
//! `super::calendar_math`, `super::time_zone::resolve_wall`, and `super::UNDEFINED`.
//!
//! Main parts, in order: `NSCalendarUnit` bitmasks and slot index constants, public
//! `components_of`, `components_of_full`, `difference`, and `wall_from_components`, and
//! internal `add_components`.

use super::calendar_math::{
    add_months, add_months_checked, add_years_checked, arithmetic_kind, cal_date, cal_wall_checked,
    cal_wall_leap_checked, months_between, wall_of, week_of_month, week_of_year, week_one_start, weekday_of,
    years_between, Kind, NANOS_PER_SECOND, SECONDS_PER_DAY, SECONDS_PER_HOUR, SECONDS_PER_MINUTE,
};
use super::time_zone::resolve_wall;
use super::UNDEFINED;

const SECONDS_PER_WEEK: f64 = 604_800.0;

// NSCalendarUnit bits.
pub(super) const UNIT_ERA: u64 = 1 << 1;
pub(super) const UNIT_YEAR: u64 = 1 << 2;
pub(super) const UNIT_MONTH: u64 = 1 << 3;
pub(super) const UNIT_DAY: u64 = 1 << 4;
pub(super) const UNIT_HOUR: u64 = 1 << 5;
pub(super) const UNIT_MINUTE: u64 = 1 << 6;
pub(super) const UNIT_SECOND: u64 = 1 << 7;
pub(super) const UNIT_WEEK: u64 = 1 << 8;
pub(super) const UNIT_WEEKDAY: u64 = 1 << 9;
pub(super) const UNIT_WEEKDAY_ORDINAL: u64 = 1 << 10;
pub(super) const UNIT_QUARTER: u64 = 1 << 11;
pub(super) const UNIT_WEEK_OF_MONTH: u64 = 1 << 12;
pub(super) const UNIT_WEEK_OF_YEAR: u64 = 1 << 13;
pub(super) const UNIT_YEAR_FOR_WEEK: u64 = 1 << 14;
pub(super) const UNIT_NANOSECOND: u64 = 1 << 15;
pub(super) const UNIT_CALENDAR: u64 = 1 << 20;
pub(super) const UNIT_TIME_ZONE: u64 = 1 << 21;

// Component slots.
pub(super) const ERA: usize = 0;
pub(super) const YEAR: usize = 1;
pub(super) const MONTH: usize = 2;
pub(super) const DAY: usize = 3;
pub(super) const HOUR: usize = 4;
pub(super) const MINUTE: usize = 5;
pub(super) const SECOND: usize = 6;
pub(super) const NANOSECOND: usize = 7;
pub(super) const WEEKDAY: usize = 8;
pub(super) const WEEKDAY_ORDINAL: usize = 9;
pub(super) const QUARTER: usize = 10;
pub(super) const WEEK_OF_MONTH: usize = 11;
pub(super) const WEEK_OF_YEAR: usize = 12;
pub(super) const YEAR_FOR_WEEK: usize = 13;
pub(super) const WEEK: usize = 14;
pub(super) const SLOTS: usize = 15;

pub(super) const UNIT_SLOTS: [(u64, usize); SLOTS] = [
    (UNIT_ERA, ERA),
    (UNIT_YEAR, YEAR),
    (UNIT_MONTH, MONTH),
    (UNIT_DAY, DAY),
    (UNIT_HOUR, HOUR),
    (UNIT_MINUTE, MINUTE),
    (UNIT_SECOND, SECOND),
    (UNIT_NANOSECOND, NANOSECOND),
    (UNIT_WEEKDAY, WEEKDAY),
    (UNIT_WEEKDAY_ORDINAL, WEEKDAY_ORDINAL),
    (UNIT_QUARTER, QUARTER),
    (UNIT_WEEK_OF_MONTH, WEEK_OF_MONTH),
    (UNIT_WEEK_OF_YEAR, WEEK_OF_YEAR),
    (UNIT_YEAR_FOR_WEEK, YEAR_FOR_WEEK),
    (UNIT_WEEK, WEEK),
];

/// Returns every calendar component slot and the `is_leap_month` flag for `wall` in `kind`.
pub fn components_of_full(kind: Kind, wall: f64, first_weekday: i64, min_days: i64) -> ([i64; SLOTS], bool) {
    let date = cal_date(kind, wall);
    let (week, week_year) = week_of_year(date.days, first_weekday, min_days);
    let mut values = [0; SLOTS];
    values[ERA] = date.era;
    values[YEAR] = date.year;
    values[MONTH] = date.month;
    values[DAY] = date.day;
    values[HOUR] = date.hour;
    values[MINUTE] = date.minute;
    values[SECOND] = date.second;
    values[NANOSECOND] = date.nanosecond;
    values[WEEKDAY] = weekday_of(date.days);
    values[WEEKDAY_ORDINAL] = (date.day - 1) / 7 + 1;
    values[QUARTER] = (date.month - 1) / 3 + 1;
    values[WEEK_OF_MONTH] = week_of_month(&date, first_weekday, min_days);
    values[WEEK_OF_YEAR] = week;
    values[WEEK] = week;
    values[YEAR_FOR_WEEK] = week_year + (date.year - date.gregorian_year);
    (values, date.is_leap_month)
}

/// Returns every calendar component slot for wall-clock `wall` in `kind`.
pub fn components_of(kind: Kind, wall: f64, first_weekday: i64, min_days: i64) -> [i64; SLOTS] {
    components_of_full(kind, wall, first_weekday, min_days).0
}

/// Computes the calendar difference between two Unix timestamps in the requested `units`.
///
/// Larger units (years, months, weeks, days) advance on the zone's wall clock, while hours and
/// smaller units count elapsed real seconds (so a spring-forward day has 23 hours).
pub fn difference(kind: Kind, units: u64, from: f64, to: f64, offset: &dyn Fn(f64) -> i64) -> [i64; SLOTS] {
    let mut values = [UNDEFINED; SLOTS];
    let wall_of_moment = |unix: f64| unix + offset(unix) as f64;
    let to_wall = wall_of_moment(to);
    let (mut wall, mut unix) = (wall_of_moment(from), from);
    let forward = to >= from;
    let step = if forward { 1 } else { -1 };
    let passed = |candidate_wall: f64| {
        let resolved_unix = resolve_wall(candidate_wall, offset);
        if forward {
            resolved_unix > to
        } else {
            resolved_unix < to
        }
    };
    let arithmetic = arithmetic_kind(kind);
    if units & UNIT_ERA != 0 {
        values[ERA] = 0;
    }
    // Moves the wall clock by a whole count found by `count`.
    let mut advance = |slots: &[(u64, usize)], count: &dyn Fn(f64) -> i64, apply: &dyn Fn(f64, i64) -> f64| {
        if !slots.iter().any(|(unit, _)| units & unit != 0) {
            return;
        }
        let mut delta = count(wall);
        while delta != 0 && passed(apply(wall, delta)) {
            delta -= step;
        }
        for (unit, slot) in slots {
            if units & unit != 0 {
                values[*slot] = delta;
            }
        }
        if delta != 0 {
            wall = apply(wall, delta);
            unix = resolve_wall(wall, offset);
        }
    };
    advance(
        &[(UNIT_YEAR, YEAR)],
        &|current_wall| {
            years_between(
                arithmetic,
                &cal_date(arithmetic, current_wall),
                &cal_date(arithmetic, to_wall),
            )
        },
        &|current_wall, delta| add_years_checked(kind, current_wall, delta).unwrap_or(current_wall),
    );
    advance(
        &[(UNIT_MONTH, MONTH)],
        &|current_wall| {
            let (start_date, end_date) = (cal_date(arithmetic, current_wall), cal_date(arithmetic, to_wall));
            months_between(arithmetic, &start_date, &end_date)
        },
        &|current_wall, delta| add_months(kind, current_wall, delta),
    );
    for (slots, size) in [
        (
            &[
                (UNIT_WEEK_OF_YEAR, WEEK_OF_YEAR),
                (UNIT_WEEK_OF_MONTH, WEEK_OF_MONTH),
                (UNIT_WEEK, WEEK),
            ][..],
            SECONDS_PER_WEEK,
        ),
        (&[(UNIT_DAY, DAY)][..], SECONDS_PER_DAY as f64),
    ] {
        advance(
            slots,
            &|current_wall| ((to_wall - current_wall) / size).trunc() as i64,
            &|current_wall, delta| current_wall + delta as f64 * size,
        );
    }
    let mut rest = to - unix;
    let mut take = |slot_units: &[(u64, usize)], size: f64, rest: &mut f64| {
        if slot_units.iter().any(|(unit, _)| units & unit != 0) {
            let count = (*rest / size).trunc();
            *rest -= count * size;
            for (unit, slot) in slot_units {
                if units & unit != 0 {
                    values[*slot] = count as i64;
                }
            }
        }
    };
    take(&[(UNIT_HOUR, HOUR)], SECONDS_PER_HOUR as f64, &mut rest);
    take(&[(UNIT_MINUTE, MINUTE)], SECONDS_PER_MINUTE as f64, &mut rest);
    take(&[(UNIT_SECOND, SECOND)], 1.0, &mut rest);
    if units & UNIT_NANOSECOND != 0 {
        values[NANOSECOND] = (rest * NANOS_PER_SECOND as f64).round() as i64;
    }
    for (unit, slot) in [
        (UNIT_WEEKDAY, WEEKDAY),
        (UNIT_WEEKDAY_ORDINAL, WEEKDAY_ORDINAL),
        (UNIT_QUARTER, QUARTER),
        (UNIT_YEAR_FOR_WEEK, YEAR_FOR_WEEK),
    ] {
        if units & unit != 0 {
            values[slot] = 0;
        }
    }
    values
}

/// Converts component slots and `is_leap_month` into wall-clock seconds, or `None` if out of range.
pub fn wall_from_components_checked(
    kind: Kind,
    values: &[i64; SLOTS],
    is_leap_month: bool,
    first_weekday: i64,
    min_days: i64,
    now_era: i64,
) -> Option<f64> {
    let get = |slot: usize, default: i64| {
        if values[slot] == UNDEFINED {
            default
        } else {
            values[slot]
        }
    };
    let (hour, minute, second, nanos) = (get(HOUR, 0), get(MINUTE, 0), get(SECOND, 0), get(NANOSECOND, 0));
    let week = if values[WEEK_OF_YEAR] != UNDEFINED {
        values[WEEK_OF_YEAR]
    } else {
        values[WEEK]
    };
    if values[MONTH] == UNDEFINED
        && values[DAY] == UNDEFINED
        && week != UNDEFINED
        && matches!(
            kind,
            Kind::Gregorian | Kind::Iso8601 | Kind::Buddhist | Kind::Japanese | Kind::RepublicOfChina
        )
    {
        let year = if values[YEAR_FOR_WEEK] != UNDEFINED {
            values[YEAR_FOR_WEEK]
        } else {
            get(YEAR, 1)
        };
        let mid_wall = cal_wall_checked(kind, get(ERA, now_era), year, 7, 1, 0, 0, 0, 0)?;
        let gregorian_year = cal_date(kind, mid_wall).gregorian_year;
        let start = week_one_start(gregorian_year, first_weekday, min_days)
            .checked_add(week.checked_sub(1)?.checked_mul(7)?)?;
        let weekday = get(WEEKDAY, first_weekday);
        let day = start.checked_add((weekday.checked_sub(first_weekday)?).rem_euclid(7))?;
        return Some(wall_of(day, hour, minute, second, nanos));
    }
    let (era, year, month) = (get(ERA, now_era), get(YEAR, 1), get(MONTH, 1));
    if values[DAY] == UNDEFINED && values[WEEKDAY] != UNDEFINED {
        let first_wall = cal_wall_leap_checked(kind, era, year, month, is_leap_month, 1, 0, 0, 0, 0)?;
        let first = cal_date(kind, first_wall).days;
        let ordinal = get(WEEKDAY_ORDINAL, 1);
        let day = first
            .checked_add((values[WEEKDAY].checked_sub(weekday_of(first))?).rem_euclid(7))?
            .checked_add(ordinal.checked_sub(1)?.checked_mul(7)?)?;
        return Some(wall_of(day, hour, minute, second, nanos));
    }
    cal_wall_leap_checked(
        kind,
        era,
        year,
        month,
        is_leap_month,
        get(DAY, 1),
        hour,
        minute,
        second,
        nanos,
    )
}

/// Converts component slot `values` into wall-clock seconds using iOS defaults for missing fields.
pub fn wall_from_components(kind: Kind, values: &[i64; SLOTS], first_weekday: i64, min_days: i64, now_era: i64) -> f64 {
    wall_from_components_checked(kind, values, false, first_weekday, min_days, now_era).unwrap_or(0.0)
}

/// Adds component offsets to Unix timestamp `unix`, returning `unix` unchanged if out of range.
pub(super) fn add_components(kind: Kind, unix: f64, values: &[i64; SLOTS], offset: &dyn Fn(f64) -> i64) -> f64 {
    let get = |slot: usize| if values[slot] == UNDEFINED { 0 } else { values[slot] };
    let years = get(YEAR);
    let Some(months) = get(QUARTER)
        .checked_mul(3)
        .and_then(|quarter_months| quarter_months.checked_add(get(MONTH)))
    else {
        return unix;
    };
    let Some(weeks) = get(WEEK_OF_YEAR)
        .checked_add(get(WEEK_OF_MONTH))
        .and_then(|week_total| week_total.checked_add(get(WEEK)))
    else {
        return unix;
    };
    let Some(days) = weeks
        .checked_mul(7)
        .and_then(|week_days| week_days.checked_add(get(DAY)))
        .and_then(|total_days| total_days.checked_add(get(WEEKDAY)))
        .and_then(|total_days| {
            get(WEEKDAY_ORDINAL)
                .checked_mul(7)
                .and_then(|ordinal_days| total_days.checked_add(ordinal_days))
        })
    else {
        return unix;
    };
    let unix = if years == 0 && months == 0 && days == 0 {
        unix
    } else {
        let mut wall = unix + offset(unix) as f64;
        if years != 0 {
            let Some(next) = add_years_checked(kind, wall, years) else {
                return unix;
            };
            wall = next;
        }
        if months != 0 {
            let Some(next) = add_months_checked(kind, wall, months) else {
                return unix;
            };
            wall = next;
        }
        let Some(day_seconds) = days.checked_mul(SECONDS_PER_DAY) else {
            return unix;
        };
        let next_wall = wall + day_seconds as f64;
        if !next_wall.is_finite() {
            return unix;
        }
        resolve_wall(next_wall, offset)
    };
    let extra_seconds = i128::from(get(HOUR)) * i128::from(SECONDS_PER_HOUR)
        + i128::from(get(MINUTE)) * i128::from(SECONDS_PER_MINUTE)
        + i128::from(get(SECOND));
    let result = unix + extra_seconds as f64 + get(NANOSECOND) as f64 / NANOS_PER_SECOND as f64;
    if result.is_finite() {
        result
    } else {
        unix
    }
}
