//! `NSDateFormatter` Objective-C class state, template formatting, and registration.
//!
//! Used by `super::register` and unit tests. Uses sibling `collections` and `string`,
//! `super::{calendar, calendar_math, component_math, format_pattern, parse_pattern, time_zone}`,
//! `apple::services::extras`, `apple::shared::object`, and `apple_objects::runtime`.
//!
//! Main parts, in order: class layout constants, `DateFormatter` state struct, `register`,
//! internal formatting helpers, and Objective-C class and instance methods.

use super::super::{language_data, string};
use super::calendar::calendar;
use super::calendar_math::{cal_date, cal_wall, kind_of, split_wall, Kind};
use super::component_math::components_of;
use super::format_pattern::{format_date_localized, tokens, Moment, Token};
use super::parse_pattern::{default_two_digit_start, parse_date_localized, wall_from_parsed};
use super::time_zone::{date_seconds, or_default, unix_to_wall, wall_to_unix, zone_offset};
use super::SINCE_1970;
use crate::apple::services::extras;
use crate::apple::services::system::time_zone as zones;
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
    /// Explicit calendar override set via `-setCalendar:` (`0` = derive from locale).
    calendar: Id,
    /// Lazily derived `NSCalendar` returned by `-calendar` when no explicit override is set.
    derived_calendar: Id,
    relative: bool,
    lenient: bool,
    behavior: i64,
    am: Option<String>,
    pm: Option<String>,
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
            (
                "setLocalizedDateFormatFromTemplate:",
                formatter_set_localized_format_from_template as usize,
            ),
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
                derived_calendar: 0,
                relative: false,
                lenient: false,
                behavior: DEFAULT_FORMATTER_BEHAVIOR,
                am: None,
                pm: None,
                default_date: 0,
                two_digit_start: 0,
            }));
        }
        &mut **slot
    }
}

/// Returns the formatter's active `(locale_id, calendar_name)` pair.
pub(super) fn effective_locale_and_calendar(this: Id) -> (String, String) {
    locale_and_calendar(formatter(this))
}

fn locale_and_calendar(state: &DateFormatter) -> (String, String) {
    let locale = if state.locale != 0 {
        state.locale
    } else {
        runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[])
    };
    let locale_id = string::get(runtime::send(locale, "localeIdentifier", &[]));
    let calendar_name = if state.calendar != 0 {
        calendar(state.calendar).identifier.clone()
    } else {
        language_data::supplemental::preferred_calendar_for_locale(&locale_id)
    };
    (locale_id, calendar_name)
}

fn formatter_pattern(state: &DateFormatter) -> String {
    match &state.format {
        Some(format) => format.clone(),
        None => {
            let (locale_id, calendar_name) = locale_and_calendar(state);
            language_data::dates::style_pattern_for(&locale_id, &calendar_name, state.date_style, state.time_style)
        }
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
    let (locale_id, calendar_name) = locale_and_calendar(state);
    let kind = kind_of(&calendar_name).unwrap_or(Kind::Gregorian);
    let (first_weekday, min_days) = if kind == Kind::Iso8601 {
        (2, 4)
    } else {
        language_data::supplemental::week_rules_for_locale(&locale_id)
    };
    (kind, first_weekday, min_days)
}

fn effective_am_pm(state: &DateFormatter, locale_id: &str, calendar_name: &str) -> (String, String) {
    let data = language_data::dates::calendar_date_data(locale_id, calendar_name);
    let am = state
        .am
        .clone()
        .or_else(|| data.day_periods[0].get(&0).cloned())
        .unwrap_or_else(|| "AM".into());
    let pm = state
        .pm
        .clone()
        .or_else(|| data.day_periods[0].get(&1).cloned())
        .unwrap_or_else(|| "PM".into());
    (am, pm)
}

fn pattern_needs_day_periods(pattern: &str) -> bool {
    tokens(pattern)
        .iter()
        .any(|token| matches!(token, Token::Field('a' | 'b' | 'B', _)))
}

fn format_with(state: &DateFormatter, pattern: &str, date: Id) -> String {
    let unix = date_seconds(date) + SINCE_1970;
    let (kind, first_weekday, min_days) = formatter_kind(state);
    let (locale_id, calendar_name) = locale_and_calendar(state);
    let (am, pm) = if pattern_needs_day_periods(pattern) {
        effective_am_pm(state, &locale_id, &calendar_name)
    } else {
        (
            state.am.clone().unwrap_or_else(|| "AM".into()),
            state.pm.clone().unwrap_or_else(|| "PM".into()),
        )
    };
    let moment = Moment {
        kind,
        wall: unix_to_wall(state.zone, unix),
        offset: zone_offset(state.zone, unix),
        zone: Some(or_default(state.zone)),
        first_weekday,
        min_days,
        am,
        pm,
    };
    format_date_localized(
        pattern,
        &moment,
        &locale_id,
        &calendar_name,
        state.am.as_deref(),
        state.pm.as_deref(),
    )
}

/// Returns the localized relative day name (`"Today"`, `"Yesterday"`, `"Tomorrow"`, etc.) for a
/// relative formatter by sharing `relative_date_formatter`'s table, else `None`.
fn relative_day(state: &DateFormatter, locale_id: &str, date: Id) -> Option<String> {
    let unix = date_seconds(date) + SINCE_1970;
    let now = extras::now_since_2001() + SINCE_1970;
    let day = split_wall(unix_to_wall(state.zone, unix)).0;
    let today = split_wall(unix_to_wall(state.zone, now)).0;
    crate::apple::services::everyday::relative_date_formatter::relative_day_word(locale_id, day - today)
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
    if state.format.is_none() && state.relative && state.date_style != 0 {
        let (locale_id, calendar_name) = locale_and_calendar(state);
        if let Some(word) = relative_day(state, &locale_id, date) {
            let time = language_data::dates::style_pattern_for(&locale_id, &calendar_name, 0, state.time_style);
            if time.is_empty() {
                return string::hand_out(&word);
            }
            let formatted_time = format_with(state, &time, date);
            let cal_data = language_data::dates::calendar_date_data(&locale_id, &calendar_name);
            let style_index = (state.date_style - 1).clamp(0, 3) as usize;
            let joiner = cal_data.date_time_at_formats[style_index]
                .as_deref()
                .unwrap_or(&cal_data.date_time_formats[style_index])
                .replace('\'', "");
            let combined = joiner.replace("{1}", &word).replace("{0}", &formatted_time);
            return string::hand_out(&combined);
        }
    }
    string::hand_out(&format_with(state, &formatter_pattern(state), date))
}

extern "C" fn formatter_date_from_string(this: Id, _: Sel, text: Id) -> Id {
    if text == 0 {
        return 0;
    }
    let state = formatter(this);
    let pattern = formatter_pattern(state);
    let (kind, first_weekday, min_days) = formatter_kind(state);
    let (locale_id, calendar_name) = locale_and_calendar(state);
    let (am, pm) = if pattern_needs_day_periods(&pattern) {
        effective_am_pm(state, &locale_id, &calendar_name)
    } else {
        (
            state.am.clone().unwrap_or_else(|| "AM".into()),
            state.pm.clone().unwrap_or_else(|| "PM".into()),
        )
    };
    let two_digit_start = match state.two_digit_start {
        0 => default_two_digit_start(),
        date => unix_to_wall(state.zone, date_seconds(date) + SINCE_1970),
    };
    let start_year = cal_date(kind, two_digit_start).year;
    let text = string::get(text);
    let source = if state.lenient {
        text.trim().to_string()
    } else {
        text.clone()
    };
    let Some(parsed) = parse_date_localized(
        &pattern,
        &source,
        kind,
        &locale_id,
        &calendar_name,
        &am,
        &pm,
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
    let unix = if let Some(zone_id) = &parsed.zone_id {
        let resolved_zone = zones::find_known(zone_id);
        if resolved_zone != 0 {
            wall_to_unix(resolved_zone, wall)
        } else {
            wall_to_unix(state.zone, wall)
        }
    } else if let Some(metazone) = &parsed.generic_metazone {
        let formatter_zone = or_default(state.zone);
        let formatter_iana = zones::canonical_name_of(formatter_zone);
        if language_data::supplemental::metazone_for_zone(&formatter_iana) == Some(metazone.as_str()) {
            wall_to_unix(formatter_zone, wall)
        } else if let Some(golden_zone) = language_data::supplemental::metazone_golden_zone(metazone)
            .map(zones::find_known)
            .filter(|&zone| zone != 0)
        {
            wall_to_unix(golden_zone, wall)
        } else if let Some((standard, _)) = language_data::supplemental::metazone_offsets_for(metazone) {
            wall - standard as f64
        } else {
            wall_to_unix(state.zone, wall)
        }
    } else if let Some(offset) = parsed.offset {
        wall - offset as f64
    } else {
        wall_to_unix(state.zone, wall)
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
    string::hand_out(&formatter_pattern(formatter(this)))
}

extern "C" fn formatter_set_date_format(this: Id, _: Sel, format: Id) {
    formatter(this).format = if format == 0 { None } else { Some(string::get(format)) };
}

extern "C" fn formatter_set_localized_format_from_template(this: Id, _: Sel, template: Id) {
    if template == 0 {
        formatter(this).format = None;
        return;
    }
    let state = formatter(this);
    let (locale_id, calendar_name) = locale_and_calendar(state);
    let formatted = language_data::dates::format_from_template(&locale_id, &calendar_name, &string::get(template));
    state.format = Some(formatted);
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
    let state = formatter(this);
    state.locale = locale;
    state.derived_calendar = 0;
}

extern "C" fn formatter_time_zone(this: Id, _: Sel) -> Id {
    or_default(formatter(this).zone)
}

extern "C" fn formatter_calendar(this: Id, _: Sel) -> Id {
    let state = formatter(this);
    if state.calendar != 0 {
        return state.calendar;
    }
    if state.derived_calendar == 0 {
        let (_, calendar_name) = locale_and_calendar(state);
        let calendar_object = runtime::send(
            runtime::class_named("NSCalendar"),
            "calendarWithIdentifier:",
            &[string::hand_out(&calendar_name)],
        );
        let locale = formatter_locale(this, 0);
        if calendar_object != 0 {
            runtime::send(calendar_object, "setLocale:", &[locale]);
            state.derived_calendar = calendar_object;
        } else {
            state.derived_calendar = runtime::send(runtime::class_named("NSCalendar"), "currentCalendar", &[]);
        }
    }
    state.derived_calendar
}

extern "C" fn formatter_set_calendar(this: Id, _: Sel, value: Id) {
    let state = formatter(this);
    state.calendar = value;
    state.derived_calendar = 0;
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
    let state = formatter(this);
    let (locale_id, calendar_name) = locale_and_calendar(state);
    string::hand_out(&effective_am_pm(state, &locale_id, &calendar_name).0)
}

extern "C" fn formatter_set_am(this: Id, _: Sel, value: Id) {
    formatter(this).am = if value == 0 { None } else { Some(string::get(value)) };
}

extern "C" fn formatter_pm(this: Id, _: Sel) -> Id {
    let state = formatter(this);
    let (locale_id, calendar_name) = locale_and_calendar(state);
    string::hand_out(&effective_am_pm(state, &locale_id, &calendar_name).1)
}

extern "C" fn formatter_set_pm(this: Id, _: Sel, value: Id) {
    formatter(this).pm = if value == 0 { None } else { Some(string::get(value)) };
}

extern "C" fn formatter_default_date(this: Id, _: Sel) -> Id {
    formatter(this).default_date
}

extern "C" fn formatter_set_default_date(this: Id, _: Sel, value: Id) {
    formatter(this).default_date = value;
}

extern "C" fn formatter_localized_string(class: Class, _: Sel, date: Id, date_style: usize, time_style: usize) -> Id {
    let object = runtime::alloc_instance(class);
    formatter_set_date_style(object, 0, date_style);
    formatter_set_time_style(object, 0, time_style);
    formatter_string_from_date(object, 0, date)
}

/// Resolves `dateFormatFromTemplate:options:locale:` via CLDR skeleton matching.
extern "C" fn formatter_format_from_template(_: Class, _: Sel, template: Id, _options: usize, locale: Id) -> Id {
    if template == 0 {
        return string::hand_out("");
    }
    let effective_locale = if locale != 0 {
        locale
    } else {
        runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[])
    };
    let locale_id = string::get(runtime::send(effective_locale, "localeIdentifier", &[]));
    let calendar_name = language_data::supplemental::preferred_calendar_for_locale(&locale_id);
    let result = language_data::dates::format_from_template(&locale_id, &calendar_name, &string::get(template));
    string::hand_out(&result)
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
