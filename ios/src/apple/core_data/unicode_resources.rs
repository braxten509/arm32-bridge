//! Pure-Rust ICU `ures_*` resource bundles and hybrid `uenum_*` enumerations for `libicucore`.
//!
//! Used by `super::unicode`, `super::unicode_calendar`, and `super::unicode_plurals` so iOS
//! runtimes can enumerate time zones, calendars, and plural keywords and query CLDR resource
//! bundles on both PC and Android. Uses `super::language_data` and `super::unicode_calendar`.
//!
//! Main parts, in order: hybrid `uenum_*` bridge (`make_enumeration` + host forwarding),
//! CLDR-backed `ures_*` resource bundle state and C entry points, and `register`.

use std::collections::HashSet;
use std::ffi::{c_char, c_void, CString};
use std::ptr;
use std::sync::{Mutex, OnceLock};

use super::language_data;
use super::unicode::HostIcu;
use super::unicode_calendar::{
    read_cstr, set_status, status_failed, ICU_INDEX_OUT_OF_BOUNDS_ERROR, ICU_MISSING_RESOURCE_ERROR,
};
use crate::loader::symbols::Registry;

const RESOURCE_STRING: i32 = 0;
const RESOURCE_TABLE: i32 = 2;
const RESOURCE_ARRAY: i32 = 8;

struct RustEnumeration {
    utf8_items: Vec<CString>,
    utf16_items: Vec<Vec<u16>>,
    index: usize,
}

static RUST_ENUMS: Mutex<Option<HashSet<usize>>> = Mutex::new(None);

type HostEnumClose = unsafe extern "C" fn(*mut c_void);
type HostEnumCount = unsafe extern "C" fn(*mut c_void, *mut i32) -> i32;
type HostEnumNext = unsafe extern "C" fn(*mut c_void, *mut i32, *mut i32) -> *const c_char;
type HostEnumUnext = unsafe extern "C" fn(*mut c_void, *mut i32, *mut i32) -> *const u16;
type HostEnumReset = unsafe extern "C" fn(*mut c_void, *mut i32);

struct HostEnumCalls {
    close: HostEnumClose,
    count: HostEnumCount,
    next: HostEnumNext,
    unext: HostEnumUnext,
    reset: HostEnumReset,
}

static HOST_ENUMS: OnceLock<HostEnumCalls> = OnceLock::new();

/// Allocates a Rust-backed `UEnumeration*` containing `items`.
pub(super) fn make_enumeration(items: Vec<String>) -> *mut c_void {
    let utf8_items: Vec<CString> = items
        .iter()
        .map(|item| CString::new(item.as_str()).unwrap_or_else(|_| CString::new("").unwrap()))
        .collect();
    let utf16_items: Vec<Vec<u16>> = items
        .iter()
        .map(|item| item.encode_utf16().chain(std::iter::once(0)).collect())
        .collect();
    let pointer = Box::into_raw(Box::new(RustEnumeration {
        utf8_items,
        utf16_items,
        index: 0,
    })) as usize;
    RUST_ENUMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(pointer);
    pointer as *mut c_void
}

fn is_rust_enum(pointer: *mut c_void) -> bool {
    if pointer.is_null() {
        return false;
    }
    RUST_ENUMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|set| set.contains(&(pointer as usize)))
}

unsafe extern "C" fn uenum_close_bridge(enumeration: *mut c_void) {
    if enumeration.is_null() {
        return;
    }
    let removed = RUST_ENUMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|set| set.remove(&(enumeration as usize)));
    if removed {
        drop(Box::from_raw(enumeration as *mut RustEnumeration));
    } else if let Some(host) = HOST_ENUMS.get() {
        (host.close)(enumeration);
    }
}

unsafe extern "C" fn uenum_count_bridge(enumeration: *mut c_void, status: *mut i32) -> i32 {
    if status_failed(status) || enumeration.is_null() {
        return 0;
    }
    if is_rust_enum(enumeration) {
        return (*(enumeration as *const RustEnumeration)).utf8_items.len() as i32;
    }
    HOST_ENUMS.get().map_or(0, |host| (host.count)(enumeration, status))
}

unsafe extern "C" fn uenum_next_bridge(
    enumeration: *mut c_void,
    result_length: *mut i32,
    status: *mut i32,
) -> *const c_char {
    if status_failed(status) || enumeration.is_null() {
        return ptr::null();
    }
    if is_rust_enum(enumeration) {
        let state = &mut *(enumeration as *mut RustEnumeration);
        if state.index >= state.utf8_items.len() {
            if !result_length.is_null() {
                *result_length = 0;
            }
            return ptr::null();
        }
        let item = &state.utf8_items[state.index];
        state.index += 1;
        if !result_length.is_null() {
            *result_length = item.as_bytes().len() as i32;
        }
        return item.as_ptr();
    }
    HOST_ENUMS
        .get()
        .map_or(ptr::null(), |host| (host.next)(enumeration, result_length, status))
}

unsafe extern "C" fn uenum_unext_bridge(
    enumeration: *mut c_void,
    result_length: *mut i32,
    status: *mut i32,
) -> *const u16 {
    if status_failed(status) || enumeration.is_null() {
        return ptr::null();
    }
    if is_rust_enum(enumeration) {
        let state = &mut *(enumeration as *mut RustEnumeration);
        if state.index >= state.utf16_items.len() {
            if !result_length.is_null() {
                *result_length = 0;
            }
            return ptr::null();
        }
        let item = &state.utf16_items[state.index];
        state.index += 1;
        if !result_length.is_null() {
            *result_length = item.len().saturating_sub(1) as i32;
        }
        return item.as_ptr();
    }
    HOST_ENUMS
        .get()
        .map_or(ptr::null(), |host| (host.unext)(enumeration, result_length, status))
}

unsafe extern "C" fn uenum_reset_bridge(enumeration: *mut c_void, status: *mut i32) {
    if status_failed(status) || enumeration.is_null() {
        return;
    }
    if is_rust_enum(enumeration) {
        (*(enumeration as *mut RustEnumeration)).index = 0;
    } else if let Some(host) = HOST_ENUMS.get() {
        (host.reset)(enumeration, status);
    }
}

// ----- UResourceBundle (`ures_*`, CLDR-backed) -----

#[derive(Clone)]
enum ResourceValue {
    String(Vec<u16>),
    Array(Vec<ResourceValue>),
    Table(Vec<(String, ResourceValue)>),
}

struct ResourceBundle {
    locale: CString,
    key: Option<CString>,
    value: ResourceValue,
}

impl ResourceBundle {
    fn from_value(locale: &str, key: Option<&str>, value: ResourceValue) -> *mut c_void {
        Box::into_raw(Box::new(ResourceBundle {
            locale: CString::new(locale).unwrap_or_else(|_| CString::new("en_US").unwrap()),
            key: key.and_then(|name| CString::new(name).ok()),
            value,
        })) as *mut c_void
    }
}

fn utf16_nul(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn root_bundle_value(locale_id: &str) -> ResourceValue {
    let calendar_name = language_data::supplemental::preferred_calendar_for_locale(locale_id);
    let dates = language_data::dates::calendar_date_data(locale_id, &calendar_name);
    let numbers = language_data::numbers::number_locale_data(locale_id);
    let patterns = ResourceValue::Array(
        dates
            .time_formats
            .iter()
            .chain(dates.date_formats.iter())
            .chain(dates.date_time_formats.iter())
            .map(|text| ResourceValue::String(utf16_nul(text)))
            .collect(),
    );
    let calendar_table = ResourceValue::Table(vec![("DateTimePatterns".to_string(), patterns)]);
    let number_elements = ResourceValue::Table(vec![(
        "latn".to_string(),
        ResourceValue::Table(vec![(
            "symbols".to_string(),
            ResourceValue::Table(vec![
                (
                    "decimal".to_string(),
                    ResourceValue::String(utf16_nul(&numbers.decimal)),
                ),
                ("group".to_string(), ResourceValue::String(utf16_nul(&numbers.group))),
                (
                    "percentSign".to_string(),
                    ResourceValue::String(utf16_nul(&numbers.percent_sign)),
                ),
                (
                    "minusSign".to_string(),
                    ResourceValue::String(utf16_nul(&numbers.minus_sign)),
                ),
                (
                    "plusSign".to_string(),
                    ResourceValue::String(utf16_nul(&numbers.plus_sign)),
                ),
                (
                    "exponential".to_string(),
                    ResourceValue::String(utf16_nul(&numbers.exponential)),
                ),
                (
                    "infinity".to_string(),
                    ResourceValue::String(utf16_nul(&numbers.infinity)),
                ),
                (
                    "nan".to_string(),
                    ResourceValue::String(utf16_nul(&numbers.not_a_number)),
                ),
            ]),
        )]),
    )]);
    ResourceValue::Table(vec![
        (
            "calendar".to_string(),
            ResourceValue::Table(vec![
                ("default".to_string(), ResourceValue::String(utf16_nul(&calendar_name))),
                (calendar_name, calendar_table.clone()),
                ("gregorian".to_string(), calendar_table),
            ]),
        ),
        ("NumberElements".to_string(), number_elements),
    ])
}

unsafe extern "C" fn ures_open(_package: *const c_char, locale: *const c_char, status: *mut i32) -> *mut c_void {
    if status_failed(status) {
        return ptr::null_mut();
    }
    let locale_id = read_cstr(locale, "en_US");
    ResourceBundle::from_value(&locale_id, None, root_bundle_value(&locale_id))
}

unsafe extern "C" fn ures_close(bundle: *mut c_void) {
    if !bundle.is_null() {
        drop(Box::from_raw(bundle as *mut ResourceBundle));
    }
}

unsafe extern "C" fn ures_get_by_key(
    bundle: *const c_void,
    key: *const c_char,
    fill_in: *mut c_void,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) || bundle.is_null() || key.is_null() {
        return ptr::null_mut();
    }
    let wanted = read_cstr(key, "");
    let parent = &*(bundle as *const ResourceBundle);
    let found = match &parent.value {
        ResourceValue::Table(entries) => entries
            .iter()
            .find(|(name, _)| name == &wanted)
            .map(|(_, val)| val.clone()),
        _ => None,
    };
    let Some(value) = found else {
        set_status(status, ICU_MISSING_RESOURCE_ERROR);
        return ptr::null_mut();
    };
    if !fill_in.is_null() {
        let target = &mut *(fill_in as *mut ResourceBundle);
        target.locale = parent.locale.clone();
        target.key = CString::new(wanted).ok();
        target.value = value;
        return fill_in;
    }
    ResourceBundle::from_value(parent.locale.to_str().unwrap_or("en_US"), Some(&wanted), value)
}

unsafe extern "C" fn ures_get_by_index(
    bundle: *const c_void,
    index: i32,
    fill_in: *mut c_void,
    status: *mut i32,
) -> *mut c_void {
    if status_failed(status) || bundle.is_null() || index < 0 {
        set_status(status, ICU_INDEX_OUT_OF_BOUNDS_ERROR);
        return ptr::null_mut();
    }
    let parent = &*(bundle as *const ResourceBundle);
    let position = index as usize;
    let found: Option<(Option<String>, ResourceValue)> = match &parent.value {
        ResourceValue::Array(items) => items.get(position).cloned().map(|val| (None, val)),
        ResourceValue::Table(entries) => entries.get(position).cloned().map(|(name, val)| (Some(name), val)),
        _ => None,
    };
    let Some((key, value)) = found else {
        set_status(status, ICU_INDEX_OUT_OF_BOUNDS_ERROR);
        return ptr::null_mut();
    };
    if !fill_in.is_null() {
        let target = &mut *(fill_in as *mut ResourceBundle);
        target.locale = parent.locale.clone();
        target.key = key.and_then(|name| CString::new(name).ok());
        target.value = value;
        return fill_in;
    }
    ResourceBundle::from_value(parent.locale.to_str().unwrap_or("en_US"), key.as_deref(), value)
}

unsafe extern "C" fn ures_get_string(bundle: *const c_void, length: *mut i32, status: *mut i32) -> *const u16 {
    if status_failed(status) || bundle.is_null() {
        return ptr::null();
    }
    match &(*(bundle as *const ResourceBundle)).value {
        ResourceValue::String(units) => {
            if !length.is_null() {
                *length = units.len().saturating_sub(1) as i32;
            }
            units.as_ptr()
        }
        _ => {
            set_status(status, ICU_MISSING_RESOURCE_ERROR);
            ptr::null()
        }
    }
}

unsafe extern "C" fn ures_get_string_by_key(
    bundle: *const c_void,
    key: *const c_char,
    length: *mut i32,
    status: *mut i32,
) -> *const u16 {
    if status_failed(status) || bundle.is_null() || key.is_null() {
        return ptr::null();
    }
    let wanted = read_cstr(key, "");
    if let ResourceValue::Table(entries) = &(*(bundle as *const ResourceBundle)).value {
        if let Some((_, ResourceValue::String(units))) = entries.iter().find(|(name, _)| name == &wanted) {
            if !length.is_null() {
                *length = units.len().saturating_sub(1) as i32;
            }
            return units.as_ptr();
        }
    }
    set_status(status, ICU_MISSING_RESOURCE_ERROR);
    ptr::null()
}

unsafe extern "C" fn ures_get_string_by_index(
    bundle: *const c_void,
    index: i32,
    length: *mut i32,
    status: *mut i32,
) -> *const u16 {
    if status_failed(status) || bundle.is_null() || index < 0 {
        return ptr::null();
    }
    if let ResourceValue::Array(items) = &(*(bundle as *const ResourceBundle)).value {
        if let Some(ResourceValue::String(units)) = items.get(index as usize) {
            if !length.is_null() {
                *length = units.len().saturating_sub(1) as i32;
            }
            return units.as_ptr();
        }
    }
    set_status(status, ICU_INDEX_OUT_OF_BOUNDS_ERROR);
    ptr::null()
}

unsafe extern "C" fn ures_get_int(_bundle: *const c_void, status: *mut i32) -> i32 {
    if !status_failed(status) {
        set_status(status, ICU_MISSING_RESOURCE_ERROR);
    }
    0
}

unsafe extern "C" fn ures_get_size(bundle: *const c_void) -> i32 {
    if bundle.is_null() {
        return 0;
    }
    match &(*(bundle as *const ResourceBundle)).value {
        ResourceValue::Array(items) => items.len() as i32,
        ResourceValue::Table(entries) => entries.len() as i32,
        ResourceValue::String(_) => 1,
    }
}

unsafe extern "C" fn ures_get_type(bundle: *const c_void) -> i32 {
    if bundle.is_null() {
        return -1;
    }
    match &(*(bundle as *const ResourceBundle)).value {
        ResourceValue::String(_) => RESOURCE_STRING,
        ResourceValue::Array(_) => RESOURCE_ARRAY,
        ResourceValue::Table(_) => RESOURCE_TABLE,
    }
}

unsafe extern "C" fn ures_get_key(bundle: *const c_void) -> *const c_char {
    if bundle.is_null() {
        return ptr::null();
    }
    (*(bundle as *const ResourceBundle))
        .key
        .as_ref()
        .map_or(ptr::null(), |name| name.as_ptr())
}

unsafe extern "C" fn ures_get_locale_by_type(bundle: *const c_void, _kind: i32, status: *mut i32) -> *const c_char {
    if status_failed(status) || bundle.is_null() {
        return ptr::null();
    }
    (*(bundle as *const ResourceBundle)).locale.as_ptr()
}

/// Registers the hybrid `uenum_*` bridge and `ures_*` resource bundle functions.
pub(super) fn register(registry: &mut Registry, host: Option<&HostIcu>) {
    if let Some(host) = host {
        if let (Some(close), Some(count), Some(next), Some(unext), Some(reset)) = (
            host.address("uenum_close"),
            host.address("uenum_count"),
            host.address("uenum_next"),
            host.address("uenum_unext"),
            host.address("uenum_reset"),
        ) {
            let _ = HOST_ENUMS.set(unsafe {
                HostEnumCalls {
                    close: std::mem::transmute::<usize, HostEnumClose>(close),
                    count: std::mem::transmute::<usize, HostEnumCount>(count),
                    next: std::mem::transmute::<usize, HostEnumNext>(next),
                    unext: std::mem::transmute::<usize, HostEnumUnext>(unext),
                    reset: std::mem::transmute::<usize, HostEnumReset>(reset),
                }
            });
        }
    }
    macro_rules! bind {
        ($($name:literal => $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    bind!(
        "uenum_close" => uenum_close_bridge,
        "uenum_count" => uenum_count_bridge,
        "uenum_next" => uenum_next_bridge,
        "uenum_unext" => uenum_unext_bridge,
        "uenum_reset" => uenum_reset_bridge,
        "ures_open" => ures_open,
        "ures_openDirect" => ures_open,
        "ures_close" => ures_close,
        "ures_getByKey" => ures_get_by_key,
        "ures_getByIndex" => ures_get_by_index,
        "ures_getString" => ures_get_string,
        "ures_getStringByKey" => ures_get_string_by_key,
        "ures_getStringByIndex" => ures_get_string_by_index,
        "ures_getInt" => ures_get_int,
        "ures_getSize" => ures_get_size,
        "ures_getType" => ures_get_type,
        "ures_getKey" => ures_get_key,
        "ures_getLocaleByType" => ures_get_locale_by_type,
    );
}
