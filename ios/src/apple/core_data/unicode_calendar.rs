//! Pure-Rust ICU `ucal_*` calendar operations plus shared ICU error and UTF-16 helpers.
//!
//! Used by `super::unicode` and sibling `unicode_{dates, numbers, plurals, resources, time_zones,
//! converters}` so .NET, Hermes, and native iOS runtimes work on both PC and Android. Uses
//! `super::{dates, language_data, unicode_resources, unicode_time_zones}`.
//!
//! Main parts, in order: shared ICU error/UTF-16 helpers, `CalendarState` and offset math,
//! `ucal_*` calendar entry points, and `register`.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::ptr;

use super::dates::calendar_math::{
    cal_date, cal_wall, days_from_civil, kind_of, week_of_month, week_of_year, weekday_of, Kind,
};
use super::dates::zone_data;
use super::language_data;
use super::unicode_resources::make_enumeration;
pub(super) use super::unicode_time_zones::default_zone_id;
use crate::loader::symbols::Registry;

pub(super) const ICU_ZERO_ERROR: i32 = 0;
pub(super) const ICU_STRING_NOT_TERMINATED_WARNING: i32 = -124;
pub(super) const ICU_ILLEGAL_ARGUMENT_ERROR: i32 = 1;
pub(super) const ICU_MISSING_RESOURCE_ERROR: i32 = 2;
pub(super) const ICU_INDEX_OUT_OF_BOUNDS_ERROR: i32 = 8;
pub(super) const ICU_PARSE_ERROR: i32 = 9;
pub(super) const ICU_BUFFER_OVERFLOW_ERROR: i32 = 15;

const MILLIS_PER_SECOND: f64 = 1000.0;
const SECONDS_PER_DAY: i64 = 86_400;

/// Returns whether the ICU status pointer already holds a failure code.
pub(super) unsafe fn status_failed(status: *mut i32) -> bool {
    !status.is_null() && *status > ICU_ZERO_ERROR
}

/// Writes `code` into an ICU status pointer when non-null.
pub(super) unsafe fn set_status(status: *mut i32, code: i32) {
    if !status.is_null() {
        *status = code;
    }
}

/// Reads an optional NUL-terminated C string as UTF-8, defaulting to `fallback`.
pub(super) unsafe fn read_cstr(pointer: *const c_char, fallback: &str) -> String {
    if pointer.is_null() {
        return fallback.to_string();
    }
    let text = CStr::from_ptr(pointer).to_string_lossy().into_owned();
    if text.is_empty() {
        fallback.to_string()
    } else {
        text
    }
}

/// Returns the raw UTF-16 code-unit slice for an ICU string (`length < 0` means NUL-terminated).
pub(super) unsafe fn read_utf16_slice<'a>(pointer: *const u16, length: i32) -> &'a [u16] {
    if pointer.is_null() || length == 0 {
        return &[];
    }
    if length < 0 {
        let mut count = 0usize;
        while *pointer.add(count) != 0 {
            count += 1;
        }
        std::slice::from_raw_parts(pointer, count)
    } else {
        std::slice::from_raw_parts(pointer, length as usize)
    }
}

/// Reads an ICU UTF-16 string (`length < 0` means NUL-terminated).
pub(super) unsafe fn read_utf16(pointer: *const u16, length: i32) -> String {
    String::from_utf16_lossy(read_utf16_slice(pointer, length))
}

/// Writes `text` into an ICU UTF-16 output buffer following ICU preflighting and NUL rules.
pub(super) unsafe fn write_utf16(text: &str, buffer: *mut u16, capacity: i32, status: *mut i32) -> i32 {
    if status_failed(status) {
        return 0;
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let needed = units.len() as i32;
    if capacity < 0 || (capacity > 0 && buffer.is_null()) {
        set_status(status, ICU_ILLEGAL_ARGUMENT_ERROR);
        return 0;
    }
    if needed > capacity {
        if !buffer.is_null() && capacity > 0 {
            ptr::copy_nonoverlapping(units.as_ptr(), buffer, capacity as usize);
        }
        set_status(status, ICU_BUFFER_OVERFLOW_ERROR);
        return needed;
    }
    if !buffer.is_null() && needed > 0 {
        ptr::copy_nonoverlapping(units.as_ptr(), buffer, units.len());
    }
    if needed < capacity && !buffer.is_null() {
        *buffer.add(units.len()) = 0;
    } else if needed == capacity {
        set_status(status, ICU_STRING_NOT_TERMINATED_WARNING);
    }
    needed
}

// ----- UCalendar (`ucal_*`) -----

#[derive(Clone)]
pub(super) struct CalendarState {
    pub locale_id: String,
    pub calendar_name: String,
    pub zone_id: String,
    pub millis: f64,
    pub first_weekday: i64,
    pub min_days: i64,
    pub lenient: bool,
    pub set_fields: HashMap<i32, i32>,
}

impl CalendarState {
    pub(super) fn new(zone_id: String, locale_id: String, calendar_name: String) -> CalendarState {
        let (first_weekday, min_days) = language_data::supplemental::week_rules_for_locale(&locale_id);
        CalendarState {
            locale_id,
            calendar_name,
            zone_id,
            millis: now_millis(),
            first_weekday,
            min_days,
            lenient: true,
            set_fields: HashMap::new(),
        }
    }

    pub(super) fn offset_and_daylight_seconds(&self, unix_seconds: i64) -> (i64, i64) {
        if let Some(data) = zone_data::zone(&self.zone_id) {
            let period = data.at(unix_seconds);
            if period.daylight {
                let (standard, _) = data.standard_and_daylight(unix_seconds);
                return (standard.offset, period.offset - standard.offset);
            }
            return (period.offset, 0);
        }
        (parse_gmt_offset_seconds(&self.zone_id).unwrap_or(0), 0)
    }

    pub(super) fn total_offset_seconds(&self, unix_seconds: i64) -> i64 {
        let (raw, daylight) = self.offset_and_daylight_seconds(unix_seconds);
        raw + daylight
    }

    pub(super) fn kind(&self) -> Kind {
        kind_of(&self.calendar_name).unwrap_or(Kind::Gregorian)
    }

    fn flush_fields(&mut self) {
        if self.set_fields.is_empty() {
            return;
        }
        let unix = (self.millis / MILLIS_PER_SECOND).floor() as i64;
        let total_offset = self.total_offset_seconds(unix);
        let wall = self.millis / MILLIS_PER_SECOND + total_offset as f64;
        let current = cal_date(self.kind(), wall);
        let era = self.set_fields.get(&0).copied().map(i64::from).unwrap_or(current.era);
        let year = self
            .set_fields
            .get(&1)
            .or_else(|| self.set_fields.get(&19))
            .copied()
            .map(i64::from)
            .unwrap_or(current.year);
        let month = self
            .set_fields
            .get(&2)
            .copied()
            .map(|month| i64::from(month) + 1)
            .unwrap_or(current.month);
        let day = self.set_fields.get(&5).copied().map(i64::from).unwrap_or(current.day);
        let hour = if let Some(&hour24) = self.set_fields.get(&11) {
            i64::from(hour24)
        } else if let Some(&hour12) = self.set_fields.get(&10) {
            let pm = self
                .set_fields
                .get(&9)
                .copied()
                .unwrap_or(if current.hour >= 12 { 1 } else { 0 });
            i64::from(hour12 % 12) + if pm != 0 { 12 } else { 0 }
        } else {
            current.hour
        };
        let minute = self
            .set_fields
            .get(&12)
            .copied()
            .map(i64::from)
            .unwrap_or(current.minute);
        let second = self
            .set_fields
            .get(&13)
            .copied()
            .map(i64::from)
            .unwrap_or(current.second);
        let millisecond = self.set_fields.get(&14).copied().map(i64::from).unwrap_or(0);
        let new_wall = cal_wall(
            self.kind(),
            era,
            year,
            month,
            day,
            hour,
            minute,
            second,
            millisecond * 1_000_000,
        );
        let new_unix = new_wall - self.total_offset_seconds(new_wall.floor() as i64) as f64;
        self.millis = new_unix * MILLIS_PER_SECOND;
        self.set_fields.clear();
    }

    fn get_field(&mut self, field: i32) -> i32 {
        self.flush_fields();
        let unix = (self.millis / MILLIS_PER_SECOND).floor() as i64;
        let (raw_offset, daylight_offset) = self.offset_and_daylight_seconds(unix);
        let wall = self.millis / MILLIS_PER_SECOND + (raw_offset + daylight_offset) as f64;
        let date = cal_date(self.kind(), wall);
        let weekday = weekday_of(date.days);
        let millis_part = self.millis.rem_euclid(MILLIS_PER_SECOND).floor() as i32;
        match field {
            0 => date.era as i32,
            1 | 19 => date.year as i32,
            2 => (date.month - 1) as i32,
            3 => week_of_year(date.days, self.first_weekday, self.min_days).0 as i32,
            4 => week_of_month(&date, self.first_weekday, self.min_days) as i32,
            5 => date.day as i32,
            6 => (date.days - days_from_civil(date.year, 1, 1) + 1) as i32,
            7 => weekday as i32,
            8 => ((date.day - 1) / 7 + 1) as i32,
            9 => i32::from(date.hour >= 12),
            10 => (date.hour % 12) as i32,
            11 => date.hour as i32,
            12 => date.minute as i32,
            13 => date.second as i32,
            14 => millis_part,
            15 => (raw_offset * 1000) as i32,
            16 => (daylight_offset * 1000) as i32,
            17 => week_of_year(date.days, self.first_weekday, self.min_days).1 as i32,
            18 => ((weekday - self.first_weekday).rem_euclid(7) + 1) as i32,
            20 => (date.days + 2_440_588) as i32,
            21 => ((date.hour * 3600 + date.minute * 60 + date.second) * 1000) as i32 + millis_part,
            _ => 0,
        }
    }
}

pub(super) fn parse_gmt_offset_seconds(name: &str) -> Option<i64> {
    let trimmed = name.trim();
    if matches!(
        trimmed.to_ascii_uppercase().as_str(),
        "GMT" | "UTC" | "ETC/UTC" | "ETC/GMT"
    ) {
        return Some(0);
    }
    let rest = trimmed
        .strip_prefix("GMT")
        .or_else(|| trimmed.strip_prefix("UTC"))
        .or_else(|| trimmed.strip_prefix("Etc/GMT"))?;
    let (sign, digits) = if let Some(after) = rest.strip_prefix('+') {
        (1i64, after)
    } else if let Some(after) = rest.strip_prefix('-') {
        (-1i64, after)
    } else {
        return None;
    };
    let (hours, minutes) = if let Some((hours_text, minutes_text)) = digits.split_once(':') {
        (hours_text.parse::<i64>().ok()?, minutes_text.parse::<i64>().ok()?)
    } else if digits.len() == 4 {
        (digits[..2].parse::<i64>().ok()?, digits[2..].parse::<i64>().ok()?)
    } else {
        (digits.parse::<i64>().ok()?, 0)
    };
    let raw = (hours * 3600) + (minutes * 60);
    Some(if trimmed.starts_with("Etc/GMT") {
        -sign * raw
    } else {
        sign * raw
    })
}

pub(super) fn now_millis() -> f64 {
    let mut clock = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut clock) };
    (clock.tv_sec as f64) * MILLIS_PER_SECOND + (clock.tv_nsec as f64) / 1_000_000.0
}

unsafe extern "C" fn ucal_open(
    zone_id: *const u16,
    zone_len: i32,
    locale: *const c_char,
    kind: i32,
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
    let calendar_name = if kind == 1 {
        "gregorian".to_string()
    } else {
        language_data::supplemental::preferred_calendar_for_locale(&locale_id)
    };
    Box::into_raw(Box::new(CalendarState::new(zone, locale_id, calendar_name))) as *mut c_void
}

unsafe extern "C" fn ucal_close(calendar: *mut c_void) {
    if !calendar.is_null() {
        drop(Box::from_raw(calendar as *mut CalendarState));
    }
}

unsafe extern "C" fn ucal_clone(calendar: *const c_void, status: *mut i32) -> *mut c_void {
    if status_failed(status) || calendar.is_null() {
        return ptr::null_mut();
    }
    Box::into_raw(Box::new((*(calendar as *const CalendarState)).clone())) as *mut c_void
}

unsafe extern "C" fn ucal_get_millis(calendar: *const c_void, status: *mut i32) -> f64 {
    if status_failed(status) || calendar.is_null() {
        return 0.0;
    }
    let state = &mut *(calendar as *mut CalendarState);
    state.flush_fields();
    state.millis
}

unsafe extern "C" fn ucal_set_millis(calendar: *mut c_void, date_time: f64, status: *mut i32) {
    if status_failed(status) || calendar.is_null() {
        return;
    }
    let state = &mut *(calendar as *mut CalendarState);
    state.millis = date_time;
    state.set_fields.clear();
}

extern "C" fn ucal_get_now() -> f64 {
    now_millis()
}

unsafe extern "C" fn ucal_get(calendar: *const c_void, field: i32, status: *mut i32) -> i32 {
    if status_failed(status) || calendar.is_null() {
        return 0;
    }
    (*(calendar as *mut CalendarState)).get_field(field)
}

unsafe extern "C" fn ucal_set(calendar: *mut c_void, field: i32, value: i32) {
    if !calendar.is_null() {
        (*(calendar as *mut CalendarState)).set_fields.insert(field, value);
    }
}

unsafe extern "C" fn ucal_set_date(calendar: *mut c_void, year: i32, month: i32, date: i32, status: *mut i32) {
    if status_failed(status) || calendar.is_null() {
        return;
    }
    let state = &mut *(calendar as *mut CalendarState);
    state.set_fields.insert(1, year);
    state.set_fields.insert(2, month);
    state.set_fields.insert(5, date);
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn ucal_set_date_time(
    calendar: *mut c_void,
    year: i32,
    month: i32,
    date: i32,
    hour: i32,
    minute: i32,
    second: i32,
    status: *mut i32,
) {
    if status_failed(status) || calendar.is_null() {
        return;
    }
    let state = &mut *(calendar as *mut CalendarState);
    for (field, value) in [(1, year), (2, month), (5, date), (11, hour), (12, minute), (13, second)] {
        state.set_fields.insert(field, value);
    }
}

unsafe extern "C" fn ucal_clear(calendar: *mut c_void) {
    if !calendar.is_null() {
        let state = &mut *(calendar as *mut CalendarState);
        state.millis = 0.0;
        state.set_fields.clear();
    }
}

unsafe extern "C" fn ucal_clear_field(calendar: *mut c_void, field: i32) {
    if !calendar.is_null() {
        (*(calendar as *mut CalendarState)).set_fields.remove(&field);
    }
}

unsafe extern "C" fn ucal_is_set(calendar: *const c_void, field: i32) -> i32 {
    i32::from(!calendar.is_null() && (*(calendar as *const CalendarState)).set_fields.contains_key(&field))
}

unsafe extern "C" fn ucal_add(calendar: *mut c_void, field: i32, amount: i32, status: *mut i32) {
    if status_failed(status) || calendar.is_null() {
        return;
    }
    let state = &mut *(calendar as *mut CalendarState);
    state.flush_fields();
    let step = i64::from(amount);
    match field {
        14 => state.millis += step as f64,
        13 => state.millis += (step * 1000) as f64,
        12 => state.millis += (step * 60_000) as f64,
        10 | 11 => state.millis += (step * 3_600_000) as f64,
        5..=7 => state.millis += (step * SECONDS_PER_DAY * 1000) as f64,
        3 | 4 => state.millis += (step * 7 * SECONDS_PER_DAY * 1000) as f64,
        1 | 2 => {
            let current = state.get_field(field);
            state.set_fields.insert(field, current + amount);
            state.flush_fields();
        }
        _ => {}
    }
}

unsafe extern "C" fn ucal_get_attribute(calendar: *const c_void, attribute: i32) -> i32 {
    if calendar.is_null() {
        return -1;
    }
    let state = &*(calendar as *const CalendarState);
    match attribute {
        0 => i32::from(state.lenient),
        1 => state.first_weekday as i32,
        2 => state.min_days as i32,
        _ => 0,
    }
}

unsafe extern "C" fn ucal_set_attribute(calendar: *mut c_void, attribute: i32, value: i32) {
    if calendar.is_null() {
        return;
    }
    let state = &mut *(calendar as *mut CalendarState);
    match attribute {
        0 => state.lenient = value != 0,
        1 => state.first_weekday = i64::from(value),
        2 => state.min_days = i64::from(value),
        _ => {}
    }
}

unsafe extern "C" fn ucal_get_limit(calendar: *const c_void, field: i32, limit: i32, status: *mut i32) -> i32 {
    if status_failed(status) || calendar.is_null() {
        return 0;
    }
    let (minimum, maximum) = match field {
        0 | 9 => (0, 1),
        1 | 17 | 19 => (1, 9999),
        2 | 10 => (0, 11),
        3 => (1, 53),
        4 => (0, 6),
        5 => (1, 31),
        6 => (1, 366),
        7 | 18 => (1, 7),
        11 => (0, 23),
        12 | 13 => (0, 59),
        14 => (0, 999),
        _ => (0, 0),
    };
    if matches!(limit, 0 | 2 | 4) {
        minimum
    } else {
        maximum
    }
}

unsafe extern "C" fn ucal_in_daylight_time(calendar: *const c_void, status: *mut i32) -> i32 {
    if status_failed(status) || calendar.is_null() {
        return 0;
    }
    let state = &*(calendar as *const CalendarState);
    let unix = (state.millis / MILLIS_PER_SECOND).floor() as i64;
    i32::from(state.offset_and_daylight_seconds(unix).1 != 0)
}

unsafe extern "C" fn ucal_get_keyword_values_for_locale(
    _key: *const c_char,
    locale: *const c_char,
    commonly_used: i8,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    let locale_id = read_cstr(locale, "en_US");
    let preferred = language_data::supplemental::preferred_calendar_for_locale(&locale_id);
    let mut values = vec![preferred.clone()];
    if commonly_used == 0 {
        for name in [
            "gregorian",
            "buddhist",
            "japanese",
            "chinese",
            "hebrew",
            "islamic",
            "islamic-civil",
            "islamic-umalqura",
            "persian",
            "indian",
            "coptic",
            "ethiopic",
            "dangi",
        ] {
            if name != preferred {
                values.push(name.to_string());
            }
        }
    }
    make_enumeration(values)
}

unsafe extern "C" fn ucal_get_type(calendar: *const c_void, status: *mut i32) -> *const c_char {
    if status_failed(status) || calendar.is_null() {
        return c"gregorian".as_ptr();
    }
    match (*(calendar as *const CalendarState)).calendar_name.as_str() {
        "buddhist" => c"buddhist".as_ptr(),
        "japanese" => c"japanese".as_ptr(),
        "hebrew" => c"hebrew".as_ptr(),
        "islamic" => c"islamic".as_ptr(),
        "islamic-civil" => c"islamic-civil".as_ptr(),
        "islamic-umalqura" => c"islamic-umalqura".as_ptr(),
        "persian" => c"persian".as_ptr(),
        "chinese" => c"chinese".as_ptr(),
        "indian" => c"indian".as_ptr(),
        "coptic" => c"coptic".as_ptr(),
        "ethiopic" => c"ethiopic".as_ptr(),
        "dangi" => c"dangi".as_ptr(),
        _ => c"gregorian".as_ptr(),
    }
}

unsafe extern "C" fn ucal_get_day_of_week_type(calendar: *const c_void, day: i32, status: *mut i32) -> i32 {
    if status_failed(status) || calendar.is_null() {
        return 0;
    }
    let parts = language_data::split_locale(&(*(calendar as *const CalendarState)).locale_id);
    let (start, end) = language_data::supplemental::weekend_for(parts.region.as_deref());
    let weekday = i64::from(day);
    let is_weekend = if start <= end {
        weekday >= start && weekday <= end
    } else {
        weekday >= start || weekday <= end
    };
    i32::from(is_weekend)
}

/// Registers `ucal_*` calendar functions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! bind {
        ($($name:literal => $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    bind!(
        "ucal_open" => ucal_open, "ucal_close" => ucal_close, "ucal_clone" => ucal_clone,
        "ucal_getMillis" => ucal_get_millis, "ucal_setMillis" => ucal_set_millis, "ucal_getNow" => ucal_get_now,
        "ucal_get" => ucal_get, "ucal_set" => ucal_set, "ucal_setDate" => ucal_set_date,
        "ucal_setDateTime" => ucal_set_date_time, "ucal_clear" => ucal_clear, "ucal_clearField" => ucal_clear_field,
        "ucal_isSet" => ucal_is_set, "ucal_add" => ucal_add, "ucal_roll" => ucal_add,
        "ucal_getAttribute" => ucal_get_attribute, "ucal_setAttribute" => ucal_set_attribute,
        "ucal_getLimit" => ucal_get_limit, "ucal_inDaylightTime" => ucal_in_daylight_time,
        "ucal_getKeywordValuesForLocale" => ucal_get_keyword_values_for_locale, "ucal_getType" => ucal_get_type,
        "ucal_getDayOfWeekType" => ucal_get_day_of_week_type,
    );
}
