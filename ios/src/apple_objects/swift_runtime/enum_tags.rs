//! Swift 5 single-payload and multi-payload enum tag encoding and decoding runtime helpers.
//!
//! Used by `super::register`, `super::metadata_layout` (tag sizing and multi-payload layout), and
//! `super::value_witnesses` (for canonical `ValueWitnessTable` single-payload enum hooks).
//!
//! Uses `super` ABI helpers and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: tag-limit constants, the multi-payload descriptor reader, registration,
//! tag-size calculation, single-payload and multi-payload entry points, and byte-width helpers.

use crate::loader::symbols::Registry;

use super::{value_witness_table, Metadata, VALUE_DESCRIPTOR_OFFSET};

const ONE_BYTE_TAG_LIMIT: u64 = 1u64 << 8;
const TWO_BYTE_TAG_LIMIT: u64 = 1u64 << 16;
/// Offset of `NumPayloadCasesAndPayloadSizeOffset` in an enum descriptor.
const DESCRIPTOR_PAYLOAD_CASES_OFFSET: usize = 20;
/// Offset of `NumEmptyCases` in an enum descriptor.
const DESCRIPTOR_EMPTY_CASES_OFFSET: usize = 24;
/// The low 24 bits count payload cases; the high 8 give the payload size's word offset.
const PAYLOAD_CASES_MASK: u32 = 0x00FF_FFFF;
const PAYLOAD_SIZE_OFFSET_SHIFT: u32 = 24;

/// What a multi-payload enum's descriptor says about its cases.
pub(super) struct EnumCases {
    pub payload_cases: u32,
    pub empty_cases: u32,
    /// Word offset inside the metadata where the payload size is kept, or 0.
    pub payload_size_offset: usize,
}

/// Reads the case counts from the descriptor of the enum described by `enum_type`.
pub(super) fn enum_cases(enum_type: *const Metadata) -> EnumCases {
    let descriptor = unsafe { *((enum_type as usize + VALUE_DESCRIPTOR_OFFSET) as *const usize) };
    let packed = unsafe { *((descriptor + DESCRIPTOR_PAYLOAD_CASES_OFFSET) as *const u32) };
    EnumCases {
        payload_cases: packed & PAYLOAD_CASES_MASK,
        empty_cases: unsafe { *((descriptor + DESCRIPTOR_EMPTY_CASES_OFFSET) as *const u32) },
        payload_size_offset: (packed >> PAYLOAD_SIZE_OFFSET_SHIFT) as usize,
    }
}

/// Registers the generic single-payload and multi-payload enum tag entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "swift_getEnumTagSinglePayloadGeneric",
        get_enum_tag_single_payload_generic as usize,
    );
    registry.function(
        "swift_storeEnumTagSinglePayloadGeneric",
        store_enum_tag_single_payload_generic as usize,
    );
    registry.function("swift_getEnumCaseMultiPayload", get_enum_case_multi_payload as usize);
    registry.function("swift_storeEnumTagMultiPayload", store_enum_tag_multi_payload as usize);
}

/// Returns `(number of tag values, tag bytes)` for an enum, as Swift's `getEnumTagCounts` does.
pub(super) fn enum_tag_counts(payload_size: usize, empty_cases: u32, payload_cases: u32) -> (u64, usize) {
    let mut tags = u64::from(payload_cases);
    if empty_cases > 0 {
        if payload_size >= 4 {
            tags += 1;
        } else {
            let cases_per_tag = 1u64 << (payload_size * 8);
            tags += u64::from(empty_cases).div_ceil(cases_per_tag);
        }
    }
    let bytes = if tags <= 1 {
        0
    } else if tags < ONE_BYTE_TAG_LIMIT {
        1
    } else if tags < TWO_BYTE_TAG_LIMIT {
        2
    } else {
        4
    };
    (tags, bytes)
}

/// Extra tag bytes a single-payload enum needs for `extra_cases` cases.
pub(super) fn extra_tag_byte_count(payload_size: usize, extra_cases: u32) -> usize {
    if extra_cases == 0 {
        0
    } else {
        enum_tag_counts(payload_size, extra_cases, 1).1
    }
}

/// Default `ValueWitnessTable::get_enum_tag_single_payload` callback.
pub(super) extern "C" fn generic_get_enum_tag_single_payload(
    enum_value: *const u8,
    empty_cases: u32,
    type_metadata: *const Metadata,
) -> u32 {
    get_enum_tag_single_payload_generic(enum_value, empty_cases, type_metadata, default_get_extra_inhabitant)
}

/// Default `ValueWitnessTable::store_enum_tag_single_payload` callback.
pub(super) extern "C" fn generic_store_enum_tag_single_payload(
    enum_value: *mut u8,
    which_case: u32,
    empty_cases: u32,
    type_metadata: *const Metadata,
) {
    store_enum_tag_single_payload_generic(
        enum_value,
        which_case,
        empty_cases,
        type_metadata,
        default_store_extra_inhabitant,
    );
}

// ----- Private C-ABI entry points and helpers -----

pub(super) extern "C" fn get_enum_tag_single_payload_generic(
    enum_value: *const u8,
    empty_cases: u32,
    payload_type: *const Metadata,
    get_extra_inhabitant: extern "C" fn(*const u8, u32, *const Metadata) -> u32,
) -> u32 {
    if enum_value.is_null() || empty_cases == 0 {
        return 0;
    }
    let witness = unsafe { value_witness_table(payload_type) };
    let (payload_size, extra_inhabitants) = if witness.is_null() {
        (0usize, 0u32)
    } else {
        unsafe { ((*witness).size, (*witness).extra_inhabitant_count) }
    };
    if empty_cases <= extra_inhabitants {
        return get_extra_inhabitant(enum_value, empty_cases, payload_type);
    }
    let extra_cases = empty_cases - extra_inhabitants;
    let tag_bytes = extra_tag_byte_count(payload_size, extra_cases);
    let extra_tag = unsafe { read_small_uint(enum_value.add(payload_size), tag_bytes) };
    if extra_tag == 0 {
        if extra_inhabitants == 0 {
            return 0;
        }
        return get_extra_inhabitant(enum_value, extra_inhabitants, payload_type);
    }
    let payload_index = if payload_size >= 4 {
        unsafe { *(enum_value as *const u32) }
    } else {
        unsafe { read_small_uint(enum_value, payload_size) }
    };
    let shift_cases = if payload_size >= 4 {
        0u32
    } else {
        (extra_tag - 1).wrapping_mul(1u32 << (payload_size * 8))
    };
    extra_inhabitants
        .saturating_add(1)
        .saturating_add(shift_cases)
        .saturating_add(payload_index)
}

pub(super) extern "C" fn store_enum_tag_single_payload_generic(
    enum_value: *mut u8,
    which_case: u32,
    empty_cases: u32,
    payload_type: *const Metadata,
    store_extra_inhabitant: extern "C" fn(*mut u8, u32, u32, *const Metadata),
) {
    if enum_value.is_null() || empty_cases == 0 {
        return;
    }
    let witness = unsafe { value_witness_table(payload_type) };
    let (payload_size, extra_inhabitants) = if witness.is_null() {
        (0usize, 0u32)
    } else {
        unsafe { ((*witness).size, (*witness).extra_inhabitant_count) }
    };
    let extra_cases = empty_cases.saturating_sub(extra_inhabitants);
    let tag_bytes = extra_tag_byte_count(payload_size, extra_cases);
    if which_case <= extra_inhabitants {
        if tag_bytes > 0 {
            unsafe { write_small_uint(enum_value.add(payload_size), tag_bytes, 0) };
        }
        if which_case > 0 {
            store_extra_inhabitant(enum_value, which_case, extra_inhabitants, payload_type);
        }
        return;
    }
    let extra_index = which_case - extra_inhabitants - 1;
    if payload_size >= 4 {
        unsafe {
            std::ptr::write_bytes(enum_value, 0, payload_size);
            *(enum_value as *mut u32) = extra_index;
            write_small_uint(enum_value.add(payload_size), tag_bytes, 1);
        }
    } else {
        let low_bits = payload_size * 8;
        let low_mask = (1u32 << low_bits) - 1;
        let low_part = extra_index & low_mask;
        let high_part = (extra_index >> low_bits) + 1;
        unsafe {
            write_small_uint(enum_value, payload_size, low_part);
            write_small_uint(enum_value.add(payload_size), tag_bytes, high_part);
        }
    }
}

/// The payload and tag sizes of a multi-payload enum laid out by the runtime.
fn multi_payload_layout(enum_type: *const Metadata, cases: &EnumCases) -> Option<(usize, usize)> {
    let witness = unsafe { value_witness_table(enum_type) };
    if witness.is_null() || cases.payload_size_offset == 0 {
        return None;
    }
    let total_size = unsafe { (*witness).size };
    let payload_size = unsafe { *(enum_type as *const usize).add(cases.payload_size_offset) };
    Some((payload_size, total_size.saturating_sub(payload_size)))
}

extern "C" fn get_enum_case_multi_payload(enum_value: *const u8, enum_type: *const Metadata) -> u32 {
    if enum_value.is_null() || enum_type.is_null() {
        return 0;
    }
    let cases = enum_cases(enum_type);
    let Some((payload_size, tag_bytes)) = multi_payload_layout(enum_type, &cases) else {
        return 0;
    };
    let tag = unsafe { read_small_uint(enum_value.add(payload_size), tag_bytes) };
    if tag < cases.payload_cases {
        return tag;
    }
    let payload_value = unsafe { read_small_uint(enum_value, payload_size) };
    if payload_size >= 4 {
        cases.payload_cases.wrapping_add(payload_value)
    } else {
        let high = (tag - cases.payload_cases) << (payload_size * 8);
        (payload_value | high).wrapping_add(cases.payload_cases)
    }
}

extern "C" fn store_enum_tag_multi_payload(enum_value: *mut u8, enum_type: *const Metadata, which_case: u32) {
    if enum_value.is_null() || enum_type.is_null() {
        return;
    }
    let cases = enum_cases(enum_type);
    let Some((payload_size, tag_bytes)) = multi_payload_layout(enum_type, &cases) else {
        return;
    };
    if which_case < cases.payload_cases {
        unsafe { write_small_uint(enum_value.add(payload_size), tag_bytes, which_case) };
        return;
    }
    let empty_case = which_case - cases.payload_cases;
    let (tag, payload_value) = if payload_size >= 4 {
        (cases.payload_cases, empty_case)
    } else {
        let bits = payload_size * 8;
        (
            cases.payload_cases + (empty_case >> bits),
            empty_case & ((1u32 << bits) - 1),
        )
    };
    unsafe {
        write_small_uint(enum_value.add(payload_size), tag_bytes, tag);
        if payload_size > 0 {
            std::ptr::write_bytes(enum_value, 0, payload_size);
            write_small_uint(enum_value, payload_size, payload_value);
        }
    }
}

/// `getEnumTagSinglePayload` witness of a multi-payload enum: unused tag values are spare.
pub(super) extern "C" fn multi_payload_get_enum_tag_single_payload(
    enum_value: *const u8,
    empty_cases: u32,
    enum_type: *const Metadata,
) -> u32 {
    get_enum_tag_single_payload_generic(enum_value, empty_cases, enum_type, multi_payload_get_extra_inhabitant)
}

/// `storeEnumTagSinglePayload` witness of a multi-payload enum.
pub(super) extern "C" fn multi_payload_store_enum_tag_single_payload(
    enum_value: *mut u8,
    which_case: u32,
    empty_cases: u32,
    enum_type: *const Metadata,
) {
    store_enum_tag_single_payload_generic(
        enum_value,
        which_case,
        empty_cases,
        enum_type,
        multi_payload_store_extra_inhabitant,
    );
}

extern "C" fn multi_payload_get_extra_inhabitant(value: *const u8, count: u32, enum_type: *const Metadata) -> u32 {
    let cases = enum_cases(enum_type);
    let Some((payload_size, tag_bytes)) = multi_payload_layout(enum_type, &cases) else {
        return 0;
    };
    let mut tag = unsafe { read_small_uint(value.add(payload_size), tag_bytes) };
    if tag_bytes < 4 {
        tag |= u32::MAX << (tag_bytes * 8);
    }
    let index = !tag;
    if index >= count {
        0
    } else {
        index + 1
    }
}

extern "C" fn multi_payload_store_extra_inhabitant(
    value: *mut u8,
    which_case: u32,
    _count: u32,
    enum_type: *const Metadata,
) {
    let cases = enum_cases(enum_type);
    if let Some((payload_size, tag_bytes)) = multi_payload_layout(enum_type, &cases) {
        unsafe { write_small_uint(value.add(payload_size), tag_bytes, !(which_case - 1)) };
    }
}

extern "C" fn default_get_extra_inhabitant(
    value: *const u8,
    _extra_inhabitants: u32,
    type_metadata: *const Metadata,
) -> u32 {
    let witness = unsafe { value_witness_table(type_metadata) };
    if witness.is_null() || unsafe { (*witness).extra_inhabitant_count } == 0 {
        return 0;
    }
    let word = unsafe { *(value as *const usize) };
    if word < unsafe { (*witness).extra_inhabitant_count } as usize {
        (word as u32) + 1
    } else {
        0
    }
}

extern "C" fn default_store_extra_inhabitant(
    value: *mut u8,
    which_case: u32,
    _extra_inhabitants: u32,
    _type_metadata: *const Metadata,
) {
    if which_case > 0 {
        unsafe { *(value as *mut usize) = (which_case - 1) as usize };
    }
}

unsafe fn read_small_uint(address: *const u8, byte_count: usize) -> u32 {
    let mut result = 0u32;
    for index in 0..byte_count.min(4) {
        result |= u32::from(*address.add(index)) << (index * 8);
    }
    result
}

unsafe fn write_small_uint(address: *mut u8, byte_count: usize, value: u32) {
    for index in 0..byte_count.min(4) {
        *address.add(index) = ((value >> (index * 8)) & 0xFF) as u8;
    }
}
