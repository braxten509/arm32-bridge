//! Localized month, weekday, quarter, era, AM/PM, and day-period lookups for `NSDateFormatter`.
//!
//! Used by `super::format_pattern`. Uses `super::calendar_math::Kind`,
//! `super::format_pattern::{era_name, month_name, weekday_name, Moment}`, and
//! `crate::apple::core_data::language_data`.
//!
//! Main parts, in order: clock boundary constants and localized symbol lookup functions.

use super::calendar_math::Kind;
use super::format_pattern::{era_name, month_name, weekday_name, Moment};
use crate::apple::core_data::language_data;

const NOON: i64 = 12;
const EVENING: i64 = 18;
const NIGHT: i64 = 21;

pub(super) fn localized_month_name(
    cal_data: Option<&language_data::dates::CalendarDateData>,
    kind: Kind,
    year: i64,
    month: i64,
    standalone: bool,
    width: usize,
) -> String {
    if let Some(data) = cal_data {
        let width_index = match width {
            3 => 1,
            5 => 2,
            _ => 0,
        };
        let context_base = usize::from(standalone) * 3;
        let month_key = if kind == Kind::Hebrew && month == 7 && super::world_calendars::is_hebrew_leap_year(year) {
            14u8
        } else {
            month.clamp(1, 13) as u8
        };
        if let Some(name) = data.months[context_base + width_index]
            .get(&month_key)
            .or_else(|| data.months[width_index].get(&month_key))
            .or_else(|| {
                let plain = month.clamp(1, 13) as u8;
                data.months[context_base + width_index]
                    .get(&plain)
                    .or_else(|| data.months[width_index].get(&plain))
            })
        {
            if !name.is_empty() {
                return name.clone();
            }
        }
    }
    month_name(kind, month, width)
}

pub(super) fn localized_weekday_name(
    cal_data: Option<&language_data::dates::CalendarDateData>,
    weekday: i64,
    standalone: bool,
    width: usize,
) -> String {
    if let Some(data) = cal_data {
        let width_index = match width {
            4 => 0,
            5 => 3,
            6 => 2,
            _ => 1,
        };
        let day_index = (weekday - 1).clamp(0, 6) as usize;
        let context_base = usize::from(standalone) * 4;
        let primary = &data.days[context_base + width_index][day_index];
        if !primary.is_empty() {
            return primary.clone();
        }
        let fallback = &data.days[width_index][day_index];
        if !fallback.is_empty() {
            return fallback.clone();
        }
    }
    weekday_name(weekday, width)
}

pub(super) fn localized_quarter_name(
    cal_data: Option<&language_data::dates::CalendarDateData>,
    quarter: i64,
    standalone: bool,
    width: usize,
) -> String {
    let quarter_index = (quarter - 1).clamp(0, 3) as usize;
    if let Some(data) = cal_data {
        let width_index = usize::from(width == 3);
        let context_base = usize::from(standalone) * 2;
        let primary = &data.quarters[context_base + width_index][quarter_index];
        if !primary.is_empty() {
            return primary.clone();
        }
        let fallback = &data.quarters[width_index][quarter_index];
        if !fallback.is_empty() {
            return fallback.clone();
        }
    }
    if width == 3 {
        format!("Q{quarter}")
    } else {
        format!("{} quarter", ["1st", "2nd", "3rd", "4th"][quarter_index])
    }
}

pub(super) fn localized_era_name(
    cal_data: Option<&language_data::dates::CalendarDateData>,
    kind: Kind,
    era: i64,
    width: usize,
) -> String {
    if let Some(data) = cal_data {
        let width_index = match width {
            4 => 1,
            5 => 2,
            _ => 0,
        };
        let era_key = era.max(0) as u32;
        if let Some(name) = data.eras[width_index]
            .get(&era_key)
            .or_else(|| data.eras[0].get(&era_key))
        {
            if !name.is_empty() {
                return name.clone();
            }
        }
    }
    era_name(kind, era, width)
}

pub(super) fn localized_am_pm(
    cal_data: Option<&language_data::dates::CalendarDateData>,
    is_pm: bool,
    width: usize,
    am: &str,
    pm: &str,
    has_custom_am: bool,
    has_custom_pm: bool,
) -> String {
    if (is_pm && has_custom_pm) || (!is_pm && has_custom_am) {
        let chosen = if is_pm { pm } else { am };
        return if width == 5 {
            chosen.chars().take(1).flat_map(char::to_lowercase).collect()
        } else {
            chosen.to_string()
        };
    }
    if let Some(data) = cal_data {
        let width_index = match width {
            4 => 1,
            5 => 2,
            _ => 0,
        };
        let period_id = u8::from(is_pm);
        if let Some(name) = data.day_periods[width_index]
            .get(&period_id)
            .or_else(|| data.day_periods[0].get(&period_id))
        {
            if !name.is_empty() {
                return name.clone();
            }
        }
    }
    let chosen = if is_pm { pm } else { am };
    if width == 5 {
        chosen.chars().take(1).flat_map(char::to_lowercase).collect()
    } else {
        chosen.to_string()
    }
}

pub(super) fn localized_day_period_short(
    cal_data: Option<&language_data::dates::CalendarDateData>,
    hour: i64,
    minute: i64,
    second: i64,
    width: usize,
    moment: &Moment,
) -> String {
    if cal_data.is_none() {
        return localized_am_pm(None, hour >= NOON, width, &moment.am, &moment.pm, false, false);
    }
    let period_id = if hour == 0 && minute == 0 && second == 0 {
        2
    } else if hour == NOON && minute == 0 && second == 0 {
        3
    } else if hour < NOON {
        0
    } else {
        1
    };
    if let Some(data) = cal_data {
        let width_index = match width {
            4 => 1,
            5 => 2,
            _ => 0,
        };
        if let Some(name) = data.day_periods[width_index]
            .get(&period_id)
            .or_else(|| data.day_periods[0].get(&period_id))
            .or_else(|| data.day_periods[0].get(&u8::from(hour >= NOON)))
        {
            if !name.is_empty() {
                return name.clone();
            }
        }
    }
    if period_id == 3 {
        "noon".into()
    } else if period_id == 2 {
        "midnight".into()
    } else {
        localized_am_pm(cal_data, hour >= NOON, width, &moment.am, &moment.pm, false, false)
    }
}

pub(super) fn localized_flexible_day_period(
    cal_data: Option<&language_data::dates::CalendarDateData>,
    locale_id: &str,
    hour: i64,
    minute: i64,
    width: usize,
) -> String {
    if let Some(data) = cal_data {
        let language = language_data::split_locale(locale_id).language;
        let period_id = language_data::supplemental::day_period_id_for(&language, hour, minute, 0)
            .unwrap_or_else(|| u8::from(hour >= NOON));
        let width_index = match width {
            4 => 1,
            5 => 2,
            _ => 0,
        };
        if let Some(name) = data.day_periods[width_index]
            .get(&period_id)
            .or_else(|| data.day_periods[0].get(&period_id))
            .or_else(|| data.day_periods[0].get(&u8::from(hour >= NOON)))
        {
            if !name.is_empty() {
                return name.clone();
            }
        }
    }
    match hour {
        ..NOON => "in the morning",
        NOON..EVENING => "in the afternoon",
        EVENING..NIGHT => "in the evening",
        _ => "at night",
    }
    .into()
}
