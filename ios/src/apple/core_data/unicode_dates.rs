//! Pure-Rust ICU `udat_*`, `udatpg_*`, and `ureldatefmt_*` implementations for `libicucore`.
//!
//! Used by `super::unicode` so .NET, Hermes, and native iOS code can format/parse localized dates,
//! look up CLDR skeletons, and format relative dates on both PC and Android. Uses `super::dates`,
//! `super::language_data`, and `super::unicode_calendar` for shared ICU helpers and `CalendarState`.
//!
//! Main parts, in order: `DateFormatterState` and `udat_*`, `PatternGenerator` and `udatpg_*`,
//! `RelativeDateState` and `ureldatefmt_*`, and `register`.

use std::ffi::{c_char, c_void, CString};
use std::ptr;

use super::dates::{self, components_of, format_date_localized, parse_date_localized_prefix, wall_from_parsed, Moment};
use super::language_data;
use super::unicode_calendar::{
    default_zone_id, read_cstr, read_utf16, read_utf16_slice, set_status, status_failed, write_utf16, CalendarState,
    ICU_PARSE_ERROR,
};
use crate::loader::symbols::Registry;

const MILLIS_PER_SECOND: f64 = 1000.0;
const UDAT_NONE: i32 = -1;
const UDAT_PATTERN: i32 = -2;

#[derive(Clone)]
struct DateFormatterState {
    locale_id: String,
    locale_cstr: CString,
    pattern: String,
    calendar: CalendarState,
    lenient: bool,
    two_digit_start_millis: f64,
    context: i32,
}

impl DateFormatterState {
    fn style_to_pattern(locale_id: &str, calendar_name: &str, time_style: i32, date_style: i32) -> String {
        let data = language_data::dates::calendar_date_data(locale_id, calendar_name);
        let date_part = (0..=3)
            .contains(&date_style)
            .then(|| data.date_formats[date_style as usize].as_str());
        let time_part = (0..=3)
            .contains(&time_style)
            .then(|| data.time_formats[time_style as usize].as_str());
        match (date_part, time_part) {
            (Some(date_pattern), Some(time_pattern)) => {
                let template = data
                    .date_time_formats
                    .get(date_style.clamp(0, 3) as usize)
                    .map(String::as_str)
                    .unwrap_or("{1}, {0}");
                template.replace("{1}", date_pattern).replace("{0}", time_pattern)
            }
            (Some(date_pattern), None) => date_pattern.to_string(),
            (None, Some(time_pattern)) => time_pattern.to_string(),
            (None, None) => String::new(),
        }
    }

    fn format_millis(&self, millis: f64) -> String {
        let unix = millis / MILLIS_PER_SECOND;
        let offset = self.calendar.total_offset_seconds(unix.floor() as i64);
        let moment = Moment {
            kind: self.calendar.kind(),
            wall: unix + offset as f64,
            offset,
            zone: None,
            first_weekday: self.calendar.first_weekday,
            min_days: self.calendar.min_days,
            am: "AM".to_string(),
            pm: "PM".to_string(),
        };
        format_date_localized(
            &self.pattern,
            &moment,
            &self.locale_id,
            &self.calendar.calendar_name,
            None,
            None,
        )
    }

    fn parse_text_prefix(&self, text: &str) -> Option<(f64, usize)> {
        let start_year = dates::cal_date(self.calendar.kind(), self.two_digit_start_millis / MILLIS_PER_SECOND).year;
        let (parsed, consumed_utf16) = parse_date_localized_prefix(
            &self.pattern,
            text,
            self.calendar.kind(),
            &self.locale_id,
            &self.calendar.calendar_name,
            "AM",
            "PM",
            self.calendar.first_weekday,
            start_year,
        )?;
        let base = components_of(
            self.calendar.kind(),
            0.0,
            self.calendar.first_weekday,
            self.calendar.min_days,
        );
        let wall = wall_from_parsed(
            &parsed,
            self.calendar.kind(),
            self.calendar.first_weekday,
            self.calendar.min_days,
            &base,
            false,
            self.lenient,
            self.two_digit_start_millis / MILLIS_PER_SECOND,
        )?;
        let offset = parsed
            .offset
            .unwrap_or_else(|| self.calendar.total_offset_seconds(wall.floor() as i64));
        Some(((wall - offset as f64) * MILLIS_PER_SECOND, consumed_utf16))
    }

    fn symbol_list(&self, symbol_type: i32) -> Vec<String> {
        let data = language_data::dates::calendar_date_data(&self.locale_id, &self.calendar.calendar_name);
        let months = |slot: usize| -> Vec<String> {
            (1u8..=12)
                .map(|month| data.months[slot].get(&month).cloned().unwrap_or_default())
                .collect()
        };
        let weekdays = |slot: usize| -> Vec<String> {
            // ICU weekday symbol arrays are 1-indexed (index 0 is empty, 1 = Sunday .. 7 = Saturday).
            std::iter::once(String::new())
                .chain(data.days[slot].iter().cloned())
                .collect()
        };
        let eras = |slot: usize| -> Vec<String> {
            (0u32..=1)
                .map(|era| data.eras[slot].get(&era).cloned().unwrap_or_default())
                .collect()
        };
        match symbol_type {
            0 => eras(0),
            1 => months(0),
            2 => months(1),
            3 => weekdays(0),
            4 => weekdays(1),
            5 => vec![
                data.day_periods[0].get(&0).cloned().unwrap_or_else(|| "AM".to_string()),
                data.day_periods[0].get(&1).cloned().unwrap_or_else(|| "PM".to_string()),
            ],
            6 => vec!["GyMdkHmsSEDFwWahKzYeugAZvcLQqVUOXxrbB".to_string()],
            7 => eras(1),
            8 => months(2),
            9 => weekdays(3),
            10 => months(3),
            11 => months(4),
            12 => months(5),
            13 => weekdays(4),
            14 => weekdays(5),
            15 => weekdays(7),
            16 => data.quarters[0].to_vec(),
            17 => data.quarters[1].to_vec(),
            18 => data.quarters[2].to_vec(),
            19 => data.quarters[3].to_vec(),
            20 => weekdays(2),
            21 => weekdays(6),
            _ => Vec::new(),
        }
    }
}

unsafe extern "C" fn udat_open(
    time_style: i32,
    date_style: i32,
    locale: *const c_char,
    zone_id: *const u16,
    zone_len: i32,
    pattern: *const u16,
    pattern_len: i32,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    let locale_id = read_cstr(locale, "en_US");
    let zone = if zone_id.is_null() || zone_len == 0 {
        default_zone_id()
    } else {
        read_utf16(zone_id, zone_len)
    };
    let calendar_name = language_data::supplemental::preferred_calendar_for_locale(&locale_id);
    let resolved_pattern = if time_style == UDAT_PATTERN
        || date_style == UDAT_PATTERN
        || (time_style == UDAT_NONE && date_style == UDAT_NONE && !pattern.is_null())
    {
        read_utf16(pattern, pattern_len)
    } else {
        DateFormatterState::style_to_pattern(&locale_id, &calendar_name, time_style, date_style)
    };
    let state = DateFormatterState {
        locale_cstr: CString::new(locale_id.as_str()).unwrap_or_else(|_| CString::new("en_US").unwrap()),
        calendar: CalendarState::new(zone, locale_id.clone(), calendar_name),
        locale_id,
        pattern: resolved_pattern,
        lenient: true,
        two_digit_start_millis: -631_152_000_000.0, // 1950-01-01 UTC
        context: 0,
    };
    Box::into_raw(Box::new(state)) as *mut c_void
}

unsafe extern "C" fn udat_close(formatter: *mut c_void) {
    if !formatter.is_null() {
        drop(Box::from_raw(formatter as *mut DateFormatterState));
    }
}

unsafe extern "C" fn udat_clone(formatter: *const c_void, status: *mut i32) -> *mut c_void {
    if status_failed(status) || formatter.is_null() {
        return ptr::null_mut();
    }
    Box::into_raw(Box::new((*(formatter as *const DateFormatterState)).clone())) as *mut c_void
}

unsafe extern "C" fn udat_format(
    formatter: *const c_void,
    date_millis: f64,
    result: *mut u16,
    capacity: i32,
    _position: *mut c_void,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() {
        return 0;
    }
    let text = (*(formatter as *const DateFormatterState)).format_millis(date_millis);
    write_utf16(&text, result, capacity, status)
}

unsafe extern "C" fn udat_format_calendar(
    formatter: *const c_void,
    calendar: *mut c_void,
    result: *mut u16,
    capacity: i32,
    _position: *mut c_void,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() || calendar.is_null() {
        return 0;
    }
    let millis = (*(calendar as *const CalendarState)).millis;
    let text = (*(formatter as *const DateFormatterState)).format_millis(millis);
    write_utf16(&text, result, capacity, status)
}

unsafe extern "C" fn udat_parse(
    formatter: *const c_void,
    text: *const u16,
    text_len: i32,
    parse_position: *mut i32,
    status: *mut i32,
) -> f64 {
    if status_failed(status) || formatter.is_null() {
        return 0.0;
    }
    let units = read_utf16_slice(text, text_len);
    let start = if !parse_position.is_null() && *parse_position > 0 {
        *parse_position as usize
    } else {
        0
    };
    let Some(tail_units) = units.get(start..) else {
        set_status(status, ICU_PARSE_ERROR);
        return 0.0;
    };
    let tail = String::from_utf16_lossy(tail_units);
    match (*(formatter as *const DateFormatterState)).parse_text_prefix(&tail) {
        Some((millis, consumed_utf16)) => {
            if !parse_position.is_null() {
                *parse_position = (start + consumed_utf16) as i32;
            }
            millis
        }
        None => {
            set_status(status, ICU_PARSE_ERROR);
            0.0
        }
    }
}

unsafe extern "C" fn udat_to_pattern(
    formatter: *const c_void,
    _localized: i8,
    result: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() {
        return 0;
    }
    write_utf16(
        &(*(formatter as *const DateFormatterState)).pattern,
        result,
        capacity,
        status,
    )
}

unsafe extern "C" fn udat_apply_pattern(formatter: *mut c_void, _localized: i8, pattern: *const u16, pattern_len: i32) {
    if !formatter.is_null() {
        (*(formatter as *mut DateFormatterState)).pattern = read_utf16(pattern, pattern_len);
    }
}

unsafe extern "C" fn udat_get_symbols(
    formatter: *const c_void,
    symbol_type: i32,
    symbol_index: i32,
    result: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() || symbol_index < 0 {
        return 0;
    }
    let list = (*(formatter as *const DateFormatterState)).symbol_list(symbol_type);
    let text = list.get(symbol_index as usize).map(String::as_str).unwrap_or("");
    write_utf16(text, result, capacity, status)
}

unsafe extern "C" fn udat_count_symbols(formatter: *const c_void, symbol_type: i32) -> i32 {
    if formatter.is_null() {
        return 0;
    }
    (*(formatter as *const DateFormatterState))
        .symbol_list(symbol_type)
        .len() as i32
}

unsafe extern "C" fn udat_get_calendar(formatter: *const c_void) -> *const c_void {
    if formatter.is_null() {
        return ptr::null();
    }
    &(*(formatter as *const DateFormatterState)).calendar as *const CalendarState as *const c_void
}

unsafe extern "C" fn udat_set_calendar(formatter: *mut c_void, calendar: *const c_void) {
    if !formatter.is_null() && !calendar.is_null() {
        (*(formatter as *mut DateFormatterState)).calendar = (*(calendar as *const CalendarState)).clone();
    }
}

unsafe extern "C" fn udat_is_lenient(formatter: *const c_void) -> i32 {
    i32::from(!formatter.is_null() && (*(formatter as *const DateFormatterState)).lenient)
}

unsafe extern "C" fn udat_set_lenient(formatter: *mut c_void, lenient: i8) {
    if !formatter.is_null() {
        (*(formatter as *mut DateFormatterState)).lenient = lenient != 0;
    }
}

unsafe extern "C" fn udat_get_2digit_year_start(formatter: *const c_void, status: *mut i32) -> f64 {
    if status_failed(status) || formatter.is_null() {
        return 0.0;
    }
    (*(formatter as *const DateFormatterState)).two_digit_start_millis
}

unsafe extern "C" fn udat_set_2digit_year_start(formatter: *mut c_void, date: f64, status: *mut i32) {
    if !status_failed(status) && !formatter.is_null() {
        (*(formatter as *mut DateFormatterState)).two_digit_start_millis = date;
    }
}

unsafe extern "C" fn udat_get_locale_by_type(formatter: *const c_void, _kind: i32, status: *mut i32) -> *const c_char {
    if status_failed(status) || formatter.is_null() {
        return ptr::null();
    }
    (*(formatter as *const DateFormatterState)).locale_cstr.as_ptr()
}

unsafe extern "C" fn udat_set_context(formatter: *mut c_void, context: i32, status: *mut i32) {
    if !status_failed(status) && !formatter.is_null() {
        (*(formatter as *mut DateFormatterState)).context = context;
    }
}

unsafe extern "C" fn udat_get_context(formatter: *const c_void, _context_type: i32, status: *mut i32) -> i32 {
    if status_failed(status) || formatter.is_null() {
        return 0;
    }
    (*(formatter as *const DateFormatterState)).context
}

// ----- UDateTimePatternGenerator (`udatpg_*`) -----

#[derive(Clone)]
struct PatternGeneratorState {
    locale_id: String,
    calendar_name: String,
    date_time_format: String,
}

unsafe extern "C" fn udatpg_open(locale: *const c_char, status: *mut i32) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    let locale_id = read_cstr(locale, "en_US");
    let calendar_name = language_data::supplemental::preferred_calendar_for_locale(&locale_id);
    let data = language_data::dates::calendar_date_data(&locale_id, &calendar_name);
    let date_time_format = data.date_time_formats[2].clone();
    Box::into_raw(Box::new(PatternGeneratorState {
        locale_id,
        calendar_name,
        date_time_format,
    })) as *mut c_void
}

unsafe extern "C" fn udatpg_close(generator: *mut c_void) {
    if !generator.is_null() {
        drop(Box::from_raw(generator as *mut PatternGeneratorState));
    }
}

unsafe extern "C" fn udatpg_clone(generator: *const c_void, status: *mut i32) -> *mut c_void {
    if status_failed(status) || generator.is_null() {
        return ptr::null_mut();
    }
    Box::into_raw(Box::new((*(generator as *const PatternGeneratorState)).clone())) as *mut c_void
}

unsafe extern "C" fn udatpg_get_best_pattern(
    generator: *mut c_void,
    skeleton: *const u16,
    skeleton_len: i32,
    best_pattern: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || generator.is_null() {
        return 0;
    }
    let state = &*(generator as *const PatternGeneratorState);
    let template = read_utf16(skeleton, skeleton_len);
    let resolved = language_data::dates::format_from_template(&state.locale_id, &state.calendar_name, &template);
    write_utf16(&resolved, best_pattern, capacity, status)
}

unsafe extern "C" fn udatpg_get_best_pattern_with_options(
    generator: *mut c_void,
    skeleton: *const u16,
    skeleton_len: i32,
    _options: i32,
    best_pattern: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    udatpg_get_best_pattern(generator, skeleton, skeleton_len, best_pattern, capacity, status)
}

unsafe extern "C" fn udatpg_get_skeleton(
    _generator: *mut c_void,
    pattern: *const u16,
    pattern_len: i32,
    skeleton: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) {
        return 0;
    }
    let raw = read_utf16(pattern, pattern_len);
    let mut out = String::new();
    let mut quoted = false;
    for character in raw.chars() {
        if character == '\'' {
            quoted = !quoted;
        } else if !quoted && character.is_ascii_alphabetic() {
            out.push(character);
        }
    }
    write_utf16(&out, skeleton, capacity, status)
}

unsafe extern "C" fn udatpg_get_date_time_format(generator: *const c_void, length: *mut i32) -> *const u16 {
    if generator.is_null() {
        return ptr::null();
    }
    let state = &*(generator as *const PatternGeneratorState);
    let units: Vec<u16> = state
        .date_time_format
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let leaked = Box::leak(units.into_boxed_slice());
    if !length.is_null() {
        *length = leaked.len().saturating_sub(1) as i32;
    }
    leaked.as_ptr()
}

unsafe extern "C" fn udatpg_set_date_time_format(generator: *mut c_void, pattern: *const u16, length: i32) {
    if !generator.is_null() {
        (*(generator as *mut PatternGeneratorState)).date_time_format = read_utf16(pattern, length);
    }
}

// ----- URelativeDateTimeFormatter (`ureldatefmt_*`) -----

struct RelativeDateState {
    locale_id: String,
    style: i32,
}

unsafe extern "C" fn ureldatefmt_open(
    locale: *const c_char,
    _number_format: *mut c_void,
    width: i32,
    _capitalization: i32,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    Box::into_raw(Box::new(RelativeDateState {
        locale_id: read_cstr(locale, "en_US"),
        style: width.clamp(0, 2),
    })) as *mut c_void
}

unsafe extern "C" fn ureldatefmt_close(formatter: *mut c_void) {
    if !formatter.is_null() {
        drop(Box::from_raw(formatter as *mut RelativeDateState));
    }
}

fn format_relative_numeric(locale_id: &str, style: i32, offset: f64, unit: i32) -> String {
    let unit_index = match unit {
        0 => 0, // year
        2 => 1, // month
        3 => 2, // week
        4 => 3, // day
        5 => 4, // hour
        6 => 5, // minute
        7 => 6, // second
        _ => 3,
    };
    let future = offset >= 0.0;
    let magnitude = offset.abs();
    let count_text = if magnitude.fract() == 0.0 {
        format!("{}", magnitude as i64)
    } else {
        format!("{magnitude}")
    };
    let plural =
        language_data::numbers::plural_category_for(locale_id, magnitude, usize::from(magnitude.fract() != 0.0));
    let unit_text =
        language_data::supplemental::duration_unit_template(locale_id, unit_index, style.clamp(0, 2) as usize, plural)
            .map(|template| template.replace("{0}", &count_text))
            .unwrap_or_else(|| format!("{count_text} units"));
    if future {
        format!("in {unit_text}")
    } else {
        format!("{unit_text} ago")
    }
}

unsafe extern "C" fn ureldatefmt_format_numeric(
    formatter: *const c_void,
    offset: f64,
    unit: i32,
    result: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() {
        return 0;
    }
    let state = &*(formatter as *const RelativeDateState);
    let text = format_relative_numeric(&state.locale_id, state.style, offset, unit);
    write_utf16(&text, result, capacity, status)
}

unsafe extern "C" fn ureldatefmt_format(
    formatter: *const c_void,
    offset: f64,
    unit: i32,
    result: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() {
        return 0;
    }
    let state = &*(formatter as *const RelativeDateState);
    if unit == 4 && offset.fract() == 0.0 {
        if let Some(word) = crate::apple::services::everyday::relative_date_formatter::relative_day_word(
            &state.locale_id,
            offset as i64,
        ) {
            return write_utf16(&word, result, capacity, status);
        }
    }
    let text = format_relative_numeric(&state.locale_id, state.style, offset, unit);
    write_utf16(&text, result, capacity, status)
}

unsafe extern "C" fn ureldatefmt_combine_date_and_time(
    formatter: *const c_void,
    relative_date: *const u16,
    relative_len: i32,
    time_string: *const u16,
    time_len: i32,
    result: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || formatter.is_null() {
        return 0;
    }
    let state = &*(formatter as *const RelativeDateState);
    let date_text = read_utf16(relative_date, relative_len);
    let time_text = read_utf16(time_string, time_len);
    let data = language_data::dates::calendar_date_data(&state.locale_id, "gregorian");
    let combined = data.date_time_formats[2]
        .replace("{1}", &date_text)
        .replace("{0}", &time_text);
    write_utf16(&combined, result, capacity, status)
}

/// Registers `udat_*`, `udatpg_*`, and `ureldatefmt_*`.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! bind {
        ($($name:literal => $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    bind!(
        "udat_open" => udat_open, "udat_close" => udat_close, "udat_clone" => udat_clone,
        "udat_format" => udat_format, "udat_formatCalendar" => udat_format_calendar, "udat_parse" => udat_parse,
        "udat_toPattern" => udat_to_pattern, "udat_applyPattern" => udat_apply_pattern,
        "udat_getSymbols" => udat_get_symbols, "udat_countSymbols" => udat_count_symbols,
        "udat_getCalendar" => udat_get_calendar, "udat_setCalendar" => udat_set_calendar,
        "udat_isLenient" => udat_is_lenient, "udat_setLenient" => udat_set_lenient,
        "udat_get2DigitYearStart" => udat_get_2digit_year_start, "udat_set2DigitYearStart" => udat_set_2digit_year_start,
        "udat_getLocaleByType" => udat_get_locale_by_type, "udat_setContext" => udat_set_context, "udat_getContext" => udat_get_context,
        "udatpg_open" => udatpg_open, "udatpg_close" => udatpg_close, "udatpg_clone" => udatpg_clone,
        "udatpg_getBestPattern" => udatpg_get_best_pattern, "udatpg_getBestPatternWithOptions" => udatpg_get_best_pattern_with_options,
        "udatpg_getSkeleton" => udatpg_get_skeleton, "udatpg_getBaseSkeleton" => udatpg_get_skeleton,
        "udatpg_getDateTimeFormat" => udatpg_get_date_time_format, "udatpg_setDateTimeFormat" => udatpg_set_date_time_format,
        "ureldatefmt_open" => ureldatefmt_open, "ureldatefmt_close" => ureldatefmt_close,
        "ureldatefmt_format" => ureldatefmt_format, "ureldatefmt_formatNumeric" => ureldatefmt_format_numeric,
        "ureldatefmt_combineDateAndTime" => ureldatefmt_combine_date_and_time,
    );
}
