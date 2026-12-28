//! CoreFoundation `CFPropertyList` serialization/parsing and `CFNotificationCenter` dispatch.
//!
//! Used by `super::register` at startup to expose all 9 `CFPropertyList*` functions (data and
//! stream XML/binary codecs) and all 9 `CFNotificationCenter*` functions.
//!
//! Uses `super::write_streams` / `super::read_streams`,
//! `crate::apple::core_data::{data, plist, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: plist constants and notification-center state, `register`,
//! `CFPropertyList*` entry points, and `CFNotificationCenter*` entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::read_streams::read_all_from_stream;
use super::write_streams::write_all_to_stream;
use crate::apple::core_data::{data, plist, run_loop, string};
use crate::apple::services::extras;
use crate::apple::shared::{object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::darwin_notices;
use crate::loader::symbols::Registry;

const CENTER_INSTANCE_SIZE: usize = 8;
const PLIST_FORMAT_OPENSTEP: isize = 1;
const PLIST_FORMAT_XML: isize = 100;
const PLIST_FORMAT_BINARY: isize = 200;
const PLIST_MUTABILITY_NONE: usize = 0;
const PLIST_ERROR_WRITE: isize = 3851;

type NotificationCallback = extern "C" fn(Id, usize, Id, usize, Id);

#[derive(Clone)]
struct ObserverEntry {
    observer: usize,
    callback: NotificationCallback,
    name: Option<String>,
    object: usize,
}

static CENTER_CLASS: OnceLock<Class> = OnceLock::new();
static CENTER_TYPE_ID: OnceLock<usize> = OnceLock::new();
static LOCAL_CENTER: OnceLock<Id> = OnceLock::new();
static DARWIN_CENTER: OnceLock<Id> = OnceLock::new();
static DISTRIBUTED_CENTER: OnceLock<Id> = OnceLock::new();

fn notification_observers() -> &'static Mutex<HashMap<Id, Vec<ObserverEntry>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, Vec<ObserverEntry>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all 9 `CFPropertyList*` and all 9 `CFNotificationCenter*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let center_class = object::define_class("__CFNotificationCenter", "NSObject", CENTER_INSTANCE_SIZE);
    let center_type_id = type_ids::register(center_class);
    CENTER_CLASS.set(center_class).ok();
    CENTER_TYPE_ID.set(center_type_id).ok();

    registry.function("CFPropertyListCreateData", cf_property_list_create_data as usize);
    registry.function(
        "CFPropertyListCreateDeepCopy",
        cf_property_list_create_deep_copy as usize,
    );
    registry.function(
        "CFPropertyListCreateFromStream",
        cf_property_list_create_from_stream as usize,
    );
    registry.function(
        "CFPropertyListCreateWithData",
        cf_property_list_create_with_data as usize,
    );
    registry.function(
        "CFPropertyListCreateWithStream",
        cf_property_list_create_with_stream as usize,
    );
    registry.function("CFPropertyListCreateXMLData", cf_property_list_create_xml_data as usize);
    registry.function("CFPropertyListIsValid", cf_property_list_is_valid as usize);
    registry.function("CFPropertyListWrite", cf_property_list_write as usize);
    registry.function("CFPropertyListWriteToStream", cf_property_list_write_to_stream as usize);

    registry.function(
        "CFNotificationCenterAddObserver",
        cf_notification_center_add_observer as usize,
    );
    registry.function(
        "CFNotificationCenterGetDarwinNotifyCenter",
        cf_notification_center_get_darwin as usize,
    );
    registry.function(
        "CFNotificationCenterGetDistributedCenter",
        cf_notification_center_get_distributed as usize,
    );
    registry.function(
        "CFNotificationCenterGetLocalCenter",
        cf_notification_center_get_local as usize,
    );
    registry.function(
        "CFNotificationCenterGetTypeID",
        cf_notification_center_get_type_id as usize,
    );
    registry.function(
        "CFNotificationCenterPostNotification",
        cf_notification_center_post as usize,
    );
    registry.function(
        "CFNotificationCenterPostNotificationWithOptions",
        cf_notification_center_post_with_options as usize,
    );
    registry.function(
        "CFNotificationCenterRemoveEveryObserver",
        cf_notification_center_remove_every_observer as usize,
    );
    registry.function(
        "CFNotificationCenterRemoveObserver",
        cf_notification_center_remove_observer as usize,
    );
}

extern "C" fn cf_property_list_create_data(
    _allocator: usize,
    property_list: Id,
    format: isize,
    _options: usize,
    error_out: *mut Id,
) -> Id {
    match plist::bytes_to_save(property_list, format as usize) {
        Ok(bytes) => data::make(&bytes),
        Err(refusal) => {
            refusal.report(error_out);
            0
        }
    }
}

extern "C" fn cf_property_list_create_xml_data(_allocator: usize, property_list: Id) -> Id {
    cf_property_list_create_data(0, property_list, PLIST_FORMAT_XML, 0, std::ptr::null_mut())
}

extern "C" fn cf_property_list_create_deep_copy(_allocator: usize, property_list: Id, mutability: usize) -> Id {
    let Some(value) = plist::from_object(property_list) else {
        return 0;
    };
    if mutability == PLIST_MUTABILITY_NONE {
        plist::to_immutable_object(&value)
    } else {
        plist::to_object(&value)
    }
}

extern "C" fn cf_property_list_create_with_data(
    _allocator: usize,
    payload: Id,
    options: usize,
    format_out: *mut isize,
    error_out: *mut Id,
) -> Id {
    let bytes = data::bytes(payload);
    match plist::value_read(&bytes) {
        Ok((value, format)) => {
            if !format_out.is_null() {
                unsafe { *format_out = format as isize };
            }
            if options == PLIST_MUTABILITY_NONE {
                plist::to_immutable_object(&value)
            } else {
                plist::to_object(&value)
            }
        }
        Err(refusal) => {
            refusal.report(error_out);
            0
        }
    }
}

extern "C" fn cf_property_list_create_with_stream(
    _allocator: usize,
    stream: Id,
    stream_length: isize,
    options: usize,
    format_out: *mut isize,
    error_out: *mut Id,
) -> Id {
    let limit = (stream_length > 0).then_some(stream_length as usize);
    let bytes = read_all_from_stream(stream, limit);
    let payload = data::make(&bytes);
    cf_property_list_create_with_data(0, payload, options, format_out, error_out)
}

extern "C" fn cf_property_list_create_from_stream(
    allocator: usize,
    stream: Id,
    stream_length: isize,
    mutability: usize,
    format_out: *mut isize,
    error_string_out: *mut Id,
) -> Id {
    let mut error = 0usize;
    let result =
        cf_property_list_create_with_stream(allocator, stream, stream_length, mutability, format_out, &mut error);
    if result == 0 && !error_string_out.is_null() {
        unsafe { *error_string_out = string::make("Invalid property list stream") };
    }
    result
}

extern "C" fn cf_property_list_is_valid(property_list: Id, format: isize) -> bool {
    matches!(format, PLIST_FORMAT_OPENSTEP | PLIST_FORMAT_XML | PLIST_FORMAT_BINARY)
        && plist::from_object(property_list).is_some()
}

extern "C" fn cf_property_list_write(
    property_list: Id,
    stream: Id,
    format: isize,
    _options: usize,
    error_out: *mut Id,
) -> isize {
    let bytes = match plist::bytes_to_save(property_list, format as usize) {
        Ok(bytes) => bytes,
        Err(refusal) => {
            refusal.report(error_out);
            return 0;
        }
    };
    let written = write_all_to_stream(stream, &bytes);
    if written <= 0 && !error_out.is_null() {
        unsafe {
            *error_out = extras::error(
                "NSCocoaErrorDomain",
                PLIST_ERROR_WRITE,
                "Cannot write property list stream",
            );
        }
    }
    written
}

extern "C" fn cf_property_list_write_to_stream(
    property_list: Id,
    stream: Id,
    format: isize,
    error_string_out: *mut Id,
) -> isize {
    let mut error = 0usize;
    let written = cf_property_list_write(property_list, stream, format, 0, &mut error);
    if written <= 0 && !error_string_out.is_null() {
        unsafe { *error_string_out = string::make("Cannot write property list stream") };
    }
    written
}

fn center_singleton(slot: &OnceLock<Id>) -> Id {
    *slot.get_or_init(|| {
        let Some(&class) = CENTER_CLASS.get() else {
            return 0;
        };
        runtime::alloc_instance(class)
    })
}

extern "C" fn cf_notification_center_get_type_id() -> usize {
    *CENTER_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_notification_center_get_local() -> Id {
    center_singleton(&LOCAL_CENTER)
}

extern "C" fn cf_notification_center_get_darwin() -> Id {
    center_singleton(&DARWIN_CENTER)
}

extern "C" fn cf_notification_center_get_distributed() -> Id {
    center_singleton(&DISTRIBUTED_CENTER)
}

extern "C" fn cf_notification_center_add_observer(
    center: Id,
    observer: usize,
    callback: Option<NotificationCallback>,
    name: Id,
    object: usize,
    _suspension_behavior: isize,
) {
    let Some(callback) = callback else {
        return;
    };
    if center == 0 {
        return;
    }
    let entry = ObserverEntry {
        observer,
        callback,
        name: (name != 0).then(|| string::get(name)),
        object,
    };
    notification_observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(center)
        .or_default()
        .push(entry);
    if DARWIN_CENTER.get() == Some(&center) {
        darwin_notices::on_post(darwin_heard);
        darwin_notices::listen();
    }
}

thread_local! {
    /// The object of a Darwin post this thread is making now.
    static POSTED_OBJECT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A Darwin name was posted, here or by another app: the observers hear it on the main run loop, with no
/// information. Posted by this app's center, they are handed the object given (asked Apple's); from another
/// app, or by `notify_post`, there is none.
fn darwin_heard(name: &[u8]) {
    let posted = String::from_utf8_lossy(name).into_owned();
    let object = POSTED_OBJECT.get();
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        if let Some(&center) = DARWIN_CENTER.get() {
            let name = string::hand_out(&posted);
            call_observers(center, &posted, name, object, 0);
        }
    })));
}

extern "C" fn cf_notification_center_post(
    center: Id,
    name: Id,
    object: usize,
    user_info: Id,
    _deliver_immediately: bool,
) {
    if center == 0 || name == 0 {
        return;
    }
    let posted_name = string::get(name);
    if DARWIN_CENTER.get() == Some(&center) {
        // Heard on this thread, inside `post`, by `darwin_heard`.
        POSTED_OBJECT.set(object);
        darwin_notices::post(posted_name.as_bytes());
        POSTED_OBJECT.set(0);
        return;
    }
    call_observers(center, &posted_name, name, object, user_info);
}

fn call_observers(center: Id, posted_name: &str, name: Id, object: usize, user_info: Id) {
    let matching: Vec<ObserverEntry> = notification_observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&center)
        .map(|list| {
            list.iter()
                .filter(|entry| {
                    let name_ok = entry.name.as_deref().is_none_or(|wanted| wanted == posted_name);
                    // The Darwin center pays no heed to the object an observer asked about.
                    let object_ok = DARWIN_CENTER.get() == Some(&center) || entry.object == 0 || entry.object == object;
                    name_ok && object_ok
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    for entry in matching {
        (entry.callback)(center, entry.observer, name, object, user_info);
    }
}

extern "C" fn cf_notification_center_post_with_options(
    center: Id,
    name: Id,
    object: usize,
    user_info: Id,
    _options: usize,
) {
    cf_notification_center_post(center, name, object, user_info, true);
}

extern "C" fn cf_notification_center_remove_every_observer(center: Id, observer: usize) {
    if let Some(list) = notification_observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&center)
    {
        list.retain(|entry| entry.observer != observer);
    }
}

extern "C" fn cf_notification_center_remove_observer(center: Id, observer: usize, name: Id, object: usize) {
    let target_name = (name != 0).then(|| string::get(name));
    if let Some(list) = notification_observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&center)
    {
        list.retain(|entry| {
            if entry.observer != observer {
                return true;
            }
            let name_match = target_name
                .as_deref()
                .is_none_or(|wanted| entry.name.as_deref() == Some(wanted));
            let object_match = object == 0 || entry.object == object;
            !(name_match && object_match)
        });
    }
}
