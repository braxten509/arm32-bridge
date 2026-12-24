//! Swift 5 class, struct, and enum metadata layout initialization.
//!
//! Used by `super::register` to implement `swift_initClassMetadata2`, `swift_updateClassMetadata2`,
//! `swift_initStructMetadata`, and `swift_initEnumMetadata*`.
//!
//! Uses `super` ABI helpers, `super::{enum_tags, value_witnesses}`, and
//! `crate::loader::symbols::{leak, lookup, Registry}`.
//!
//! Main parts, in order: table sizes, registration, class/struct/enum layout initializers,
//! and private layout update helpers.

use crate::loader::symbols::{leak, lookup, Registry};

use super::enum_tags::{
    enum_cases, enum_tag_counts, extra_tag_byte_count, multi_payload_get_enum_tag_single_payload,
    multi_payload_store_enum_tag_single_payload,
};
use super::value_witnesses::pod_value_witness_table;
use super::{
    align_up, is_swift_metadata, mark_swift_class_metadata, non_inline_flag, value_witness_table, Metadata,
    MetadataResponse, TypeLayout, ValueWitnessTable, CLASS_INSTANCE_ALIGN_OFFSET, CLASS_INSTANCE_SIZE_OFFSET,
    CLASS_SUPERCLASS_OFFSET, HEAP_OBJECT_HEADER_SIZE, METADATA_VALUE_WITNESS_OFFSET, POINTER_SIZE, VWT_ALIGNMENT_MASK,
    VWT_HAS_ENUM_WITNESSES, VWT_IS_NON_BITWISE_TAKABLE, VWT_IS_NON_POD,
};

/// Words in a value witness table: eight functions, size, stride, and the flags pair.
const WITNESS_TABLE_WORDS: usize = 11;
/// An enum's table adds `getEnumTag`, the projection, and the injection witness.
const ENUM_WITNESS_TABLE_WORDS: usize = 14;
/// Word index of `getEnumTagSinglePayload` in a value witness table.
const GET_SINGLE_PAYLOAD_WORD: usize = 6;
/// Word index of `storeEnumTagSinglePayload` in a value witness table.
const STORE_SINGLE_PAYLOAD_WORD: usize = 7;
/// Most spare values a value witness table may claim.
const MAXIMUM_EXTRA_INHABITANTS: u64 = 0x7FFF_FFFF;

/// A computed type layout to publish in a metadata's value witness table.
struct Layout {
    size: usize,
    align_mask: usize,
    is_non_pod: bool,
    is_non_bitwise: bool,
    extra_inhabitants: u32,
}

/// Registers class, struct, and enum metadata layout initializers.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_initClassMetadata2", init_class_metadata_two as usize);
    registry.function("swift_updateClassMetadata2", init_class_metadata_two as usize);
    registry.function("swift_initStructMetadata", init_struct_metadata as usize);
    registry.function(
        "swift_initEnumMetadataSingleCase",
        init_enum_metadata_single_case as usize,
    );
    registry.function(
        "swift_initEnumMetadataSinglePayload",
        init_enum_metadata_single_payload as usize,
    );
    registry.function(
        "swift_initEnumMetadataMultiPayload",
        init_enum_metadata_multi_payload as usize,
    );
}

// ----- Class, struct, and enum metadata layout initializers -----

/// Places a class's own fields after its superclass; returns "no dependency" (two zero words).
extern "C" fn init_class_metadata_two(
    self_metadata: *mut Metadata,
    _flags: usize,
    field_count: usize,
    field_types: *const *const TypeLayout,
    field_offsets: *mut usize,
) -> MetadataResponse {
    if self_metadata.is_null() {
        return MetadataResponse::complete(std::ptr::null());
    }
    mark_swift_class_metadata(self_metadata as usize);
    let superclass = unsafe { *((self_metadata as usize + CLASS_SUPERCLASS_OFFSET) as *const usize) };
    let (mut offset, mut align_mask) = superclass_extent(superclass);
    for index in 0..field_count {
        let field = field_layout(field_types, index);
        let field_align = (field.flags & VWT_ALIGNMENT_MASK) as usize;
        offset = align_up(offset, field_align);
        if !field_offsets.is_null() {
            unsafe { *field_offsets.add(index) = offset };
        }
        offset = offset.saturating_add(field.size);
        align_mask = align_mask.max(field_align);
    }
    unsafe {
        *((self_metadata as usize + CLASS_INSTANCE_SIZE_OFFSET) as *mut u32) = offset as u32;
        *((self_metadata as usize + CLASS_INSTANCE_ALIGN_OFFSET) as *mut u16) = align_mask as u16;
    }
    MetadataResponse::complete(std::ptr::null())
}

extern "C" fn init_struct_metadata(
    self_metadata: *mut Metadata,
    _layout_flags: usize,
    field_count: usize,
    field_types: *const *const TypeLayout,
    field_offsets: *mut u32,
) {
    if self_metadata.is_null() {
        return;
    }
    let mut offset = 0usize;
    let mut layout = Layout {
        size: 0,
        align_mask: 0,
        is_non_pod: false,
        is_non_bitwise: false,
        extra_inhabitants: 0,
    };
    for index in 0..field_count {
        let field = field_layout(field_types, index);
        let field_align = (field.flags & VWT_ALIGNMENT_MASK) as usize;
        offset = align_up(offset, field_align);
        if !field_offsets.is_null() {
            unsafe { *field_offsets.add(index) = offset as u32 };
        }
        offset = offset.saturating_add(field.size);
        layout.align_mask = layout.align_mask.max(field_align);
        layout.is_non_pod |= field.flags & VWT_IS_NON_POD != 0;
        layout.is_non_bitwise |= field.flags & VWT_IS_NON_BITWISE_TAKABLE != 0;
        // The struct lends out the spare values of its roomiest field.
        layout.extra_inhabitants = layout.extra_inhabitants.max(field.extra_inhabitant_count);
    }
    layout.size = offset;
    publish_layout(self_metadata, &layout, WITNESS_TABLE_WORDS);
}

extern "C" fn init_enum_metadata_single_case(
    self_metadata: *mut Metadata,
    _layout_flags: usize,
    payload_layout: *const TypeLayout,
) {
    if self_metadata.is_null() || payload_layout.is_null() {
        return;
    }
    let payload = unsafe { *payload_layout };
    let layout = Layout {
        size: payload.size,
        align_mask: (payload.flags & VWT_ALIGNMENT_MASK) as usize,
        is_non_pod: payload.flags & VWT_IS_NON_POD != 0,
        is_non_bitwise: payload.flags & VWT_IS_NON_BITWISE_TAKABLE != 0,
        extra_inhabitants: payload.extra_inhabitant_count,
    };
    publish_layout(self_metadata, &layout, ENUM_WITNESS_TABLE_WORDS);
}

extern "C" fn init_enum_metadata_single_payload(
    self_metadata: *mut Metadata,
    _layout_flags: usize,
    payload_layout: *const TypeLayout,
    empty_cases: u32,
) {
    if self_metadata.is_null() || payload_layout.is_null() {
        return;
    }
    let payload = unsafe { *payload_layout };
    let extra_cases = empty_cases.saturating_sub(payload.extra_inhabitant_count);
    let layout = Layout {
        size: payload
            .size
            .saturating_add(extra_tag_byte_count(payload.size, extra_cases)),
        align_mask: (payload.flags & VWT_ALIGNMENT_MASK) as usize,
        is_non_pod: payload.flags & VWT_IS_NON_POD != 0,
        is_non_bitwise: payload.flags & VWT_IS_NON_BITWISE_TAKABLE != 0,
        extra_inhabitants: payload.extra_inhabitant_count.saturating_sub(empty_cases),
    };
    publish_layout(self_metadata, &layout, ENUM_WITNESS_TABLE_WORDS);
}

extern "C" fn init_enum_metadata_multi_payload(
    self_metadata: *mut Metadata,
    _layout_flags: usize,
    payload_count: usize,
    payload_layouts: *const *const TypeLayout,
) {
    if self_metadata.is_null() {
        return;
    }
    let mut payload_size = 0usize;
    let mut align_mask = 0usize;
    let mut is_non_pod = false;
    let mut is_non_bitwise = false;
    for index in 0..payload_count {
        let payload = field_layout(payload_layouts, index);
        payload_size = payload_size.max(payload.size);
        align_mask |= (payload.flags & VWT_ALIGNMENT_MASK) as usize;
        is_non_pod |= payload.flags & VWT_IS_NON_POD != 0;
        is_non_bitwise |= payload.flags & VWT_IS_NON_BITWISE_TAKABLE != 0;
    }
    let cases = enum_cases(self_metadata);
    if cases.payload_size_offset != 0 {
        unsafe { *(self_metadata as *mut usize).add(cases.payload_size_offset) = payload_size };
    }
    let (tags, tag_bytes) = enum_tag_counts(payload_size, cases.empty_cases, payload_count as u32);
    let spare_tags = if tag_bytes >= 4 {
        MAXIMUM_EXTRA_INHABITANTS
    } else {
        (1u64 << (tag_bytes * 8)).saturating_sub(tags)
    };
    let layout = Layout {
        size: payload_size.saturating_add(tag_bytes),
        align_mask,
        is_non_pod,
        is_non_bitwise,
        extra_inhabitants: spare_tags.min(MAXIMUM_EXTRA_INHABITANTS) as u32,
    };
    let table = publish_layout(self_metadata, &layout, ENUM_WITNESS_TABLE_WORDS);
    if !table.is_null() {
        // The compiler leaves these two for the runtime on multi-payload enums.
        unsafe {
            *table.add(GET_SINGLE_PAYLOAD_WORD) = multi_payload_get_enum_tag_single_payload as usize;
            *table.add(STORE_SINGLE_PAYLOAD_WORD) = multi_payload_store_enum_tag_single_payload as usize;
        }
    }
}

// ----- Private helpers -----

fn field_layout(table: *const *const TypeLayout, index: usize) -> TypeLayout {
    let entry = if table.is_null() {
        std::ptr::null()
    } else {
        unsafe { *table.add(index) }
    };
    if entry.is_null() {
        TypeLayout {
            size: 0,
            stride: 1,
            flags: 0,
            extra_inhabitant_count: 0,
        }
    } else {
        unsafe { *entry }
    }
}

/// Where a subclass's fields start, and the alignment mask it inherits.
fn superclass_extent(superclass: usize) -> (usize, usize) {
    if superclass == 0 {
        return (HEAP_OBJECT_HEADER_SIZE, POINTER_SIZE - 1);
    }
    if is_swift_metadata(superclass) {
        let size = unsafe { *((superclass + CLASS_INSTANCE_SIZE_OFFSET) as *const u32) };
        let align_mask = unsafe { *((superclass + CLASS_INSTANCE_ALIGN_OFFSET) as *const u16) };
        return (size as usize, (align_mask as usize).max(POINTER_SIZE - 1));
    }
    // An Objective-C superclass keeps its size in its own class record.
    let size = lookup("class_getInstanceSize").map_or(HEAP_OBJECT_HEADER_SIZE, |(address, _)| {
        let instance_size: extern "C" fn(usize) -> usize = unsafe { std::mem::transmute(address) };
        instance_size(superclass)
    });
    (size, POINTER_SIZE - 1)
}

/// Gives the metadata a writable copy of its value witness table holding `layout`.
///
/// Returns the new table's words, which keep the compiler's witness functions.
fn publish_layout(type_metadata: *mut Metadata, layout: &Layout, words: usize) -> *mut usize {
    let size = layout.size;
    let stride = if size == 0 {
        1
    } else {
        align_up(size, layout.align_mask)
    };
    let mut flags = layout.align_mask as u32 & VWT_ALIGNMENT_MASK;
    if layout.is_non_pod {
        flags |= VWT_IS_NON_POD;
    }
    if layout.is_non_bitwise {
        flags |= VWT_IS_NON_BITWISE_TAKABLE;
    }
    flags |= non_inline_flag(size, layout.align_mask, layout.is_non_bitwise);
    if words == ENUM_WITNESS_TABLE_WORDS {
        flags |= VWT_HAS_ENUM_WITNESSES;
    }
    let existing = unsafe { value_witness_table(type_metadata) };
    let updated = if existing.is_null() {
        pod_value_witness_table(size, layout.align_mask, layout.extra_inhabitants) as *mut usize
    } else {
        let mut copy = [0usize; ENUM_WITNESS_TABLE_WORDS];
        unsafe { std::ptr::copy_nonoverlapping(existing as *const usize, copy.as_mut_ptr(), words) };
        let copy = leak(copy) as *mut usize;
        let table = unsafe { &mut *(copy as *mut ValueWitnessTable) };
        table.size = size;
        table.stride = stride;
        table.flags = flags;
        table.extra_inhabitant_count = layout.extra_inhabitants;
        copy
    };
    unsafe {
        *((type_metadata as *mut u8).offset(METADATA_VALUE_WITNESS_OFFSET) as *mut *mut usize) = updated;
    }
    if existing.is_null() {
        std::ptr::null_mut()
    } else {
        updated
    }
}
