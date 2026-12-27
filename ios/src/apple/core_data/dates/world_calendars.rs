//! Non-Gregorian calendar arithmetic for Islamic, Hebrew, Indian, Coptic, Ethiopic, and Chinese.
//!
//! Uses widened `i128` and checked arithmetic so extreme inputs cannot overflow or panic, and
//! preserves Chinese/Dangi leap months and 13-month Hebrew/Alexandrian year sequences.
//!
//! Used by `super::calendar_math` (`cal_date`, `cal_wall_leap_checked`, `year_months`) and
//! `super::format_symbols` (`is_hebrew_leap_year`).
//!
//! Uses `super::calendar_math` civil/Islamic helpers and `language_data::supplemental` for
//! the ICU Umm al-Qura (Unicode-3.0) and Meeus Chinese/Dangi tables.
//!
//! Main parts, in order: epoch and range constants, Umm al-Qura and tabular Islamic conversions,
//! Hebrew molad/dehiyyot math, Indian Saka math, Coptic/Ethiopic Alexandrian math, and
//! Chinese/Dangi lunisolar conversions.

use super::calendar_math::{
    civil_from_days, days_from_civil, islamic_from_days, islamic_to_julian_day, JULIAN_UNIX_EPOCH, MAX_CALENDAR_DAYS,
    MAX_CALENDAR_YEAR, MIN_CALENDAR_DAYS,
};
use crate::apple::core_data::language_data::supplemental::{supplemental, LunisolarTable};

/// Unix day of 1 Tishri 1 AM (Julian Day 347,998).
const HEBREW_EPOCH_DAYS: i64 = -2_092_590;
/// Unix day of 1 Thout 1 AM (Julian 284-08-29, Julian Day 1,825,030).
const COPTIC_EPOCH_DAYS: i64 = -615_558;
/// Unix day of 1 Meskerem 1 (Julian 8-08-29, Julian Day 1,724,221).
const ETHIOPIC_EPOCH_DAYS: i64 = -716_367;
const AMETE_ALEM_OFFSET: i64 = 5500;
const INDIAN_SAKA_OFFSET: i64 = 78;
const CHINESE_CYCLE_EPOCH_OFFSET: i64 = 2636;
const MEAN_SYNODIC_MONTH: f64 = 29.530_588_861;
const MEAN_TROPICAL_YEAR: f64 = 365.242_19;

fn check_year(year: i64) -> Option<i64> {
    (-MAX_CALENDAR_YEAR..=MAX_CALENDAR_YEAR).contains(&year).then_some(year)
}

fn check_days(days: i128) -> Option<i64> {
    let min_days = i128::from(MIN_CALENDAR_DAYS);
    let max_days = i128::from(MAX_CALENDAR_DAYS);
    (min_days..=max_days).contains(&days).then_some(days as i64)
}

// ----- Umm al-Qura & Tabular Islamic -----

/// Converts days since 1970-01-01 to `(era, year, month, day)` in the Umm al-Qura calendar.
pub(super) fn umm_al_qura_from_days(days: i64) -> (i64, i64, i64, i64) {
    let table = &supplemental().umm_al_qura;
    if days >= table.epoch_days {
        let mut cursor = table.epoch_days;
        for (offset, &mask) in table.month_masks.iter().enumerate() {
            let year_days = 12 * 29 + i64::from(mask.count_ones());
            if days < cursor + year_days {
                let year = table.start_year + offset as i64;
                let mut remainder = days - cursor;
                for month in 1..=12i64 {
                    let length = if (mask & (1 << (month - 1))) != 0 { 30 } else { 29 };
                    if remainder < length {
                        return (0, year, month, remainder + 1);
                    }
                    remainder -= length;
                }
            }
            cursor += year_days;
        }
    }
    let (year, month, day) = islamic_from_days(days);
    (0, year, month, day)
}

/// Converts Umm al-Qura `(year, month, day)` to days since 1970-01-01, or `None` if out of range.
pub(super) fn umm_al_qura_to_days_checked(year: i64, month: i64, day: i64) -> Option<i64> {
    let zero_month = i128::from(month) - 1;
    let adjusted_year = i128::from(year) + zero_month.div_euclid(12);
    let year = check_year(i64::try_from(adjusted_year).ok()?)?;
    let month = (zero_month.rem_euclid(12) + 1) as i64;
    let table = &supplemental().umm_al_qura;
    let end_year = table.start_year + table.month_masks.len() as i64 - 1;
    if (table.start_year..=end_year).contains(&year) {
        let mut cursor = i128::from(table.epoch_days);
        for index in 0..(year - table.start_year) as usize {
            let mask = table.month_masks[index];
            cursor += 12 * 29 + i128::from(mask.count_ones());
        }
        let mask = table.month_masks[(year - table.start_year) as usize];
        for prior_month in 1..month {
            cursor += if (mask & (1 << (prior_month - 1))) != 0 { 30 } else { 29 };
        }
        return check_days(cursor + i128::from(day) - 1);
    }
    check_days(i128::from(islamic_to_julian_day(year, month, 1)) - i128::from(JULIAN_UNIX_EPOCH) + i128::from(day) - 1)
}

/// Converts days since 1970-01-01 to `(era, year, month, day)` in `islamic-tbla` (Thursday epoch).
pub(super) fn islamic_tabular_from_days(days: i64) -> (i64, i64, i64, i64) {
    let (year, month, day) = islamic_from_days(days.saturating_add(1));
    (0, year, month, day)
}

/// Converts `islamic-tbla` `(year, month, day)` to days since 1970-01-01, or `None` if out of range.
pub(super) fn islamic_tabular_to_days_checked(year: i64, month: i64, day: i64) -> Option<i64> {
    let zero_month = i128::from(month) - 1;
    let adjusted_year = i128::from(year) + zero_month.div_euclid(12);
    let year = check_year(i64::try_from(adjusted_year).ok()?)?;
    let month = (zero_month.rem_euclid(12) + 1) as i64;
    check_days(
        i128::from(islamic_to_julian_day(year, month, 1)) - i128::from(JULIAN_UNIX_EPOCH) - 1 + i128::from(day) - 1,
    )
}

// ----- Hebrew Calendar (molad + dehiyyot, ICU/CLDR month numbering 1..13) -----

/// Returns whether Hebrew `year` is a 13-month leap year (`Adar I` = 6, `Adar II` = 7).
pub(super) fn is_hebrew_leap_year(year: i64) -> bool {
    (7 * i128::from(year) + 1).rem_euclid(19) < 7
}

fn hebrew_elapsed_days(year: i64) -> i128 {
    let wide_year = i128::from(year);
    let months = (235 * wide_year - 234).div_euclid(19);
    let parts = 12_084 + 13_753 * months;
    let mut days = months * 29 + parts.div_euclid(25_920);
    if (3 * (days + 1)).rem_euclid(7) < 3 {
        days += 1;
    }
    days
}

fn hebrew_new_year_delay(year: i64) -> i128 {
    let previous = hebrew_elapsed_days(year - 1);
    let current = hebrew_elapsed_days(year);
    let next = hebrew_elapsed_days(year + 1);
    if next - current == 356 {
        2
    } else if current - previous == 382 {
        1
    } else {
        0
    }
}

fn hebrew_new_year(year: i64) -> i128 {
    i128::from(HEBREW_EPOCH_DAYS) + hebrew_elapsed_days(year) + hebrew_new_year_delay(year)
}

/// Returns the ordered `(month_number, is_leap_month, days_in_month)` sequence for Hebrew `year`.
pub(super) fn hebrew_year_months(year: i64) -> Vec<(i64, bool, i64)> {
    let year_length = (hebrew_new_year(year + 1) - hebrew_new_year(year)) as i64;
    let heshvan = if year_length % 10 == 5 { 30 } else { 29 };
    let kislev = if year_length % 10 == 3 { 29 } else { 30 };
    let mut months = vec![
        (1, false, 30),
        (2, false, heshvan),
        (3, false, kislev),
        (4, false, 29),
        (5, false, 30),
    ];
    if is_hebrew_leap_year(year) {
        months.push((6, false, 30));
    }
    months.extend_from_slice(&[
        (7, false, 29),
        (8, false, 30),
        (9, false, 29),
        (10, false, 30),
        (11, false, 29),
        (12, false, 30),
        (13, false, 29),
    ]);
    months
}

/// Converts days since 1970-01-01 to `(era=0, year, month, day)` in the Hebrew calendar.
pub(super) fn hebrew_from_days(days: i64) -> (i64, i64, i64, i64) {
    let target = i128::from(days);
    let mut year = ((days - HEBREW_EPOCH_DAYS) as f64 / 365.2468).floor() as i64 + 1;
    while hebrew_new_year(year) > target {
        year -= 1;
    }
    while hebrew_new_year(year + 1) <= target {
        year += 1;
    }
    let mut remainder = (target - hebrew_new_year(year)) as i64;
    for (month, _, length) in hebrew_year_months(year) {
        if remainder < length {
            return (0, year, month, remainder + 1);
        }
        remainder -= length;
    }
    (0, year, 13, 29)
}

/// Converts Hebrew `(year, month, day)` (ICU/CLDR 1..13 numbering) to days since 1970-01-01.
pub(super) fn hebrew_to_days_checked(year: i64, month: i64, day: i64) -> Option<i64> {
    let year = check_year(year)?;
    let mut cursor = hebrew_new_year(year);
    if !(1..=13).contains(&month) {
        let months = hebrew_year_months(year);
        let year_days: i64 = months.iter().map(|(_, _, length)| *length).sum();
        if month < 1 {
            let previous_year = check_year(year.checked_sub(1)?)?;
            let previous_months = hebrew_year_months(previous_year);
            let shifted = previous_months.len() as i64 + month;
            if let Some(&(target_month, _, _)) = previous_months.get((shifted - 1).max(0) as usize) {
                return hebrew_to_days_checked(previous_year, target_month, day);
            }
        }
        return check_days(cursor + i128::from(year_days) + i128::from(day) - 1);
    }
    let target_month = if month == 6 && !is_hebrew_leap_year(year) {
        7
    } else {
        month
    };
    for (entry_month, _, length) in hebrew_year_months(year) {
        if entry_month == target_month {
            return check_days(cursor + i128::from(day) - 1);
        }
        cursor += i128::from(length);
    }
    check_days(cursor + i128::from(day) - 1)
}

// ----- Indian National (Saka) Calendar -----

fn is_gregorian_leap(year: i64) -> bool {
    year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0)
}

fn indian_new_year(gregorian_year: i64) -> i64 {
    let chaitra_day = if is_gregorian_leap(gregorian_year) { 21 } else { 22 };
    days_from_civil(gregorian_year, 3, chaitra_day)
}

/// Converts days since 1970-01-01 to `(era=0, year, month, day)` in the Indian Saka calendar.
pub(super) fn indian_from_days(days: i64) -> (i64, i64, i64, i64) {
    let (gregorian_year, _, _) = civil_from_days(days);
    let base_gregorian = if days >= indian_new_year(gregorian_year) {
        gregorian_year
    } else {
        gregorian_year - 1
    };
    let leap = is_gregorian_leap(base_gregorian);
    let mut remainder = days - indian_new_year(base_gregorian);
    let lengths = [if leap { 31 } else { 30 }, 31, 31, 31, 31, 31, 30, 30, 30, 30, 30, 30];
    for (index, &length) in lengths.iter().enumerate() {
        if remainder < length {
            return (0, base_gregorian - INDIAN_SAKA_OFFSET, index as i64 + 1, remainder + 1);
        }
        remainder -= length;
    }
    (0, base_gregorian - INDIAN_SAKA_OFFSET, 12, 30)
}

/// Converts Indian Saka `(year, month, day)` to days since 1970-01-01, or `None` if out of range.
pub(super) fn indian_to_days_checked(year: i64, month: i64, day: i64) -> Option<i64> {
    let zero_month = i128::from(month) - 1;
    let adjusted_year = i128::from(year) + zero_month.div_euclid(12);
    let year = check_year(i64::try_from(adjusted_year).ok()?)?;
    let month = (zero_month.rem_euclid(12) + 1) as i64;
    let gregorian_year = check_year(year.checked_add(INDIAN_SAKA_OFFSET)?)?;
    let leap = is_gregorian_leap(gregorian_year);
    let lengths = [if leap { 31 } else { 30 }, 31, 31, 31, 31, 31, 30, 30, 30, 30, 30, 30];
    let mut offset = 0i128;
    for length in &lengths[..(month - 1) as usize] {
        offset += i128::from(*length);
    }
    check_days(i128::from(indian_new_year(gregorian_year)) + offset + i128::from(day) - 1)
}

// ----- Coptic & Ethiopic (Alexandrian 12x30 + 5/6 epagomenal days) -----

/// Returns the ordered 13-month sequence for an Alexandrian (Coptic/Ethiopic) signed year.
pub(super) fn alexandrian_year_months(signed_year: i64) -> Vec<(i64, bool, i64)> {
    let epagomenal_days = if signed_year.rem_euclid(4) == 3 { 6 } else { 5 };
    let mut months: Vec<(i64, bool, i64)> = (1..=12).map(|month| (month, false, 30)).collect();
    months.push((13, false, epagomenal_days));
    months
}

fn alexandrian_from_days(days: i64, epoch_days: i64) -> (i64, i64, i64) {
    let offset = i128::from(days) - i128::from(epoch_days);
    let mut year = ((4 * offset + 1463).div_euclid(1461)) as i64;
    let start_of = |candidate: i64| -> i128 {
        let wide = i128::from(candidate);
        i128::from(epoch_days) + 365 * (wide - 1) + wide.div_euclid(4)
    };
    let mut start = start_of(year);
    if start > i128::from(days) {
        year -= 1;
        start = start_of(year);
    }
    let remainder = (i128::from(days) - start) as i64;
    (year, remainder / 30 + 1, remainder % 30 + 1)
}

fn alexandrian_to_days_checked(year: i64, month: i64, day: i64, epoch_days: i64) -> Option<i64> {
    let year = check_year(year)?;
    let wide_year = i128::from(year);
    let start = i128::from(epoch_days) + 365 * (wide_year - 1) + wide_year.div_euclid(4);
    check_days(start + (i128::from(month) - 1) * 30 + (i128::from(day) - 1))
}

/// Converts days since 1970-01-01 to `(era, year, month, day)` in the Coptic calendar.
pub(super) fn coptic_from_days(days: i64) -> (i64, i64, i64, i64) {
    let (year, month, day) = alexandrian_from_days(days, COPTIC_EPOCH_DAYS);
    if year > 0 {
        (1, year, month, day)
    } else {
        (0, 1 - year, month, day)
    }
}

/// Converts Coptic `(era, year, month, day)` to days since 1970-01-01, or `None` if out of range.
pub(super) fn coptic_to_days_checked(era: i64, year: i64, month: i64, day: i64) -> Option<i64> {
    let signed_year = if era == 0 { 1i64.checked_sub(year)? } else { year };
    alexandrian_to_days_checked(signed_year, month, day, COPTIC_EPOCH_DAYS)
}

/// Converts days since 1970-01-01 to `(era, year, month, day)` in the Ethiopic calendar.
pub(super) fn ethiopic_from_days(days: i64, amete_alem: bool) -> (i64, i64, i64, i64) {
    let (year, month, day) = alexandrian_from_days(days, ETHIOPIC_EPOCH_DAYS);
    if amete_alem {
        (0, year + AMETE_ALEM_OFFSET, month, day)
    } else if year > 0 {
        (1, year, month, day)
    } else {
        (0, 1 - year, month, day)
    }
}

/// Converts Ethiopic `(era, year, month, day)` to days since 1970-01-01, or `None` if out of range.
pub(super) fn ethiopic_to_days_checked(era: i64, year: i64, month: i64, day: i64, amete_alem: bool) -> Option<i64> {
    let signed_year = if amete_alem {
        year.checked_sub(AMETE_ALEM_OFFSET)?
    } else if era == 0 {
        1i64.checked_sub(year)?
    } else {
        year
    };
    alexandrian_to_days_checked(signed_year, month, day, ETHIOPIC_EPOCH_DAYS)
}

// ----- Chinese & Dangi Lunisolar Calendars (Meeus astronomical table 1900..=2100) -----

/// Converts Chinese/Dangi `(era, cycle_year)` to an extended proleptic year number.
pub(super) fn lunisolar_extended_year(era: i64, cycle_year: i64) -> Option<i64> {
    let wide = (i128::from(era) - 1) * 60 + (i128::from(cycle_year) - 1) - i128::from(CHINESE_CYCLE_EPOCH_OFFSET);
    check_year(i64::try_from(wide).ok()?)
}

/// Converts an extended proleptic year number back to Chinese/Dangi `(era, cycle_year)`.
pub(super) fn lunisolar_era_and_year(extended_year: i64) -> (i64, i64) {
    let shifted = i128::from(extended_year) + i128::from(CHINESE_CYCLE_EPOCH_OFFSET);
    ((shifted.div_euclid(60) + 1) as i64, (shifted.rem_euclid(60) + 1) as i64)
}

/// Returns the ordered `(month_number, is_leap_month, days_in_month)` sequence for a lunisolar year.
pub(super) fn lunisolar_year_months(era: i64, cycle_year: i64, is_dangi: bool) -> Vec<(i64, bool, i64)> {
    let table = if is_dangi {
        &supplemental().dangi_table
    } else {
        &supplemental().chinese_table
    };
    if let Some(extended_year) = lunisolar_extended_year(era, cycle_year) {
        let index = extended_year - table.start_year;
        if index >= 0 && (index as usize) < table.years.len() {
            let entry = table.years[index as usize];
            let total_months = if entry.leap_month > 0 { 13 } else { 12 };
            let mut result = Vec::with_capacity(total_months);
            let mut month_number = 0i64;
            let mut emitted_leap = false;
            for slot in 0..total_months {
                let length = if (entry.month_mask & (1 << slot)) != 0 { 30 } else { 29 };
                let is_leap = entry.leap_month > 0 && !emitted_leap && month_number == i64::from(entry.leap_month);
                if is_leap {
                    emitted_leap = true;
                } else {
                    month_number += 1;
                }
                result.push((month_number, is_leap, length));
            }
            return result;
        }
    }
    (1..=12)
        .map(|month| (month, false, if month % 2 == 1 { 30 } else { 29 }))
        .collect()
}

/// Converts days since 1970-01-01 to `(era, cycle_year, month, day, is_leap_month)`.
pub(super) fn lunisolar_from_days(days: i64, is_dangi: bool) -> (i64, i64, i64, i64, bool) {
    let table = if is_dangi {
        &supplemental().dangi_table
    } else {
        &supplemental().chinese_table
    };
    if let Some((extended_year, month, day, is_leap)) = lookup_lunisolar_date(table, days) {
        let (era, cycle_year) = lunisolar_era_and_year(extended_year);
        return (era, cycle_year, month, day, is_leap);
    }
    // Outside 1900..=2100: mean lunisolar approximation anchored to the table edge.
    let anchor = &table.years[0];
    let delta = (days - anchor.new_year_days) as f64;
    let approx_years = (delta / MEAN_TROPICAL_YEAR).floor() as i64;
    let extended_year = table.start_year + approx_years;
    let year_start = anchor.new_year_days + (approx_years as f64 * MEAN_TROPICAL_YEAR).round() as i64;
    let day_in_year = (days - year_start).max(0);
    let month = ((day_in_year as f64 / MEAN_SYNODIC_MONTH).floor() as i64 + 1).clamp(1, 12);
    let month_start = ((month - 1) as f64 * MEAN_SYNODIC_MONTH).floor() as i64;
    let day = (day_in_year - month_start + 1).clamp(1, 30);
    let (era, cycle_year) = lunisolar_era_and_year(extended_year);
    (era, cycle_year, month, day, false)
}

/// Converts Chinese/Dangi `(era, cycle_year, month, is_leap_month, day)` to days since 1970-01-01.
pub(super) fn lunisolar_to_days_checked(
    era: i64,
    cycle_year: i64,
    month: i64,
    is_leap_month: bool,
    day: i64,
    is_dangi: bool,
) -> Option<i64> {
    let table = if is_dangi {
        &supplemental().dangi_table
    } else {
        &supplemental().chinese_table
    };
    let extended_year = lunisolar_extended_year(era, cycle_year)?;
    let index = extended_year - table.start_year;
    if index >= 0 && (index as usize) < table.years.len() {
        let entry = table.years[index as usize];
        let mut cursor = i128::from(entry.new_year_days);
        let months = lunisolar_year_months(era, cycle_year, is_dangi);
        let effective_leap = is_leap_month && i64::from(entry.leap_month) == month;
        for (entry_month, entry_leap, length) in months {
            if entry_month == month && entry_leap == effective_leap {
                return check_days(cursor + i128::from(day) - 1);
            }
            cursor += i128::from(length);
        }
        return check_days(cursor + i128::from(day) - 1);
    }
    let anchor = &table.years[0];
    let approx_start = i128::from(anchor.new_year_days)
        + ((extended_year - table.start_year) as f64 * MEAN_TROPICAL_YEAR).round() as i128;
    check_days(approx_start + ((month - 1) as f64 * MEAN_SYNODIC_MONTH).round() as i128 + i128::from(day) - 1)
}

fn lookup_lunisolar_date(table: &LunisolarTable, days: i64) -> Option<(i64, i64, i64, bool)> {
    let first = table.years.first()?;
    let last = table.years.last()?;
    if days < first.new_year_days || days >= last.new_year_days + 385 {
        return None;
    }
    let position = table.years.partition_point(|entry| entry.new_year_days <= days);
    if position == 0 {
        return None;
    }
    let index = position - 1;
    let entry = table.years[index];
    let extended_year = table.start_year + index as i64;
    let total_months = if entry.leap_month > 0 { 13 } else { 12 };
    let mut remainder = days - entry.new_year_days;
    let mut month_number = 0i64;
    let mut emitted_leap = false;
    for slot in 0..total_months {
        let length = if (entry.month_mask & (1 << slot)) != 0 { 30 } else { 29 };
        let is_leap = entry.leap_month > 0 && !emitted_leap && month_number == i64::from(entry.leap_month);
        if is_leap {
            emitted_leap = true;
        } else {
            month_number += 1;
        }
        if remainder < length {
            return Some((extended_year, month_number, remainder + 1, is_leap));
        }
        remainder -= length;
    }
    None
}
