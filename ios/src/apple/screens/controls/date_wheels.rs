//! The wheels of a `UIDatePicker`: which columns a mode has, what turning one does, and its text.
//!
//! Used by `date_picker`. Uses `core_data::dates` for calendar arithmetic only; no Objective-C.
//!
//! Main parts, in order: constants, `Mode` and `Column`, `columns`, `turned`, `text`, and private
//! calendar helpers.
//!
//! Times are wall-clock seconds since 1970 in the picker's time zone. The wheels are Gregorian with
//! English names and a 12-hour clock, as on an English-language iPhone.

use crate::apple::core_data::dates::{civil_from_days, days_from_civil, weekday_of};

const SECONDS_PER_DAY: i64 = 86_400;
const SECONDS_PER_HOUR: i64 = 3_600;
const SECONDS_PER_MINUTE: i64 = 60;
const HOURS_PER_DAY: i64 = 24;
const HALF_DAY_HOURS: i64 = 12;
const MINUTES_PER_HOUR: i64 = 60;
const MONTHS: [&str; 12] = [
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
/// Sunday first.
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const SHORT_MONTH_LETTERS: usize = 3;

/// `UIDatePickerMode`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Time,
    Date,
    DateAndTime,
    CountDown,
}

impl Mode {
    pub(super) fn from_number(number: isize) -> Mode {
        match number {
            0 => Mode::Time,
            1 => Mode::Date,
            3 => Mode::CountDown,
            _ => Mode::DateAndTime,
        }
    }
}

/// One wheel.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Column {
    Month,
    Day,
    Year,
    /// A whole date ("Tue Dec 23").
    WholeDay,
    Hour,
    Minute,
    HalfOfDay,
    CountHours,
    CountMinutes,
}

/// The wheels of a mode, left to right, with each one's share of the width.
pub(super) fn columns(mode: Mode) -> &'static [(Column, f64)] {
    match mode {
        Mode::Time => &[(Column::Hour, 0.3), (Column::Minute, 0.3), (Column::HalfOfDay, 0.3)],
        Mode::Date => &[(Column::Month, 0.45), (Column::Day, 0.2), (Column::Year, 0.3)],
        Mode::DateAndTime => &[
            (Column::WholeDay, 0.46),
            (Column::Hour, 0.16),
            (Column::Minute, 0.16),
            (Column::HalfOfDay, 0.18),
        ],
        Mode::CountDown => &[(Column::CountHours, 0.45), (Column::CountMinutes, 0.45)],
    }
}

/// `wall` after turning `column` by `steps` rows, or `None` where the wheel has no such row.
///
/// In count-down mode `wall` is the duration in seconds.
pub(super) fn turned(column: Column, wall: f64, steps: i64, minute_step: i64) -> Option<f64> {
    let whole = wall.floor() as i64;
    let (days, seconds) = (whole.div_euclid(SECONDS_PER_DAY), whole.rem_euclid(SECONDS_PER_DAY));
    let hour = seconds / SECONDS_PER_HOUR;
    let minute = seconds / SECONDS_PER_MINUTE % MINUTES_PER_HOUR;
    let (year, month, day) = civil_from_days(days);
    let at_date = |year: i64, month: i64, day: i64| {
        let day = day.min(days_in_month(year, month));
        (days_from_civil(year, month, day) * SECONDS_PER_DAY + seconds) as f64
    };
    let at_time = |hour: i64, minute: i64| {
        (days * SECONDS_PER_DAY + hour * SECONDS_PER_HOUR + minute * SECONDS_PER_MINUTE) as f64
    };
    // Minutes turn round by themselves, in steps of the picker's interval.
    let turned_minute = || {
        let count = MINUTES_PER_HOUR / minute_step;
        (minute / minute_step + steps).rem_euclid(count) * minute_step
    };
    Some(match column {
        Column::Month => at_date(year, (month - 1 + steps).rem_euclid(12) + 1, day),
        Column::Day => at_date(
            year,
            month,
            (day - 1 + steps).rem_euclid(days_in_month(year, month)) + 1,
        ),
        Column::Year => at_date((year + steps).max(1), month, day),
        Column::WholeDay => wall + (steps * SECONDS_PER_DAY) as f64,
        Column::Hour => at_time((hour + steps).rem_euclid(HOURS_PER_DAY), minute),
        Column::Minute | Column::CountMinutes => at_time(hour, turned_minute()),
        Column::HalfOfDay => {
            let half = hour / HALF_DAY_HOURS + steps;
            if !(0..=1).contains(&half) {
                return None;
            }
            at_time(hour % HALF_DAY_HOURS + half * HALF_DAY_HOURS, minute)
        }
        Column::CountHours => at_time((hour + steps).rem_euclid(HOURS_PER_DAY), minute),
    })
}

/// What `column` shows for `wall`; `today` (days since 1970) is named "Today".
pub(super) fn text(column: Column, wall: f64, today: i64) -> String {
    let whole = wall.floor() as i64;
    let (days, seconds) = (whole.div_euclid(SECONDS_PER_DAY), whole.rem_euclid(SECONDS_PER_DAY));
    let hour = seconds / SECONDS_PER_HOUR;
    let minute = seconds / SECONDS_PER_MINUTE % MINUTES_PER_HOUR;
    let (year, month, day) = civil_from_days(days);
    let month_name = MONTHS[(month - 1).clamp(0, 11) as usize];
    match column {
        Column::Month => month_name.to_string(),
        Column::Day => day.to_string(),
        Column::Year => year.to_string(),
        Column::WholeDay if days == today => "Today".to_string(),
        Column::WholeDay => {
            // `weekday_of` counts from 1 (Sunday).
            let weekday = WEEKDAYS[(weekday_of(days) - 1).rem_euclid(7) as usize];
            format!("{weekday} {} {day}", &month_name[..SHORT_MONTH_LETTERS])
        }
        Column::Hour => ((hour + HALF_DAY_HOURS - 1) % HALF_DAY_HOURS + 1).to_string(),
        Column::Minute => format!("{minute:02}"),
        Column::HalfOfDay => if hour < HALF_DAY_HOURS { "AM" } else { "PM" }.to_string(),
        Column::CountHours => format!("{hour} hours"),
        Column::CountMinutes => format!("{minute} min"),
    }
}

fn days_in_month(year: i64, month: i64) -> i64 {
    let (next_year, next_month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    days_from_civil(next_year, next_month, 1) - days_from_civil(year, month, 1)
}
