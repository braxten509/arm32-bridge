//! Additional CoreFoundation symbols, `CFUserNotification`, and calendar constants.
//!
//! Implements typed allocators, validated string format, bidi levels, ISO 8601 date formatter,
//! timer tolerance, `CFUserNotification`, and modern CoreFoundation constants.
//!
//! Used by `super::register`. Fills in the remaining public CoreFoundation C functions and
//! string constants so apps using modern CoreFoundation APIs link and behave as documented.
//!
//! Uses `super::{base_allocator, run_loop_sources, CFRange}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, object,
//! properties, type_ids}`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: constant tables, user-notification state, `register`, allocator/string/
//! attributed/bundle/date/timer/URL C functions, and `CFUserNotification*` C functions.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::{run_loop_sources, CFRange};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::{leak, Registry};

const INSTANCE_SIZE: usize = 8;
const CANCEL_RESPONSE_FLAG: usize = 3;

const EXTRA_CONSTANTS: &[(&str, &str)] = &[
    ("kCFBanglaCalendar", "bangla"),
    ("kCFDangiCalendar", "dangi"),
    ("kCFGujaratiCalendar", "gujarati"),
    ("kCFKannadaCalendar", "kannada"),
    ("kCFMalayalamCalendar", "malayalam"),
    ("kCFMarathiCalendar", "marathi"),
    ("kCFOdiaCalendar", "odia"),
    ("kCFTamilCalendar", "tamil"),
    ("kCFTeluguCalendar", "telugu"),
    ("kCFVietnameseCalendar", "vietnamese"),
    ("kCFVikramCalendar", "vikram"),
    (
        "kCFURLUbiquitousItemIsSyncPausedKey",
        "NSURLUbiquitousItemIsSyncPausedKey",
    ),
    (
        "kCFURLUbiquitousItemSupportedSyncControlsKey",
        "NSURLUbiquitousItemSupportedSyncControlsKey",
    ),
    (
        "kCFUserNotificationAlertAccessibilityIdentifierKey",
        "AlertAccessibilityIdentifier",
    ),
    (
        "kCFUserNotificationAlternateButtonAccessibilityIdentifierKey",
        "AlternateButtonAccessibilityIdentifier",
    ),
    (
        "kCFUserNotificationDefaultButtonAccessibilityIdentifierKey",
        "DefaultButtonAccessibilityIdentifier",
    ),
    (
        "kCFUserNotificationOtherButtonAccessibilityIdentifierKey",
        "OtherButtonAccessibilityIdentifier",
    ),
];

struct UserNotificationState {
    flags: usize,
    dictionary: Id,
    canceled: bool,
    response_dictionary: Id,
}

static NOTIFICATION_CLASS: OnceLock<Class> = OnceLock::new();
static NOTIFICATION_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn notifications() -> &'static Mutex<HashMap<Id, UserNotificationState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, UserNotificationState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

crate::apple_system::libc::variadic!(cf_string_validated_format, 5, cf_string_validated_format_impl);

/// Registers the additional CoreFoundation symbols and `CFUserNotification` functions.
pub(super) fn register(registry: &mut Registry) {
    for &(name, value) in EXTRA_CONSTANTS {
        registry.data(name, leak(string::make(value)));
    }

    let notification_class = object::define_class("__CFUserNotification", "NSObject", INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(notification_class);
    NOTIFICATION_CLASS.set(notification_class).ok();
    NOTIFICATION_TYPE_ID.set(type_id).ok();

    registry.function("CFAllocatorAllocateBytes", cf_allocator_allocate_bytes as usize);
    registry.function("CFAllocatorAllocateTyped", cf_allocator_allocate_typed as usize);
    registry.function("CFAllocatorCreateWithZone", cf_allocator_create_with_zone as usize);
    registry.function("CFAllocatorReallocateBytes", cf_allocator_reallocate_bytes as usize);
    registry.function("CFAllocatorReallocateTyped", cf_allocator_reallocate_typed as usize);
    registry.function(
        "CFAttributedStringGetBidiLevelsAndResolvedDirections",
        cf_attributed_bidi_levels as usize,
    );
    registry.function(
        "CFAttributedStringGetStatisticalWritingDirections",
        cf_attributed_statistical_directions as usize,
    );
    registry.function(
        "CFBundleCopyLocalizedStringForLocalizations",
        cf_bundle_copy_localized_for_localizations as usize,
    );
    registry.function(
        "CFDateFormatterCreateISO8601Formatter",
        cf_date_formatter_create_iso8601 as usize,
    );
    registry.function(
        "CFStringCreateStringWithValidatedFormat",
        cf_string_validated_format as usize,
    );
    registry.function(
        "CFStringCreateStringWithValidatedFormatAndArguments",
        cf_string_validated_format_arguments as usize,
    );
    registry.function("CFURLIsFileReferenceURL", cf_url_is_file_reference as usize);

    registry.function("CFUserNotificationGetTypeID", cf_user_notification_type_id as usize);
    registry.function("CFUserNotificationCreate", cf_user_notification_create as usize);
    registry.function(
        "CFUserNotificationReceiveResponse",
        cf_user_notification_receive_response as usize,
    );
    registry.function(
        "CFUserNotificationGetResponseValue",
        cf_user_notification_get_response_value as usize,
    );
    registry.function(
        "CFUserNotificationGetResponseDictionary",
        cf_user_notification_get_response_dictionary as usize,
    );
    registry.function("CFUserNotificationUpdate", cf_user_notification_update as usize);
    registry.function("CFUserNotificationCancel", cf_user_notification_cancel as usize);
    registry.function(
        "CFUserNotificationCreateRunLoopSource",
        cf_user_notification_create_run_loop_source as usize,
    );
    registry.function(
        "CFUserNotificationDisplayNotice",
        cf_user_notification_display_notice as usize,
    );
    registry.function(
        "CFUserNotificationDisplayAlert",
        cf_user_notification_display_alert as usize,
    );
}

// ----- Allocators -----

extern "C" fn cf_allocator_allocate_bytes(_allocator: Id, size: isize, _descriptor: usize) -> *mut u8 {
    if size <= 0 {
        return std::ptr::null_mut();
    }
    unsafe { libc::malloc(size as usize) as *mut u8 }
}

extern "C" fn cf_allocator_allocate_typed(allocator: Id, size: isize, descriptor: usize) -> *mut u8 {
    cf_allocator_allocate_bytes(allocator, size, descriptor)
}

extern "C" fn cf_allocator_reallocate_bytes(
    _allocator: Id,
    pointer: *mut u8,
    new_size: isize,
    _descriptor: usize,
) -> *mut u8 {
    if new_size <= 0 {
        if !pointer.is_null() {
            unsafe { libc::free(pointer as *mut libc::c_void) };
        }
        return std::ptr::null_mut();
    }
    unsafe { libc::realloc(pointer as *mut libc::c_void, new_size as usize) as *mut u8 }
}

extern "C" fn cf_allocator_reallocate_typed(
    allocator: Id,
    pointer: *mut u8,
    new_size: isize,
    descriptor: usize,
) -> *mut u8 {
    cf_allocator_reallocate_bytes(allocator, pointer, new_size, descriptor)
}

extern "C" fn cf_allocator_create_with_zone(_allocator: Id, _zone: usize) -> Id {
    super::ALLOCATORS
        .get()
        .map_or(0, |builtins| counted::retain(builtins[1]))
}

// ----- Attributed String Bidi -----

fn is_rtl_code_point(code: u32) -> bool {
    matches!(
        code,
        0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF
    )
}

extern "C" fn cf_attributed_bidi_levels(
    attributed: Id,
    range: CFRange,
    base_direction: i8,
    levels_out: *mut u8,
    directions_out: *mut i8,
) -> bool {
    if attributed == 0 || range.location < 0 || range.length < 0 {
        return false;
    }
    let raw_string = runtime::send(attributed, "string", &[]);
    let units: Vec<u16> = string::get(raw_string).encode_utf16().collect();
    let start = (range.location as usize).min(units.len());
    let length = (range.length as usize).min(units.len().saturating_sub(start));
    let base_rtl = base_direction == 1;
    let base_level = u8::from(base_rtl);
    for offset in 0..length {
        let code = units[start + offset] as u32;
        let rtl = is_rtl_code_point(code);
        let level = if rtl { 1 } else { base_level };
        let resolved = if level % 2 == 1 { 1i8 } else { 0i8 };
        if !levels_out.is_null() {
            unsafe { *levels_out.add(offset) = level };
        }
        if !directions_out.is_null() {
            unsafe { *directions_out.add(offset) = resolved };
        }
    }
    true
}

extern "C" fn cf_attributed_statistical_directions(
    attributed: Id,
    range: CFRange,
    base_direction: i8,
    levels_out: *mut u8,
    directions_out: *mut i8,
) -> bool {
    cf_attributed_bidi_levels(attributed, range, base_direction, levels_out, directions_out)
}

// ----- Bundle, ISO8601, Timer Tolerance, Validated String, File Reference URL -----

extern "C" fn cf_bundle_copy_localized_for_localizations(
    bundle: Id,
    key: Id,
    value: Id,
    table: Id,
    localizations: Id,
) -> Id {
    if bundle == 0 {
        return if value != 0 {
            counted::retain(value)
        } else {
            counted::retain(key)
        };
    }
    let result = runtime::send(
        bundle,
        "localizedStringForKey:value:table:localizations:",
        &[key, value, table, localizations],
    );
    counted::retain(result)
}

extern "C" fn cf_date_formatter_create_iso8601(_allocator: Id, options: usize) -> Id {
    let class = runtime::class_named("NSISO8601DateFormatter");
    if class == 0 {
        return 0;
    }
    let formatter = runtime::send(runtime::alloc_instance(class), "init", &[]);
    if options != 0 {
        runtime::send(formatter, "setFormatOptions:", &[options]);
    }
    formatter
}

#[no_mangle]
extern "C" fn cf_string_validated_format_impl(
    _allocator: Id,
    format_options: Id,
    valid_specifiers: Id,
    format_string: Id,
    error_out: *mut Id,
    arguments: *const u64,
) -> Id {
    let Some(text) = string::validated_format::validate_and_format(
        format_string,
        valid_specifiers,
        format_options,
        arguments,
        error_out,
    ) else {
        return 0;
    };
    string::make(&text)
}

extern "C" fn cf_string_validated_format_arguments(
    allocator: Id,
    format_options: Id,
    valid_specifiers: Id,
    format_string: Id,
    arguments: *const u64,
    error_out: *mut Id,
) -> Id {
    cf_string_validated_format_impl(
        allocator,
        format_options,
        valid_specifiers,
        format_string,
        error_out,
        arguments,
    )
}

extern "C" fn cf_url_is_file_reference(url: Id) -> bool {
    if url == 0 {
        return false;
    }
    runtime::send(url, "isFileReferenceURL", &[]) & 0xFF != 0
}

// ----- CFUserNotification -----

fn clean_up_notification(object: Id) {
    let removed = notifications()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(state) = removed {
        counted::release(state.dictionary);
        counted::release(state.response_dictionary);
    }
    runtime::object_finished(object);
}

extern "C" fn cf_user_notification_type_id() -> usize {
    NOTIFICATION_TYPE_ID.get().copied().unwrap_or(0)
}

extern "C" fn cf_user_notification_create(
    _allocator: Id,
    _timeout: f64,
    flags: usize,
    error_out: *mut i32,
    dictionary: Id,
) -> Id {
    let Some(&class) = NOTIFICATION_CLASS.get() else {
        return 0;
    };
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
    let object = runtime::alloc_instance(class);
    counted::track(object, clean_up_notification);
    counted::keep(dictionary);
    let response_dictionary = collections::dictionary_from(&[]);
    counted::keep(response_dictionary);
    notifications()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object,
            UserNotificationState {
                flags,
                dictionary,
                canceled: false,
                response_dictionary,
            },
        );
    object
}

extern "C" fn cf_user_notification_receive_response(
    notification: Id,
    _timeout: f64,
    response_flags: *mut usize,
) -> i32 {
    let exists = notifications()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(&notification);
    if !exists {
        return -1;
    }
    if !response_flags.is_null() {
        unsafe { *response_flags = CANCEL_RESPONSE_FLAG };
    }
    0
}

extern "C" fn cf_user_notification_get_response_value(notification: Id, key: Id, index: isize) -> Id {
    let dict = cf_user_notification_get_response_dictionary(notification);
    if dict == 0 || key == 0 {
        return 0;
    }
    let value = runtime::send(dict, "objectForKey:", &[key]);
    if value == 0 {
        return 0;
    }
    if runtime::is_kind_of(value, runtime::class_named("NSArray")) {
        if index < 0 {
            return 0;
        }
        let count = runtime::send(value, "count", &[]);
        if (index as usize) < count {
            return runtime::send(value, "objectAtIndex:", &[index as usize]);
        }
        return 0;
    }
    if index == 0 {
        value
    } else {
        0
    }
}

extern "C" fn cf_user_notification_get_response_dictionary(notification: Id) -> Id {
    notifications()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&notification)
        .map_or(0, |state| state.response_dictionary)
}

extern "C" fn cf_user_notification_update(notification: Id, _timeout: f64, flags: usize, dictionary: Id) -> i32 {
    let mut table = notifications().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&notification) else {
        return -1;
    };
    state.flags = flags;
    counted::keep(dictionary);
    let previous = std::mem::replace(&mut state.dictionary, dictionary);
    counted::release(previous);
    0
}

extern "C" fn cf_user_notification_cancel(notification: Id) -> i32 {
    let mut table = notifications().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&notification) else {
        return -1;
    };
    state.canceled = true;
    0
}

extern "C" fn cf_user_notification_create_run_loop_source(
    _allocator: Id,
    notification: Id,
    _callout: usize,
    order: isize,
) -> Id {
    if notification == 0 {
        return 0;
    }
    run_loop_sources::create_simple_source(order, notification, None)
}

extern "C" fn cf_user_notification_display_notice(
    _timeout: f64,
    _flags: usize,
    _icon_url: Id,
    _sound_url: Id,
    _localization_url: Id,
    _alert_header: Id,
    _alert_message: Id,
    _default_button_title: Id,
) -> i32 {
    0
}

extern "C" fn cf_user_notification_display_alert(
    _timeout: f64,
    _flags: usize,
    _icon_url: Id,
    _sound_url: Id,
    _localization_url: Id,
    _alert_header: Id,
    _alert_message: Id,
    _default_button_title: Id,
    _alternate_button_title: Id,
    _other_button_title: Id,
    response_flags: *mut usize,
) -> i32 {
    if !response_flags.is_null() {
        unsafe { *response_flags = CANCEL_RESPONSE_FLAG };
    }
    0
}
