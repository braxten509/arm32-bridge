//! `NSDateFormatter` Objective-C class state, template formatting, and registration.
//!
//! Used by `super::register` and unit tests. Uses sibling `collections` and `string`,
//! `super::{calendar, calendar_math, component_math, format_pattern, parse_pattern, time_zone}`,
//! `apple::services::extras`, `apple::shared::object`, and `apple_objects::runtime`.
//!
//! Main parts, in order: class layout constants, `DateFormatter` state struct, `register`,
//! internal formatting helpers, and Objective-C class and instance methods.

use super::super::{collections, string};
use super::calendar::{calendar, calendar_current};
use super::calendar_math::{cal_date, cal_wall, split_wall, Kind};
use super::component_math::components_of;
use super::format_pattern::{
    format_date, month_name, style_pattern, tokens, weekday_name, Moment, Token, MONTHS, WEEKDAYS,
};
use super::parse_pattern::{default_two_digit_start, parse_date, wall_from_parsed};
use super::time_zone::{date_seconds, or_default, unix_to_wall, wall_to_unix, zone_offset};
use super::{log_once, SINCE_1970};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DATE_FORMATTER_SIZE: usize = 16;
const FORMATTER_SLOT_OFFSET: usize = 8;
const DEFAULT_FORMATTER_BEHAVIOR: i64 = 1040;

struct DateFormatter {
    format: Option<String>,
    date_style: i64,
    time_style: i64,
    zone: Id,
    locale: Id,
    calendar: Id,
    relative: bool,
    lenient: bool,
    behavior: i64,
    am: String,
    pm: String,
    default_date: Id,
    /// `twoDigitStartDate` (`0` means 1949-12-31).
    two_digit_start: Id,
}

/// Registers the `NSDateFormatter` class and all formatting, parsing, and symbol methods.
pub(super) fn register() {
    let date_formatter = define_class("NSDateFormatter", "NSFormatter", DATE_FORMATTER_SIZE);
    class_methods(
        date_formatter,
        &[
            (
                "localizedStringFromDate:dateStyle:timeStyle:",
                formatter_localized_string as usize,
            ),
            (
                "dateFormatFromTemplate:options:locale:",
                formatter_format_from_template as usize,
            ),
            ("setDefaultFormatterBehavior:", formatter_set_default_behavior as usize),
        ],
    );
    methods(
        date_formatter,
        &[
            ("init", formatter_init as usize),
            ("stringFromDate:", formatter_string_from_date as usize),
            ("dateFromString:", formatter_date_from_string as usize),
            ("stringForObjectValue:", formatter_string_for_object as usize),
            ("dateFormat", formatter_date_format as usize),
            ("setDateFormat:", formatter_set_date_format as usize),
            ("dateStyle", formatter_date_style as usize),
            ("setDateStyle:", formatter_set_date_style as usize),
            ("timeStyle", formatter_time_style as usize),
            ("setTimeStyle:", formatter_set_time_style as usize),
            ("locale", formatter_locale as usize),
            ("setLocale:", formatter_set_locale as usize),
            ("timeZone", formatter_time_zone as usize),
            ("setTimeZone:", formatter_set_time_zone as usize),
            ("calendar", formatter_calendar as usize),
            ("setCalendar:", formatter_set_calendar as usize),
            ("doesRelativeDateFormatting", formatter_relative as usize),
            ("setDoesRelativeDateFormatting:", formatter_set_relative as usize),
            ("isLenient", formatter_lenient as usize),
            ("setLenient:", formatter_set_lenient as usize),
            ("formatterBehavior", formatter_behavior as usize),
            ("setFormatterBehavior:", formatter_set_behavior as usize),
            ("AMSymbol", formatter_am as usize),
            ("setAMSymbol:", formatter_set_am as usize),
            ("PMSymbol", formatter_pm as usize),
            ("setPMSymbol:", formatter_set_pm as usize),
            ("defaultDate", formatter_default_date as usize),
            ("setDefaultDate:", formatter_set_default_date as usize),
            ("twoDigitStartDate", formatter_two_digit_start as usize),
            ("setTwoDigitStartDate:", formatter_set_two_digit_start as usize),
            ("monthSymbols", formatter_month_symbols as usize),
            ("shortMonthSymbols", formatter_short_month_symbols as usize),
            ("weekdaySymbols", formatter_weekday_symbols as usize),
            ("shortWeekdaySymbols", formatter_short_weekday_symbols as usize),
            ("copyWithZone:", formatter_copy as usize),
        ],
    );
    super::date_formatter_extras::register(date_formatter);
}

pub(super) extern "C" fn formatter_two_digit_start(this: Id, _: Sel) -> Id {
    match formatter(this).two_digit_start {
        // Midnight on the formatter's clock, as the parser reads it.
        0 => extras::date(wall_to_unix(formatter(this).zone, default_two_digit_start()) - SINCE_1970),
        date => date,
    }
}

pub(super) extern "C" fn formatter_set_time_zone(this: Id, _: Sel, zone: Id) {
    formatter(this).zone = zone;
}

fn formatter(this: Id) -> &'static mut DateFormatter {
    unsafe {
        let slot = (this + FORMATTER_SLOT_OFFSET) as *mut *mut DateFormatter;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(DateFormatter {
                format: None,
                date_style: 0,
                time_style: 0,
                zone: 0,
                locale: 0,
                calendar: 0,
                relative: false,
                lenient: false,
                behavior: DEFAULT_FORMATTER_BEHAVIOR,
                am: "AM".into(),
                pm: "PM".into(),
                default_date: 0,
                two_digit_start: 0,
            }));
        }
        &mut **slot
    }
}

fn formatter_pattern(state: &DateFormatter) -> String {
    match &state.format {
        Some(format) => format.clone(),
        None => style_pattern(state.date_style, state.time_style),
    }
}

fn formatter_kind(state: &DateFormatter) -> (Kind, i64, i64) {
    if state.calendar != 0 {
        let calendar_state = calendar(state.calendar);
        return (
            calendar_state.kind,
            calendar_state.first_weekday,
            calendar_state.min_days,
        );
    }
    (Kind::Gregorian, 1, 1)
}

fn check_locale(locale: Id) {
    if locale == 0 {
        return;
    }
    let identifier = string::get(runtime::send(locale, "localeIdentifier", &[]));
    if !identifier.is_empty() && !identifier.starts_with("en") {
        log_once(format!(
            "NSDateFormatter locale {identifier}: English names and patterns used"
        ));
    }
}

fn format_with(state: &DateFormatter, pattern: &str, date: Id) -> String {
    let unix = date_seconds(date) + SINCE_1970;
    let (kind, first_weekday, min_days) = formatter_kind(state);
    let moment = Moment {
        kind,
        wall: unix_to_wall(state.zone, unix),
        offset: zone_offset(state.zone, unix),
        zone: Some(or_default(state.zone)),
        first_weekday,
        min_days,
        am: state.am.clone(),
        pm: state.pm.clone(),
    };
    format_date(pattern, &moment)
}

/// Returns `"Today"`, `"Yesterday"`, or `"Tomorrow"` for a relative formatter, else `None`.
fn relative_day(state: &DateFormatter, date: Id) -> Option<&'static str> {
    let unix = date_seconds(date) + SINCE_1970;
    let now = extras::now_since_2001() + SINCE_1970;
    let day = split_wall(unix_to_wall(state.zone, unix)).0;
    let today = split_wall(unix_to_wall(state.zone, now)).0;
    match day - today {
        -1 => Some("Yesterday"),
        0 => Some("Today"),
        1 => Some("Tomorrow"),
        _ => None,
    }
}

extern "C" fn formatter_init(this: Id, _: Sel) -> Id {
    formatter(this);
    this
}

extern "C" fn formatter_string_from_date(this: Id, _: Sel, date: Id) -> Id {
    if date == 0 {
        return 0;
    }
    let state = formatter(this);
    check_locale(state.locale);
    if state.format.is_none() && state.relative && state.date_style != 0 {
        if let Some(word) = relative_day(state, date) {
            let time = style_pattern(0, state.time_style);
            if time.is_empty() {
                return string::make(word);
            }
            let joiner = if state.date_style >= 3 { " at " } else { ", " };
            return string::make(&format!("{word}{joiner}{}", format_with(state, &time, date)));
        }
    }
    string::make(&format_with(state, &formatter_pattern(state), date))
}

extern "C" fn formatter_date_from_string(this: Id, _: Sel, text: Id) -> Id {
    if text == 0 {
        return 0;
    }
    let state = formatter(this);
    let (kind, first_weekday, min_days) = formatter_kind(state);
    let two_digit_start = match state.two_digit_start {
        0 => default_two_digit_start(),
        date => unix_to_wall(state.zone, date_seconds(date) + SINCE_1970),
    };
    let start_year = cal_date(Kind::Gregorian, two_digit_start).year;
    let text = string::get(text);
    let source = if state.lenient {
        text.trim().to_string()
    } else {
        text.clone()
    };
    let Some(parsed) = parse_date(
        &formatter_pattern(state),
        &source,
        kind,
        &state.am,
        &state.pm,
        first_weekday,
        start_year,
    ) else {
        return 0;
    };
    // Missing fields come from the default date, else 2000-01-01 00:00.
    let base = if state.default_date != 0 {
        components_of(
            kind,
            unix_to_wall(state.zone, date_seconds(state.default_date) + SINCE_1970),
            first_weekday,
            min_days,
        )
    } else {
        components_of(
            kind,
            cal_wall(Kind::Gregorian, 1, 2000, 1, 1, 0, 0, 0, 0),
            first_weekday,
            min_days,
        )
    };
    let Some(wall) = wall_from_parsed(
        &parsed,
        kind,
        first_weekday,
        min_days,
        &base,
        state.default_date != 0,
        state.lenient,
        two_digit_start,
    ) else {
        return 0;
    };
    let unix = match parsed.offset {
        Some(offset) => wall - offset as f64,
        None => wall_to_unix(state.zone, wall),
    };
    extras::date(unix - SINCE_1970)
}

extern "C" fn formatter_set_two_digit_start(this: Id, _: Sel, value: Id) {
    formatter(this).two_digit_start = value;
}

extern "C" fn formatter_string_for_object(this: Id, selector: Sel, object: Id) -> Id {
    let date_class = runtime::class_named("NSDate");
    let is_date = {
        let runtime_state = runtime::lock();
        runtime_state.is_subclass(runtime_state.class_of(object), date_class)
    };
    if object == 0 || !is_date {
        return 0;
    }
    formatter_string_from_date(this, selector, object)
}

extern "C" fn formatter_date_format(this: Id, _: Sel) -> Id {
    string::make(&formatter_pattern(formatter(this)))
}

extern "C" fn formatter_set_date_format(this: Id, _: Sel, format: Id) {
    formatter(this).format = if format == 0 { None } else { Some(string::get(format)) };
}

extern "C" fn formatter_date_style(this: Id, _: Sel) -> usize {
    formatter(this).date_style as usize
}

extern "C" fn formatter_set_date_style(this: Id, _: Sel, style: usize) {
    let state = formatter(this);
    state.date_style = (style as i64).clamp(0, 4);
    state.format = None;
}

extern "C" fn formatter_time_style(this: Id, _: Sel) -> usize {
    formatter(this).time_style as usize
}

extern "C" fn formatter_set_time_style(this: Id, _: Sel, style: usize) {
    let state = formatter(this);
    state.time_style = (style as i64).clamp(0, 4);
    state.format = None;
}

extern "C" fn formatter_locale(this: Id, _: Sel) -> Id {
    match formatter(this).locale {
        0 => runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]),
        locale => locale,
    }
}

extern "C" fn formatter_set_locale(this: Id, _: Sel, locale: Id) {
    formatter(this).locale = locale;
}

extern "C" fn formatter_time_zone(this: Id, _: Sel) -> Id {
    or_default(formatter(this).zone)
}

extern "C" fn formatter_calendar(this: Id, _: Sel) -> Id {
    let state = formatter(this);
    if state.calendar == 0 {
        state.calendar = calendar_current(runtime::class_named("NSCalendar"), 0);
    }
    state.calendar
}

extern "C" fn formatter_set_calendar(this: Id, _: Sel, value: Id) {
    formatter(this).calendar = value;
}

extern "C" fn formatter_relative(this: Id, _: Sel) -> bool {
    formatter(this).relative
}

extern "C" fn formatter_set_relative(this: Id, _: Sel, value: u8) {
    formatter(this).relative = value != 0;
}

extern "C" fn formatter_lenient(this: Id, _: Sel) -> bool {
    formatter(this).lenient
}

extern "C" fn formatter_set_lenient(this: Id, _: Sel, value: u8) {
    formatter(this).lenient = value != 0;
}

extern "C" fn formatter_behavior(this: Id, _: Sel) -> usize {
    formatter(this).behavior as usize
}

extern "C" fn formatter_set_behavior(this: Id, _: Sel, value: usize) {
    formatter(this).behavior = value as i64;
}

extern "C" fn formatter_am(this: Id, _: Sel) -> Id {
    string::make(&formatter(this).am)
}

extern "C" fn formatter_set_am(this: Id, _: Sel, value: Id) {
    formatter(this).am = string::get(value);
}

extern "C" fn formatter_pm(this: Id, _: Sel) -> Id {
    string::make(&formatter(this).pm)
}

extern "C" fn formatter_set_pm(this: Id, _: Sel, value: Id) {
    formatter(this).pm = string::get(value);
}

extern "C" fn formatter_default_date(this: Id, _: Sel) -> Id {
    formatter(this).default_date
}

extern "C" fn formatter_set_default_date(this: Id, _: Sel, value: Id) {
    formatter(this).default_date = value;
}

extern "C" fn formatter_month_symbols(_this: Id, _: Sel) -> Id {
    collections::array_from(&MONTHS.iter().map(|month| string::hand_out(month)).collect::<Vec<_>>())
}

extern "C" fn formatter_short_month_symbols(_this: Id, _: Sel) -> Id {
    collections::array_from(
        &(1..=12)
            .map(|month| string::hand_out(&month_name(Kind::Gregorian, month, 3)))
            .collect::<Vec<_>>(),
    )
}

extern "C" fn formatter_weekday_symbols(_this: Id, _: Sel) -> Id {
    collections::array_from(
        &WEEKDAYS
            .iter()
            .map(|weekday| string::hand_out(weekday))
            .collect::<Vec<_>>(),
    )
}

extern "C" fn formatter_short_weekday_symbols(_this: Id, _: Sel) -> Id {
    collections::array_from(
        &(1..=7)
            .map(|weekday| string::hand_out(&weekday_name(weekday, 3)))
            .collect::<Vec<_>>(),
    )
}

extern "C" fn formatter_localized_string(class: Class, _: Sel, date: Id, date_style: usize, time_style: usize) -> Id {
    let object = runtime::alloc_instance(class);
    formatter_set_date_style(object, 0, date_style);
    formatter_set_time_style(object, 0, time_style);
    formatter_string_from_date(object, 0, date)
}

/// Arranges template fields from `dateFormatFromTemplate:options:locale:` in English order.
extern "C" fn formatter_format_from_template(_: Class, _: Sel, template: Id, _options: usize, _locale: Id) -> Id {
    let fields: Vec<(char, usize)> = tokens(&string::get(template))
        .into_iter()
        .filter_map(|token| match token {
            Token::Field(letter, width) => Some((letter, width)),
            Token::Text(_) => None,
        })
        .collect();
    let find = |letters: &str| {
        fields
            .iter()
            .find(|(letter, _)| letters.contains(*letter))
            .map(|&(letter, width)| letter.to_string().repeat(width))
    };
    let quarter = find("Qq");
    let (weekday, month, day, year) = (find("Ec"), find("ML"), find("d"), find("yY"));
    let textual_month = fields
        .iter()
        .any(|(letter, width)| "ML".contains(*letter) && *width >= 3);
    let mut date = String::new();
    if textual_month {
        if let Some(weekday) = &weekday {
            date.push_str(&format!("{weekday}, "));
        }
        date.push_str(month.as_deref().unwrap_or(""));
        if let Some(day) = &day {
            date.push_str(&format!(" {day}"));
        }
        if let Some(year) = &year {
            date.push_str(&format!("{}{year}", if day.is_some() { ", " } else { " " }));
        }
    } else {
        let parts: Vec<String> = [month.clone(), day.clone(), year.clone()]
            .into_iter()
            .flatten()
            .collect();
        if let Some(weekday) = &weekday {
            date.push_str(&format!("{weekday}, "));
        }
        date.push_str(&parts.join("/"));
    }
    if let Some(quarter) = quarter {
        date.insert_str(0, &format!("{quarter} "));
    }
    // The letter `j` means the usual clock; two of them ask for the longer AM or PM.
    let half_day = if find("j").is_some_and(|token| token.len() == 2) {
        " aaaa"
    } else {
        " a"
    };
    let hour = find("hHkKj").map(|token| match token.as_str() {
        "j" | "jj" => "h".to_string(),
        "H" => "HH".to_string(),
        _ => token.replace('j', "h"),
    });
    let mut time = String::new();
    if let Some(hour) = &hour {
        time.push_str(hour);
        // After an hour, minutes and seconds always have two digits.
        if find("m").is_some() {
            time.push_str(":mm");
        }
        if find("s").is_some() {
            time.push_str(":ss");
        }
        if hour.starts_with(['h', 'K']) {
            time.push_str(half_day);
        }
    } else if let Some(minute) = find("m") {
        time = if find("s").is_some() {
            "mm:ss".to_string()
        } else {
            minute
        };
    }
    let joined = match (date.trim().is_empty(), time.is_empty()) {
        (false, false) => format!("{}, {time}", date.trim()),
        (false, true) => date.trim().to_string(),
        _ => time,
    };
    string::make(&joined)
}

extern "C" fn formatter_set_default_behavior(_: Class, _: Sel, behavior: usize) {
    super::date_formatter_extras::set_default_behavior(behavior);
}

extern "C" fn formatter_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let source = formatter(this);
    let copy = runtime::alloc_instance(runtime::class_named("NSDateFormatter"));
    let destination = formatter(copy);
    destination.format = source.format.clone();
    destination.date_style = source.date_style;
    destination.time_style = source.time_style;
    destination.zone = source.zone;
    destination.locale = source.locale;
    destination.calendar = source.calendar;
    destination.relative = source.relative;
    destination.lenient = source.lenient;
    destination.behavior = source.behavior;
    destination.am = source.am.clone();
    destination.pm = source.pm.clone();
    destination.default_date = source.default_date;
    destination.two_digit_start = source.two_digit_start;
    copy
}
