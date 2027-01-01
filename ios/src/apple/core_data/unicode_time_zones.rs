//! Pure-Rust ICU `ucal_*` time-zone queries, canonicalization, and Windows ID mapping.
//!
//! Used by `super::unicode` and `super::unicode_calendar` so .NET, Hermes, and native iOS code
//! can enumerate time zones, query display names, and map Windows zone IDs on both PC and Android.
//! Uses `super::{dates, language_data, unicode_calendar, unicode_resources}` and `time_zone`.
//!
//! Main parts, in order: default zone storage, Windows-to-IANA mapping table, `ucal_*` time-zone
//! entry points, and `register`.

use std::ffi::{c_char, c_void};
use std::ptr;
use std::sync::Mutex;

use super::dates::zone_data;
use super::language_data;
use super::unicode_calendar::{now_millis, read_cstr, read_utf16, status_failed, write_utf16, CalendarState};
use super::unicode_resources::make_enumeration;
use crate::apple::services::system::time_zone;
use crate::loader::symbols::Registry;

const MILLIS_PER_SECOND: f64 = 1000.0;

static DEFAULT_ZONE_ID: Mutex<Option<String>> = Mutex::new(None);

const WINDOWS_TO_IANA: &[(&str, &str)] = &[
    ("UTC", "Etc/UTC"),
    ("GMT Standard Time", "Europe/London"),
    ("Greenwich Standard Time", "Atlantic/Reykjavik"),
    ("W. Europe Standard Time", "Europe/Berlin"),
    ("Central Europe Standard Time", "Europe/Budapest"),
    ("Romance Standard Time", "Europe/Paris"),
    ("Central European Standard Time", "Europe/Warsaw"),
    ("GTB Standard Time", "Europe/Bucharest"),
    ("E. Europe Standard Time", "Europe/Chisinau"),
    ("FLE Standard Time", "Europe/Kiev"),
    ("Russian Standard Time", "Europe/Moscow"),
    ("Belarus Standard Time", "Europe/Minsk"),
    ("Eastern Standard Time", "America/New_York"),
    ("Central Standard Time", "America/Chicago"),
    ("Mountain Standard Time", "America/Denver"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("Alaskan Standard Time", "America/Anchorage"),
    ("Hawaiian Standard Time", "Pacific/Honolulu"),
    ("Tokyo Standard Time", "Asia/Tokyo"),
    ("China Standard Time", "Asia/Shanghai"),
    ("Korea Standard Time", "Asia/Seoul"),
    ("India Standard Time", "Asia/Kolkata"),
    ("AUS Eastern Standard Time", "Australia/Sydney"),
    ("New Zealand Standard Time", "Pacific/Auckland"),
];

/// Returns the ICU default time-zone ID (custom override or `NSTimeZone` default zone).
pub(super) fn default_zone_id() -> String {
    if let Some(custom) = DEFAULT_ZONE_ID
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
    {
        return custom.clone();
    }
    time_zone::name_of(time_zone::default_zone())
}

unsafe extern "C" fn ucal_get_daylight_savings(zone_id: *const u16, status: *mut i32) -> i32 {
    if status_failed(status) {
        return 0;
    }
    let name = read_utf16(zone_id, -1);
    let Some(data) = zone_data::zone(&name) else {
        return 0;
    };
    let unix = (now_millis() / MILLIS_PER_SECOND).floor() as i64;
    let (standard, daylight) = data.standard_and_daylight(unix);
    daylight.map_or(0, |summer| ((summer.offset - standard.offset) * 1000) as i32)
}

unsafe extern "C" fn ucal_set_time_zone(calendar: *mut c_void, zone_id: *const u16, length: i32, status: *mut i32) {
    if status_failed(status) || calendar.is_null() {
        return;
    }
    (*(calendar as *mut CalendarState)).zone_id = if zone_id.is_null() || length == 0 {
        default_zone_id()
    } else {
        read_utf16(zone_id, length)
    };
}

unsafe extern "C" fn ucal_get_time_zone_id(
    calendar: *const c_void,
    result: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || calendar.is_null() {
        return 0;
    }
    write_utf16(&(*(calendar as *const CalendarState)).zone_id, result, capacity, status)
}

unsafe extern "C" fn ucal_get_default_time_zone(result: *mut u16, capacity: i32, status: *mut i32) -> i32 {
    write_utf16(&default_zone_id(), result, capacity, status)
}

unsafe extern "C" fn ucal_set_default_time_zone(zone_id: *const u16, status: *mut i32) {
    if status_failed(status) {
        return;
    }
    let name = read_utf16(zone_id, -1);
    *DEFAULT_ZONE_ID.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = (!name.is_empty()).then_some(name);
}

unsafe extern "C" fn ucal_get_time_zone_display_name(
    calendar: *const c_void,
    style: i32,
    locale: *const c_char,
    result: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) || calendar.is_null() {
        return 0;
    }
    let state = &*(calendar as *const CalendarState);
    let locale_id = read_cstr(locale, &state.locale_id);
    let unix = (state.millis / MILLIS_PER_SECOND).floor() as i64;
    let object = time_zone::find_known(&state.zone_id);
    let text = if object != 0 {
        time_zone::localized_name_at(object, unix as f64, style as isize, &locale_id)
    } else if let Some(data) = zone_data::zone(&state.zone_id) {
        super::dates::zone_names::name(&state.zone_id, data, unix, style as isize)
    } else {
        state.zone_id.clone()
    };
    write_utf16(&text, result, capacity, status)
}

unsafe extern "C" fn ucal_get_canonical_time_zone_id(
    identifier: *const u16,
    length: i32,
    result: *mut u16,
    capacity: i32,
    is_system: *mut i8,
    status: *mut i32,
) -> i32 {
    if status_failed(status) {
        return 0;
    }
    let raw = read_utf16(identifier, length);
    let canonical = language_data::supplemental::zone_link_target(&raw)
        .map(ToString::to_string)
        .unwrap_or(raw);
    if !is_system.is_null() {
        *is_system = i8::from(zone_data::zone(&canonical).is_some());
    }
    write_utf16(&canonical, result, capacity, status)
}

unsafe extern "C" fn ucal_get_zone_for_windows_id(
    windows_id: *const u16,
    windows_len: i32,
    _region: *const c_char,
    result: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) {
        return 0;
    }
    let name = read_utf16(windows_id, windows_len);
    let mapped = WINDOWS_TO_IANA
        .iter()
        .find(|&&(windows, _)| windows.eq_ignore_ascii_case(&name))
        .map_or("UTC", |&(_, iana)| iana);
    write_utf16(mapped, result, capacity, status)
}

unsafe extern "C" fn ucal_get_windows_zone_id(
    identifier: *const u16,
    length: i32,
    result: *mut u16,
    capacity: i32,
    status: *mut i32,
) -> i32 {
    if status_failed(status) {
        return 0;
    }
    let name = read_utf16(identifier, length);
    let mapped = WINDOWS_TO_IANA
        .iter()
        .find(|&&(_, iana)| iana.eq_ignore_ascii_case(&name))
        .map_or("UTC", |&(windows, _)| windows);
    write_utf16(mapped, result, capacity, status)
}

unsafe extern "C" fn ucal_open_time_zones(status: *mut i32) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    make_enumeration(zone_data::names())
}

unsafe extern "C" fn ucal_open_time_zone_id_enumeration(
    _zone_type: i32,
    region: *const c_char,
    raw_offset: *const i32,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    let region_filter = (!region.is_null()).then(|| read_cstr(region, ""));
    let offset_filter = (!raw_offset.is_null()).then(|| *raw_offset / 1000);
    let unix = (now_millis() / MILLIS_PER_SECOND).floor() as i64;
    let list: Vec<String> = zone_data::names()
        .into_iter()
        .filter(|name| {
            if let Some(code) = region_filter.as_deref().filter(|code| !code.is_empty()) {
                if language_data::supplemental::zone_territory(name)
                    .is_none_or(|territory| !territory.eq_ignore_ascii_case(code))
                {
                    return false;
                }
            }
            if let Some(wanted) = offset_filter {
                if zone_data::zone(name).is_none_or(|data| data.standard_and_daylight(unix).0.offset as i32 != wanted) {
                    return false;
                }
            }
            true
        })
        .collect();
    make_enumeration(list)
}

/// Registers `ucal_*` time-zone functions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! bind {
        ($($name:literal => $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    bind!(
        "ucal_getDSTSavings" => ucal_get_daylight_savings,
        "ucal_setTimeZone" => ucal_set_time_zone,
        "ucal_getTimeZoneID" => ucal_get_time_zone_id,
        "ucal_getDefaultTimeZone" => ucal_get_default_time_zone,
        "ucal_setDefaultTimeZone" => ucal_set_default_time_zone,
        "ucal_getTimeZoneDisplayName" => ucal_get_time_zone_display_name,
        "ucal_getCanonicalTimeZoneID" => ucal_get_canonical_time_zone_id,
        "ucal_getTimeZoneIDForWindowsID" => ucal_get_zone_for_windows_id,
        "ucal_getWindowsTimeZoneID" => ucal_get_windows_zone_id,
        "ucal_openTimeZones" => ucal_open_time_zones,
        "ucal_openTimeZoneIDEnumeration" => ucal_open_time_zone_id_enumeration,
    );
}
