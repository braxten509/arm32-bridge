//! CoreFoundation `CFData`, `CFNumber`, and `CFBoolean` extra C functions.
//!
//! Used by `super::register` at startup to expose `CFData` mutation/search and `CFNumber`/
//! `CFBoolean` inspection calls over Foundation's `NSData` and `NSNumber`.
//!
//! Uses `super::CFRange`, `crate::apple::core_data::{collections, data}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: search/type constants, `register`, range clamping helper, and
//! `CFData*`/`CFBooleanGetValue`/`CFNumber*` C entry points.

use super::CFRange;
use crate::apple::core_data::{collections, data};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const NOT_FOUND: isize = -1;
const DATA_SEARCH_BACKWARDS: usize = 1;
const DATA_SEARCH_ANCHORED: usize = 2;
const NUMBER_SINT64_TYPE: isize = 4;
const NUMBER_FLOAT64_TYPE: isize = 6;
const NUMBER_BYTE_SIZE_ONE: isize = 1;
const NUMBER_BYTE_SIZE_EIGHT: isize = 8;

/// Registers the remaining `CFData*`, `CFBooleanGetValue`, and `CFNumber*` C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFDataAppendBytes", cf_data_append_bytes as usize);
    registry.function("CFDataCreateCopy", cf_data_create_copy as usize);
    registry.function("CFDataCreateMutableCopy", cf_data_create_mutable_copy as usize);
    registry.function("CFDataDeleteBytes", cf_data_delete_bytes as usize);
    registry.function("CFDataFind", cf_data_find as usize);
    registry.function("CFDataGetBytes", cf_data_get_bytes as usize);
    registry.function("CFDataIncreaseLength", cf_data_increase_length as usize);
    registry.function("CFDataReplaceBytes", cf_data_replace_bytes as usize);

    registry.function("CFBooleanGetValue", cf_boolean_get_value as usize);
    registry.function("CFNumberCompare", cf_number_compare as usize);
    registry.function("CFNumberGetByteSize", cf_number_get_byte_size as usize);
    registry.function("CFNumberGetType", cf_number_get_type as usize);
    registry.function("CFNumberIsFloatType", cf_number_is_float_type as usize);
}

fn clamp_array_range(length: usize, range: CFRange) -> (usize, usize) {
    let start = range.location.max(0) as usize;
    let count = range.length.max(0) as usize;
    let clamped_start = start.min(length);
    let clamped_end = clamped_start.saturating_add(count).min(length);
    (clamped_start, clamped_end)
}

extern "C" fn cf_data_append_bytes(buffer: Id, bytes: *const u8, length: isize) {
    if buffer == 0 || bytes.is_null() || length <= 0 {
        return;
    }
    runtime::send(buffer, "appendBytes:length:", &[bytes as usize, length as usize]);
}

extern "C" fn cf_data_create_copy(_allocator: usize, buffer: Id) -> Id {
    if buffer == 0 {
        return 0;
    }
    data::make(&data::bytes(buffer))
}

extern "C" fn cf_data_create_mutable_copy(_allocator: usize, capacity: isize, buffer: Id) -> Id {
    let source = if buffer == 0 { Vec::new() } else { data::bytes(buffer) };
    let copy = data::make_mutable(source.len().max(capacity.max(0) as usize));
    if !source.is_empty() {
        runtime::send(copy, "appendBytes:length:", &[source.as_ptr() as usize, source.len()]);
    }
    copy
}

extern "C" fn cf_data_delete_bytes(buffer: Id, range: CFRange) {
    cf_data_replace_bytes(buffer, range, std::ptr::null(), 0);
}

extern "C" fn cf_data_find(buffer: Id, needle: Id, search_range: CFRange, options: usize) -> CFRange {
    let not_found = CFRange {
        location: NOT_FOUND,
        length: 0,
    };
    if buffer == 0 || needle == 0 {
        return not_found;
    }
    let haystack = data::bytes(buffer);
    let pattern = data::bytes(needle);
    let (start, end) = clamp_array_range(haystack.len(), search_range);
    if pattern.is_empty() || pattern.len() > end.saturating_sub(start) {
        return not_found;
    }
    let backwards = options & DATA_SEARCH_BACKWARDS != 0;
    let anchored = options & DATA_SEARCH_ANCHORED != 0;
    let found = if anchored {
        let candidate = if backwards { end - pattern.len() } else { start };
        (haystack[candidate..candidate + pattern.len()] == pattern[..]).then_some(candidate)
    } else if backwards {
        (start..=end - pattern.len())
            .rev()
            .find(|&offset| haystack[offset..offset + pattern.len()] == pattern[..])
    } else {
        (start..=end - pattern.len()).find(|&offset| haystack[offset..offset + pattern.len()] == pattern[..])
    };
    found.map_or(not_found, |location| CFRange {
        location: location as isize,
        length: pattern.len() as isize,
    })
}

extern "C" fn cf_data_get_bytes(buffer: Id, range: CFRange, destination: *mut u8) {
    if buffer == 0 || destination.is_null() {
        return;
    }
    let bytes = data::bytes(buffer);
    let (start, end) = clamp_array_range(bytes.len(), range);
    unsafe { std::ptr::copy_nonoverlapping(bytes[start..end].as_ptr(), destination, end - start) };
}

extern "C" fn cf_data_increase_length(buffer: Id, extra_length: isize) {
    if buffer == 0 || extra_length <= 0 {
        return;
    }
    runtime::send(buffer, "increaseLengthBy:", &[extra_length as usize]);
}

extern "C" fn cf_data_replace_bytes(buffer: Id, range: CFRange, new_bytes: *const u8, new_length: isize) {
    if buffer == 0 {
        return;
    }
    let mut bytes = data::bytes(buffer);
    let (start, end) = clamp_array_range(bytes.len(), range);
    let replacement = if new_bytes.is_null() || new_length <= 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(new_bytes, new_length as usize) }
    };
    bytes.splice(start..end, replacement.iter().copied());
    runtime::send(buffer, "setLength:", &[0]);
    if !bytes.is_empty() {
        runtime::send(buffer, "appendBytes:length:", &[bytes.as_ptr() as usize, bytes.len()]);
    }
}

extern "C" fn cf_boolean_get_value(boolean: Id) -> bool {
    boolean != 0 && collections::is_number(boolean) && collections::number_as_i64(boolean) != 0
}

extern "C" fn cf_number_compare(first: Id, second: Id, _context: usize) -> isize {
    if first == second {
        return 0;
    }
    if first == 0 {
        return -1;
    }
    if second == 0 {
        return 1;
    }
    if !collections::number_is_float(first) && !collections::number_is_float(second) {
        return collections::number_as_i64(first).cmp(&collections::number_as_i64(second)) as isize;
    }
    let (left, right) = (collections::number_as_f64(first), collections::number_as_f64(second));
    if left.is_nan() && right.is_nan() {
        0
    } else if left.is_nan() {
        -1
    } else if right.is_nan() {
        1
    } else if left < right {
        -1
    } else if left > right {
        1
    } else {
        0
    }
}

extern "C" fn cf_number_get_byte_size(number: Id) -> isize {
    if number == 0 {
        return 0;
    }
    if collections::number_is_bool(number) {
        NUMBER_BYTE_SIZE_ONE
    } else {
        NUMBER_BYTE_SIZE_EIGHT
    }
}

extern "C" fn cf_number_get_type(number: Id) -> isize {
    if number == 0 {
        return 0;
    }
    if collections::number_is_float(number) {
        NUMBER_FLOAT64_TYPE
    } else {
        NUMBER_SINT64_TYPE
    }
}

extern "C" fn cf_number_is_float_type(number: Id) -> bool {
    number != 0 && collections::is_number(number) && collections::number_is_float(number)
}
