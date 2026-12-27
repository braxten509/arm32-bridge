//! Primitive XPC value constructors and accessors (null, bool, numbers, date, string, UUID, data, fd).
//!
//! Used by `super::register` and `super::collections`. Uses `super::{allocate_object, singletons,
//! xpc_store, XpcValue}` and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `register`, scalar value entry points, string and UUID calls, and
//! data and file-descriptor calls.

use super::{allocate_object, singletons, xpc_store, XpcValue};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;
use std::ffi::{CStr, CString};
use std::time::{SystemTime, UNIX_EPOCH};

/// Registers all primitive `xpc_*` value functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("xpc_null_create", null_create as usize);
    registry.function("xpc_bool_create", bool_create as usize);
    registry.function("xpc_bool_get_value", bool_get_value as usize);
    registry.function("xpc_int64_create", int64_create as usize);
    registry.function("xpc_int64_get_value", int64_get_value as usize);
    registry.function("xpc_uint64_create", uint64_create as usize);
    registry.function("xpc_uint64_get_value", uint64_get_value as usize);
    registry.function("xpc_double_create", double_create as usize);
    registry.function("xpc_double_get_value", double_get_value as usize);
    registry.function("xpc_date_create", date_create as usize);
    registry.function("xpc_date_create_from_current", date_create_from_current as usize);
    registry.function("xpc_date_get_value", date_get_value as usize);
    registry.function("xpc_string_create", string_create as usize);
    registry.function("xpc_string_get_length", string_get_length as usize);
    registry.function("xpc_string_get_string_ptr", string_get_pointer as usize);
    registry.function("xpc_uuid_create", uuid_create as usize);
    registry.function("xpc_uuid_get_bytes", uuid_get_bytes as usize);
    registry.function("xpc_data_create", data_create as usize);
    registry.function("xpc_data_get_length", data_get_length as usize);
    registry.function("xpc_data_get_bytes_ptr", data_get_bytes_pointer as usize);
    registry.function("xpc_data_get_bytes", data_get_bytes as usize);
    registry.function("xpc_fd_create", descriptor_create as usize);
    registry.function("xpc_fd_dup", descriptor_duplicate as usize);
}

pub(super) extern "C" fn null_create() -> Id {
    allocate_object(XpcValue::Null)
}

pub(super) extern "C" fn bool_create(value: bool) -> Id {
    let group = singletons();
    if value {
        group.bool_true
    } else {
        group.bool_false
    }
}

pub(super) extern "C" fn bool_get_value(object: Id) -> bool {
    match xpc_store().lock().unwrap().get(&object) {
        Some(XpcValue::Bool(flag)) => *flag,
        _ => false,
    }
}

pub(super) extern "C" fn int64_create(value: i64) -> Id {
    allocate_object(XpcValue::Signed(value))
}

pub(super) extern "C" fn int64_get_value(object: Id) -> i64 {
    match xpc_store().lock().unwrap().get(&object) {
        Some(XpcValue::Signed(value)) => *value,
        _ => 0,
    }
}

pub(super) extern "C" fn uint64_create(value: u64) -> Id {
    allocate_object(XpcValue::Unsigned(value))
}

pub(super) extern "C" fn uint64_get_value(object: Id) -> u64 {
    match xpc_store().lock().unwrap().get(&object) {
        Some(XpcValue::Unsigned(value)) => *value,
        _ => 0,
    }
}

pub(super) extern "C" fn double_create(value: f64) -> Id {
    allocate_object(XpcValue::Double(value))
}

pub(super) extern "C" fn double_get_value(object: Id) -> f64 {
    match xpc_store().lock().unwrap().get(&object) {
        Some(XpcValue::Double(value)) => *value,
        _ => f64::NAN,
    }
}

extern "C" fn date_create(interval: i64) -> Id {
    allocate_object(XpcValue::Date(interval))
}

extern "C" fn date_create_from_current() -> Id {
    let nanoseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0i64, |duration| duration.as_nanos() as i64);
    allocate_object(XpcValue::Date(nanoseconds))
}

extern "C" fn date_get_value(object: Id) -> i64 {
    match xpc_store().lock().unwrap().get(&object) {
        Some(XpcValue::Date(interval)) => *interval,
        _ => 0,
    }
}

pub(super) unsafe extern "C" fn string_create(text: *const libc::c_char) -> Id {
    let owned = if text.is_null() {
        CString::default()
    } else {
        CStr::from_ptr(text).to_owned()
    };
    allocate_object(XpcValue::String(owned))
}

extern "C" fn string_get_length(object: Id) -> usize {
    match xpc_store().lock().unwrap().get(&object) {
        Some(XpcValue::String(text)) => text.as_bytes().len(),
        _ => 0,
    }
}

pub(super) extern "C" fn string_get_pointer(object: Id) -> *const libc::c_char {
    match xpc_store().lock().unwrap().get(&object) {
        Some(XpcValue::String(text)) => text.as_ptr(),
        _ => std::ptr::null(),
    }
}

unsafe extern "C" fn uuid_create(bytes: *const u8) -> Id {
    let mut owned = [0u8; 16];
    if !bytes.is_null() {
        std::ptr::copy_nonoverlapping(bytes, owned.as_mut_ptr(), 16);
    }
    allocate_object(XpcValue::Uuid(Box::new(owned)))
}

extern "C" fn uuid_get_bytes(object: Id) -> *const u8 {
    match xpc_store().lock().unwrap().get(&object) {
        Some(XpcValue::Uuid(bytes)) => bytes.as_ptr(),
        _ => std::ptr::null(),
    }
}

pub(super) unsafe extern "C" fn data_create(bytes: *const u8, length: usize) -> Id {
    let owned = if bytes.is_null() || length == 0 {
        Vec::new().into_boxed_slice()
    } else {
        std::slice::from_raw_parts(bytes, length).to_vec().into_boxed_slice()
    };
    allocate_object(XpcValue::Data(owned))
}

pub(super) extern "C" fn data_get_length(object: Id) -> usize {
    match xpc_store().lock().unwrap().get(&object) {
        Some(XpcValue::Data(bytes)) => bytes.len(),
        _ => 0,
    }
}

pub(super) extern "C" fn data_get_bytes_pointer(object: Id) -> *const u8 {
    match xpc_store().lock().unwrap().get(&object) {
        Some(XpcValue::Data(bytes)) => bytes.as_ptr(),
        _ => std::ptr::null(),
    }
}

unsafe extern "C" fn data_get_bytes(object: Id, buffer: *mut u8, offset: usize, length: usize) -> usize {
    if buffer.is_null() || length == 0 {
        return 0;
    }
    let store = xpc_store().lock().unwrap();
    let Some(XpcValue::Data(bytes)) = store.get(&object) else {
        return 0;
    };
    if offset >= bytes.len() {
        return 0;
    }
    let count = (bytes.len() - offset).min(length);
    std::ptr::copy_nonoverlapping(bytes.as_ptr().add(offset), buffer, count);
    count
}

unsafe extern "C" fn descriptor_create(descriptor: i32) -> Id {
    let copied = libc::dup(descriptor);
    if copied < 0 {
        return 0;
    }
    allocate_object(XpcValue::Descriptor(copied))
}

unsafe extern "C" fn descriptor_duplicate(object: Id) -> i32 {
    let owned = match xpc_store().lock().unwrap().get(&object) {
        Some(XpcValue::Descriptor(descriptor)) => *descriptor,
        _ => return -1,
    };
    libc::dup(owned)
}
