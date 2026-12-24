//! `JSStringRef` and `JSPropertyNameArrayRef` storage and `JavaScriptCore` string C functions.
//!
//! Used by sibling modules in `media::javascript` and registered through `super::register` so
//! guest code can create, inspect, compare, and release UTF-16/UTF-8 JavaScript strings and
//! property-name lists.
//!
//! Uses `crate::loader::symbols::Registry`, `crate::apple::core_data::string` for the CFString
//! bridge, and `std::sync::atomic` for lock-free reference counting.
//!
//! Main parts, in order: handle type aliases, internal `JavaScriptString` and
//! `PropertyNameArray` records, `register`, Rust helper constructors/readers, and C API exports.

use std::ffi::{c_char, CStr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

pub type JavaScriptStringHandle = usize;
pub type PropertyNameArrayHandle = usize;
pub type PropertyNameAccumulatorHandle = usize;

struct JavaScriptString {
    retain_count: AtomicUsize,
    units: Vec<u16>,
    utf8_cache: Mutex<Option<Vec<u8>>>,
}

struct PropertyNameArray {
    retain_count: AtomicUsize,
    names: Vec<JavaScriptStringHandle>,
}

/// Registers every `JSString*` and `JSPropertyName*` C entry point.
pub(super) fn register(registry: &mut Registry) {
    registry.function("JSStringCreateWithCharacters", string_create_with_characters as usize);
    registry.function("JSStringCreateWithUTF8CString", string_create_with_utf8 as usize);
    registry.function("JSStringCreateWithCFString", string_create_with_cf_string as usize);
    registry.function("JSStringCopyCFString", string_copy_cf_string as usize);
    registry.function("JSStringRetain", string_retain as usize);
    registry.function("JSStringRelease", string_release as usize);
    registry.function("JSStringGetLength", string_get_length as usize);
    registry.function("JSStringGetCharactersPtr", string_get_characters_pointer as usize);
    registry.function(
        "JSStringGetMaximumUTF8CStringSize",
        string_get_maximum_utf8_size as usize,
    );
    registry.function("JSStringGetUTF8CString", string_get_utf8 as usize);
    registry.function("JSStringIsEqual", string_is_equal as usize);
    registry.function("JSStringIsEqualToUTF8CString", string_is_equal_to_utf8 as usize);

    registry.function("JSPropertyNameArrayRetain", property_name_array_retain as usize);
    registry.function("JSPropertyNameArrayRelease", property_name_array_release as usize);
    registry.function("JSPropertyNameArrayGetCount", property_name_array_get_count as usize);
    registry.function(
        "JSPropertyNameArrayGetNameAtIndex",
        property_name_array_get_name_at_index as usize,
    );
    registry.function(
        "JSPropertyNameAccumulatorAddName",
        property_name_accumulator_add_name as usize,
    );
}

/// Allocates a new `JSStringRef` from a Rust string slice with retain count 1.
pub(super) fn make_from_text(text: &str) -> JavaScriptStringHandle {
    make_from_units(text.encode_utf16().collect())
}

/// Allocates a new `JSStringRef` from UTF-16 code units with retain count 1.
pub(super) fn make_from_units(units: Vec<u16>) -> JavaScriptStringHandle {
    let record = Box::new(JavaScriptString {
        retain_count: AtomicUsize::new(1),
        units,
        utf8_cache: Mutex::new(None),
    });
    Box::into_raw(record) as JavaScriptStringHandle
}

/// Decodes a `JSStringRef` to a Rust `String`, returning an empty string for null handles.
pub(super) fn to_rust_string(handle: JavaScriptStringHandle) -> String {
    if handle == 0 {
        return String::new();
    }
    let record = unsafe { &*(handle as *const JavaScriptString) };
    String::from_utf16_lossy(&record.units)
}

/// Reads the UTF-16 code units of a `JSStringRef`, or an empty slice for null handles.
pub(super) fn utf16_units(handle: JavaScriptStringHandle) -> Vec<u16> {
    if handle == 0 {
        return Vec::new();
    }
    let record = unsafe { &*(handle as *const JavaScriptString) };
    record.units.clone()
}

/// Releases one reference to a `JSStringRef`, freeing it when its count reaches zero.
pub(super) fn release_string(handle: JavaScriptStringHandle) {
    string_release(handle);
}

/// Creates a `JSPropertyNameArrayRef` owning newly created `JSStringRef`s for each name.
pub(super) fn make_property_name_array(names: Vec<String>) -> PropertyNameArrayHandle {
    let handles = names.iter().map(|name| make_from_text(name)).collect();
    let array = Box::new(PropertyNameArray {
        retain_count: AtomicUsize::new(1),
        names: handles,
    });
    Box::into_raw(array) as PropertyNameArrayHandle
}

/// Creates an empty `JSPropertyNameAccumulator` backed by a `Vec<String>` for `getPropertyNames`.
pub(super) fn with_property_name_accumulator<R>(
    action: impl FnOnce(PropertyNameAccumulatorHandle) -> R,
) -> (R, Vec<String>) {
    let mut collected: Vec<String> = Vec::new();
    let handle = (&mut collected as *mut Vec<String>) as PropertyNameAccumulatorHandle;
    let outcome = action(handle);
    (outcome, collected)
}

/// Reads a null-terminated C UTF-8 string safely, returning an empty string for null pointers.
pub(super) unsafe fn read_cstring(pointer: *const c_char) -> String {
    if pointer.is_null() {
        return String::new();
    }
    CStr::from_ptr(pointer).to_string_lossy().into_owned()
}

extern "C" fn string_create_with_characters(characters: *const u16, character_count: usize) -> JavaScriptStringHandle {
    let units = if characters.is_null() || character_count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(characters, character_count) }.to_vec()
    };
    make_from_units(units)
}

extern "C" fn string_create_with_utf8(bytes: *const c_char) -> JavaScriptStringHandle {
    let text = unsafe { read_cstring(bytes) };
    make_from_text(&text)
}

extern "C" fn string_create_with_cf_string(source: Id) -> JavaScriptStringHandle {
    make_from_text(&string::get(source))
}

/// Returns a new `CFString` the caller owns; the allocator argument is always the default one here.
extern "C" fn string_copy_cf_string(_allocator: usize, handle: JavaScriptStringHandle) -> Id {
    if handle == 0 {
        return 0;
    }
    string::make(&to_rust_string(handle))
}

extern "C" fn string_retain(handle: JavaScriptStringHandle) -> JavaScriptStringHandle {
    if handle != 0 {
        let record = unsafe { &*(handle as *const JavaScriptString) };
        record.retain_count.fetch_add(1, Ordering::Relaxed);
    }
    handle
}

extern "C" fn string_release(handle: JavaScriptStringHandle) {
    if handle == 0 {
        return;
    }
    let record = unsafe { &*(handle as *const JavaScriptString) };
    if record.retain_count.fetch_sub(1, Ordering::Release) == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(unsafe { Box::from_raw(handle as *mut JavaScriptString) });
    }
}

extern "C" fn string_get_length(handle: JavaScriptStringHandle) -> usize {
    if handle == 0 {
        return 0;
    }
    let record = unsafe { &*(handle as *const JavaScriptString) };
    record.units.len()
}

extern "C" fn string_get_characters_pointer(handle: JavaScriptStringHandle) -> *const u16 {
    if handle == 0 {
        return std::ptr::null();
    }
    let record = unsafe { &*(handle as *const JavaScriptString) };
    record.units.as_ptr()
}

extern "C" fn string_get_maximum_utf8_size(handle: JavaScriptStringHandle) -> usize {
    if handle == 0 {
        return 1;
    }
    let record = unsafe { &*(handle as *const JavaScriptString) };
    record.units.len().saturating_mul(3).saturating_add(1)
}

extern "C" fn string_get_utf8(handle: JavaScriptStringHandle, buffer: *mut c_char, buffer_size: usize) -> usize {
    if buffer.is_null() || buffer_size == 0 {
        return 0;
    }
    if handle == 0 {
        unsafe { *buffer = 0 };
        return 1;
    }
    let record = unsafe { &*(handle as *const JavaScriptString) };
    let mut cache = record.utf8_cache.lock().unwrap();
    let utf8_bytes = cache.get_or_insert_with(|| String::from_utf16_lossy(&record.units).into_bytes());
    let copy_limit = buffer_size - 1;
    let mut copy_length = utf8_bytes.len().min(copy_limit);
    // Cut a too-long string between characters.
    while copy_length > 0 && copy_length < utf8_bytes.len() && (utf8_bytes[copy_length] & 0xC0) == 0x80 {
        copy_length -= 1;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(utf8_bytes.as_ptr(), buffer as *mut u8, copy_length);
        *buffer.add(copy_length) = 0;
    }
    copy_length + 1
}

extern "C" fn string_is_equal(first: JavaScriptStringHandle, second: JavaScriptStringHandle) -> bool {
    if first == second {
        return true;
    }
    if first == 0 || second == 0 {
        return false;
    }
    let first_record = unsafe { &*(first as *const JavaScriptString) };
    let second_record = unsafe { &*(second as *const JavaScriptString) };
    first_record.units == second_record.units
}

extern "C" fn string_is_equal_to_utf8(first: JavaScriptStringHandle, second_utf8: *const c_char) -> bool {
    if first == 0 || second_utf8.is_null() {
        return false;
    }
    let first_record = unsafe { &*(first as *const JavaScriptString) };
    let second_text = unsafe { read_cstring(second_utf8) };
    let second_units: Vec<u16> = second_text.encode_utf16().collect();
    first_record.units == second_units
}

extern "C" fn property_name_array_retain(array: PropertyNameArrayHandle) -> PropertyNameArrayHandle {
    if array != 0 {
        let record = unsafe { &*(array as *const PropertyNameArray) };
        record.retain_count.fetch_add(1, Ordering::Relaxed);
    }
    array
}

extern "C" fn property_name_array_release(array: PropertyNameArrayHandle) {
    if array == 0 {
        return;
    }
    let record = unsafe { &*(array as *const PropertyNameArray) };
    if record.retain_count.fetch_sub(1, Ordering::Release) == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        let boxed = unsafe { Box::from_raw(array as *mut PropertyNameArray) };
        for handle in boxed.names {
            string_release(handle);
        }
    }
}

extern "C" fn property_name_array_get_count(array: PropertyNameArrayHandle) -> usize {
    if array == 0 {
        return 0;
    }
    let record = unsafe { &*(array as *const PropertyNameArray) };
    record.names.len()
}

extern "C" fn property_name_array_get_name_at_index(
    array: PropertyNameArrayHandle,
    index: usize,
) -> JavaScriptStringHandle {
    if array == 0 {
        return 0;
    }
    let record = unsafe { &*(array as *const PropertyNameArray) };
    record.names.get(index).copied().unwrap_or(0)
}

extern "C" fn property_name_accumulator_add_name(
    accumulator: PropertyNameAccumulatorHandle,
    property_name: JavaScriptStringHandle,
) {
    if accumulator == 0 || property_name == 0 {
        return;
    }
    let names = unsafe { &mut *(accumulator as *mut Vec<String>) };
    names.push(to_rust_string(property_name));
}
