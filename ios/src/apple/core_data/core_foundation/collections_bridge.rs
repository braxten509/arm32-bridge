//! CoreFoundation bridge for `CFNumber`, `CFArray`, `CFDictionary`, `CFData`, and generic CF calls.
//!
//! Used by `super::mod` (which re-exports `CFRange` and `number_get_value`), `super::register`,
//! and `super::strings`. Uses `crate::apple::core_data::{collections, data, dates, plist, string}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `CFRange` struct, `number_get_value`, `register`, and C bridge functions
//! for numbers, arrays, dictionaries, data buffers, property lists, equality, and hashing.

use super::dictionaries;
use super::{allocator_frees, base_allocator, send_word};
use crate::apple::core_data::{collections, data, dates, plist, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

/// CoreFoundation half-open range `{ location, length }`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CFRange {
    pub location: isize,
    pub length: isize,
}

/// Writes a number into `out` as `CFNumberType` `kind`, returning `true` when lossless.
pub unsafe fn number_get_value(integer: Option<i64>, float: f64, kind: isize, out: *mut u8) -> bool {
    fn put<Value>(out: *mut u8, value: Value) {
        unsafe { (out as *mut Value).write_unaligned(value) }
    }
    let as_int = |min: i64, max: i64| -> (i64, bool) {
        match integer {
            Some(integer_value) => (
                integer_value.clamp(min, max),
                integer_value >= min && integer_value <= max,
            ),
            None => {
                let truncated = float.trunc();
                let value = if float.is_nan() {
                    0
                } else {
                    truncated.clamp(min as f64, max as f64) as i64
                };
                // Compare in `i128` because `i64::MAX as f64` rounds up to 2^63.
                let whole = truncated as i128;
                (
                    value,
                    float.fract() == 0.0 && whole >= min as i128 && whole <= max as i128,
                )
            }
        }
    };
    let as_float = || integer.map(|integer_value| integer_value as f64).unwrap_or(float);
    // Compare in `i128` so integers that round up to 2^63 do not saturate back to equal.
    let integer_exact = |back: i128| integer.map(|integer_value| back == integer_value as i128);
    match kind {
        1 | 7 => {
            let (value, exact) = as_int(i8::MIN as i64, i8::MAX as i64);
            put(out, value as i8);
            exact
        }
        2 | 8 => {
            let (value, exact) = as_int(i16::MIN as i64, i16::MAX as i64);
            put(out, value as i16);
            exact
        }
        3 | 9 => {
            let (value, exact) = as_int(i32::MIN as i64, i32::MAX as i64);
            put(out, value as i32);
            exact
        }
        4 | 10 | 11 | 14 | 15 => {
            let (value, exact) = as_int(i64::MIN, i64::MAX);
            put(out, value);
            exact
        }
        5 | 12 => {
            let value = match integer {
                Some(integer_value) => integer_value as f32,
                None => float as f32,
            };
            put(out, value);
            integer_exact(value as f64 as i128).unwrap_or((value as f64) == float || float.is_nan())
        }
        6 | 13 | 16 => {
            let value = as_float();
            put(out, value);
            integer_exact(value as i128).unwrap_or(true)
        }
        _ => {
            crate::log!("CFNumberGetValue type {kind} not known");
            false
        }
    }
}

/// What the header's `CFRangeMake` calls in programs built without it being inlined.
extern "C" fn make_range(location: isize, length: isize) -> CFRange {
    CFRange { location, length }
}

/// Registers CoreFoundation number, array, dictionary, data, plist, and generic object calls.
pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "CFPropertyListCreateFromXMLData",
        cf_property_list_create_from_xml_data as usize,
    );
    registry.function("CFDictionaryGetValue", cf_dictionary_get_value as usize);
    registry.function("CFNumberGetValue", cf_number_get_value as usize);
    registry.function("CFNumberCreate", cf_number_create as usize);
    registry.function("CFArrayGetCount", count as usize);
    registry.function("__CFRangeMake", make_range as usize);
    registry.function("CFArrayGetValues", cf_array_get_values as usize);
    registry.function("CFArrayGetValueAtIndex", cf_array_get_value_at_index as usize);
    registry.function("CFDictionaryGetCount", count as usize);
    registry.function(
        "CFDictionaryGetKeysAndValues",
        cf_dictionary_get_keys_and_values as usize,
    );
    registry.function("CFDataCreate", cf_data_create as usize);
    registry.function("CFDataCreateMutable", cf_data_create_mutable as usize);
    registry.function(
        "CFDataCreateWithBytesNoCopy",
        cf_data_create_with_bytes_no_copy as usize,
    );
    registry.function("CFDataGetBytePtr", cf_data_get_byte_pointer as usize);
    registry.function("CFDataGetMutableBytePtr", cf_data_get_mutable_byte_pointer as usize);
    registry.function("CFDataGetLength", cf_data_get_length as usize);
    registry.function("CFDataSetLength", cf_data_set_length as usize);
    registry.function("CFEqual", cf_equal as usize);
    registry.function("CFHash", cf_hash as usize);
    registry.function("CFMakeCollectable", cf_make_collectable as usize);
    registry.function("CFLocaleGetSystem", cf_locale_get_system as usize);
}

pub(super) extern "C" fn cf_number_get_value(number: Id, kind: isize, out: *mut u8) -> bool {
    if number == 0 || out.is_null() {
        return false;
    }
    let (integer, float) = if collections::is_number(number) {
        // Preserve the number's own representation: a float stays a float even if integral.
        let float = collections::number_as_f64(number);
        (
            (!collections::number_is_float(number)).then(|| collections::number_as_i64(number)),
            float,
        )
    } else {
        (None, dates::call_f64(number, "doubleValue"))
    };
    unsafe { number_get_value(integer, float, kind, out) }
}

extern "C" fn cf_dictionary_get_value(dictionary: Id, key: Id) -> Id {
    if dictionary == 0 {
        return 0;
    }
    if let Some(found) = dictionaries::custom_get(dictionary, key) {
        return found.unwrap_or(0);
    }
    if !collections::is_dictionary(dictionary) {
        return 0;
    }
    collections::dictionary_get(dictionary, key)
}

extern "C" fn count(object: Id) -> isize {
    if object == 0 {
        return 0;
    }
    if let Some(custom_entries) = dictionaries::custom_count(object) {
        return custom_entries;
    }
    runtime::send(object, "count", &[]) as isize
}

extern "C" fn cf_array_get_values(array: Id, range: CFRange, values: *mut Id) {
    if array == 0 || values.is_null() || range.location < 0 || range.length <= 0 {
        return;
    }
    for i in 0..range.length {
        let item = runtime::send(array, "objectAtIndex:", &[(range.location + i) as usize]);
        unsafe { *values.add(i as usize) = item };
    }
}

/// Returns the element at `index` without retaining, or `0` when out of bounds.
extern "C" fn cf_array_get_value_at_index(array: Id, index: isize) -> Id {
    if array == 0 || index < 0 || index >= count(array) {
        return 0;
    }
    runtime::send(array, "objectAtIndex:", &[index as usize])
}

/// Writes dictionary keys and values in matching order; either output buffer may be null.
extern "C" fn cf_dictionary_get_keys_and_values(dictionary: Id, keys: *mut Id, values: *mut Id) {
    if dictionary == 0 {
        return;
    }
    let pairs = dictionaries::custom_pairs(dictionary).unwrap_or_else(|| {
        if collections::is_dictionary(dictionary) {
            collections::dictionary_pairs(dictionary)
        } else {
            Vec::new()
        }
    });
    for (i, (key, value)) in pairs.into_iter().enumerate() {
        unsafe {
            if !keys.is_null() {
                *keys.add(i) = key;
            }
            if !values.is_null() {
                *values.add(i) = value;
            }
        }
    }
}

extern "C" fn cf_data_create(_allocator: usize, bytes: *const u8, length: isize) -> Id {
    let bytes = if bytes.is_null() || length <= 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(bytes, length as usize) }
    };
    data::make(bytes)
}

/// Creates a mutable `CFData` object (`capacity` of 0 means unbounded).
extern "C" fn cf_data_create_mutable(_allocator: usize, capacity: isize) -> Id {
    data::make_mutable(capacity.max(0) as usize)
}

/// Wraps caller-owned bytes in place, freeing them on dealloc if `deallocator` permits.
extern "C" fn cf_data_create_with_bytes_no_copy(
    _allocator: usize,
    bytes: *const u8,
    length: isize,
    deallocator: Id,
) -> Id {
    if base_allocator::is_custom_allocator(deallocator) {
        return data::deallocators::make_over_with_allocator(bytes, length.max(0) as usize, deallocator);
    }
    let frees = allocator_frees(deallocator, "CFDataCreateWithBytesNoCopy");
    data::make_over(bytes, length.max(0) as usize, frees.then(data::game_free))
}

extern "C" fn cf_data_get_byte_pointer(buffer: Id) -> usize {
    send_word(buffer, "bytes")
}

extern "C" fn cf_data_get_mutable_byte_pointer(buffer: Id) -> usize {
    send_word(buffer, "mutableBytes")
}

extern "C" fn cf_data_get_length(buffer: Id) -> isize {
    send_word(buffer, "length") as isize
}

extern "C" fn cf_data_set_length(buffer: Id, length: isize) {
    if buffer != 0 {
        runtime::send(buffer, "setLength:", &[length.max(0) as usize]);
    }
}

extern "C" fn cf_equal(left: Id, right: Id) -> bool {
    left == right || (left != 0 && right != 0 && runtime::send(left, "isEqual:", &[right]) as u8 != 0)
}

extern "C" fn cf_hash(object: Id) -> usize {
    send_word(object, "hash")
}

/// No-op on iOS (which never shipped Objective-C garbage collection): returns `object`.
extern "C" fn cf_make_collectable(object: Id) -> Id {
    object
}

extern "C" fn cf_locale_get_system() -> Id {
    runtime::send(runtime::class_named("NSLocale"), "systemLocale", &[])
}

/// Creates a `CFNumber` by reading a value of `CFNumberType` `kind` from `value`.
extern "C" fn cf_number_create(_allocator: usize, kind: isize, value: *const u8) -> Id {
    if value.is_null() {
        return 0;
    }
    unsafe {
        match kind {
            1 | 7 => collections::number_int((value as *const i8).read_unaligned() as i64),
            2 | 8 => collections::number_int((value as *const i16).read_unaligned() as i64),
            3 | 9 => collections::number_int((value as *const i32).read_unaligned() as i64),
            4 | 10 | 11 | 14 | 15 => collections::number_int((value as *const i64).read_unaligned()),
            5 | 12 => collections::number_float((value as *const f32).read_unaligned() as f64),
            6 | 13 | 16 => collections::number_float((value as *const f64).read_unaligned()),
            _ => {
                crate::log!("CFNumberCreate type {kind} not known");
                0
            }
        }
    }
}

/// Parses property-list bytes (`CFPropertyListCreateFromXMLData`), setting `error` on failure.
extern "C" fn cf_property_list_create_from_xml_data(
    _allocator: usize,
    payload: Id,
    _options: usize,
    error: *mut Id,
) -> Id {
    let bytes = data::bytes(payload);
    match plist::parse(&bytes) {
        Some(value) => plist::to_object(&value),
        None => {
            if !error.is_null() {
                unsafe { *error = string::make("not a property list") };
            }
            0
        }
    }
}
