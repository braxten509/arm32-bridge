//! Swift 5 canonical `ValueWitnessTable` builders for POD, reference, tuple, function, and existential types.
//!
//! Used by `super::{composite_metadata, metadata, metadata_layout}` to provide real Swift 5
//! value witness tables for dynamically synthesized and laid-out metadata.
//!
//! Uses `super` ABI layouts, `super::{composite_metadata, enum_tags, heap_object}`,
//! `crate::loader::symbols::leak`, and `rustc_hash`.
//!
//! Main parts, in order: layout constants, witness table builders (POD, `Bool`, reference,
//! tuple, thick function, class existential, opaque existential), and private witness callbacks.

use std::sync::{Mutex, OnceLock};

use rustc_hash::FxHashMap as HashMap;

use crate::loader::symbols::leak;

use super::composite_metadata::{TupleElement, TupleTypeMetadata};
use super::enum_tags::{
    generic_get_enum_tag_single_payload, generic_store_enum_tag_single_payload, get_enum_tag_single_payload_generic,
    store_enum_tag_single_payload_generic,
};
use super::heap_object::{release_single, retain_single, unknown_object_release_single, unknown_object_retain_single};
use super::{
    align_up, non_inline_flag, value_witness_table, HeapObject, Metadata, ValueWitnessTable,
    EXISTENTIAL_INLINE_BUFFER_SIZE, HEAP_OBJECT_HEADER_SIZE, POINTER_SIZE, VWT_ALIGNMENT_MASK, VWT_IS_NON_INLINE,
    VWT_IS_NON_POD,
};

/// Pointer extra inhabitants on 64-bit Darwin (the zero page holds no objects).
pub(super) const POINTER_EXTRA_INHABITANTS: u32 = 0x7FFF_FFFF;
/// The unused byte values of a `Bool` (2 through 255).
const BOOL_EXTRA_INHABITANTS: u32 = 254;

static POD_WITNESS_CACHE: OnceLock<Mutex<HashMap<(usize, usize, u32), usize>>> = OnceLock::new();

/// Returns a cached POD `ValueWitnessTable` for a value with the given layout parameters.
pub(super) fn pod_value_witness_table(
    size: usize,
    align_mask: usize,
    extra_inhabitants: u32,
) -> *const ValueWitnessTable {
    let cache = POD_WITNESS_CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    let key = (size, align_mask, extra_inhabitants);
    if let Some(&existing) = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key) {
        return existing as *const ValueWitnessTable;
    }
    let stride = if size == 0 { 1 } else { align_up(size, align_mask) };
    let non_inline = non_inline_flag(size, align_mask, false);
    let table = leak(ValueWitnessTable {
        initialize_buffer_with_copy_of_buffer: init_buffer_with_copy,
        destroy: pod_destroy,
        initialize_with_copy: pod_copy,
        assign_with_copy: pod_copy,
        initialize_with_take: pod_copy,
        assign_with_take: pod_copy,
        get_enum_tag_single_payload: generic_get_enum_tag_single_payload,
        store_enum_tag_single_payload: generic_store_enum_tag_single_payload,
        size,
        stride,
        flags: (align_mask as u32 & VWT_ALIGNMENT_MASK) | non_inline,
        extra_inhabitant_count: extra_inhabitants,
    });
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard.entry(key).or_insert(table) as *const ValueWitnessTable
}

/// Returns the `ValueWitnessTable` of `Bool`, whose spare byte values encode enum cases.
pub(super) fn bool_value_witness_table() -> *const ValueWitnessTable {
    static TABLE: OnceLock<usize> = OnceLock::new();
    *TABLE.get_or_init(|| {
        leak(ValueWitnessTable {
            initialize_buffer_with_copy_of_buffer: init_buffer_with_copy,
            destroy: pod_destroy,
            initialize_with_copy: pod_copy,
            assign_with_copy: pod_copy,
            initialize_with_take: pod_copy,
            assign_with_take: pod_copy,
            get_enum_tag_single_payload: bool_get_enum_tag_single_payload,
            store_enum_tag_single_payload: bool_store_enum_tag_single_payload,
            size: 1,
            stride: 1,
            flags: 0,
            extra_inhabitant_count: BOOL_EXTRA_INHABITANTS,
        })
    }) as *const ValueWitnessTable
}

/// Returns a canonical `ValueWitnessTable` for an 8-byte retained object reference.
pub(super) fn reference_value_witness_table() -> *const ValueWitnessTable {
    static TABLE: OnceLock<usize> = OnceLock::new();
    *TABLE.get_or_init(|| {
        leak(ValueWitnessTable {
            initialize_buffer_with_copy_of_buffer: init_buffer_with_copy,
            destroy: reference_destroy,
            initialize_with_copy: reference_copy_init,
            assign_with_copy: reference_copy_assign,
            initialize_with_take: reference_take_init,
            assign_with_take: reference_take_assign,
            get_enum_tag_single_payload: generic_get_enum_tag_single_payload,
            store_enum_tag_single_payload: generic_store_enum_tag_single_payload,
            size: POINTER_SIZE,
            stride: POINTER_SIZE,
            flags: ((POINTER_SIZE - 1) as u32) | VWT_IS_NON_POD,
            extra_inhabitant_count: POINTER_EXTRA_INHABITANTS,
        })
    }) as *const ValueWitnessTable
}

/// Allocates a `ValueWitnessTable` for a non-POD tuple of `(size, stride, align_mask)`.
pub(super) fn tuple_value_witness_table(
    size: usize,
    stride: usize,
    align_mask: usize,
    is_non_bitwise_takable: bool,
) -> *const ValueWitnessTable {
    let non_inline = non_inline_flag(size, align_mask, is_non_bitwise_takable);
    let non_bitwise = if is_non_bitwise_takable {
        super::VWT_IS_NON_BITWISE_TAKABLE
    } else {
        0
    };
    leak(ValueWitnessTable {
        initialize_buffer_with_copy_of_buffer: init_buffer_with_copy,
        destroy: tuple_destroy,
        initialize_with_copy: tuple_copy_init,
        assign_with_copy: tuple_copy_assign,
        initialize_with_take: tuple_take_init,
        assign_with_take: tuple_take_assign,
        get_enum_tag_single_payload: generic_get_enum_tag_single_payload,
        store_enum_tag_single_payload: generic_store_enum_tag_single_payload,
        size,
        stride,
        flags: (align_mask as u32 & VWT_ALIGNMENT_MASK) | VWT_IS_NON_POD | non_inline | non_bitwise,
        extra_inhabitant_count: 0,
    }) as *const ValueWitnessTable
}

/// Returns the canonical `ValueWitnessTable` for a 16-byte thick Swift function `(fn_ptr, context)`.
pub(super) fn thick_function_value_witness_table() -> *const ValueWitnessTable {
    static TABLE: OnceLock<usize> = OnceLock::new();
    *TABLE.get_or_init(|| {
        leak(ValueWitnessTable {
            initialize_buffer_with_copy_of_buffer: init_buffer_with_copy,
            destroy: thick_function_destroy,
            initialize_with_copy: thick_function_copy_init,
            assign_with_copy: thick_function_copy_assign,
            initialize_with_take: thick_function_take_init,
            assign_with_take: thick_function_take_assign,
            get_enum_tag_single_payload: generic_get_enum_tag_single_payload,
            store_enum_tag_single_payload: generic_store_enum_tag_single_payload,
            size: 2 * POINTER_SIZE,
            stride: 2 * POINTER_SIZE,
            flags: ((POINTER_SIZE - 1) as u32) | VWT_IS_NON_POD,
            extra_inhabitant_count: POINTER_EXTRA_INHABITANTS,
        })
    }) as *const ValueWitnessTable
}

/// Returns a cached `ValueWitnessTable` for a class-constrained existential with `protocol_count` tables.
pub(super) fn class_existential_value_witness_table(protocol_count: usize) -> *const ValueWitnessTable {
    static CACHE: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    if let Some(&existing) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&protocol_count)
    {
        return existing as *const ValueWitnessTable;
    }
    let size = (1 + protocol_count) * POINTER_SIZE;
    let non_inline = if size > EXISTENTIAL_INLINE_BUFFER_SIZE {
        VWT_IS_NON_INLINE
    } else {
        0
    };
    let table = leak(ValueWitnessTable {
        initialize_buffer_with_copy_of_buffer: init_buffer_with_copy,
        destroy: reference_destroy,
        initialize_with_copy: class_existential_copy_init,
        assign_with_copy: class_existential_copy_assign,
        initialize_with_take: pod_copy,
        assign_with_take: class_existential_take_assign,
        get_enum_tag_single_payload: generic_get_enum_tag_single_payload,
        store_enum_tag_single_payload: generic_store_enum_tag_single_payload,
        size,
        stride: size,
        flags: ((POINTER_SIZE - 1) as u32) | VWT_IS_NON_POD | non_inline,
        extra_inhabitant_count: POINTER_EXTRA_INHABITANTS,
    });
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard.entry(protocol_count).or_insert(table) as *const ValueWitnessTable
}

/// Returns a cached `ValueWitnessTable` for an opaque existential with `protocol_count` witness tables.
pub(super) fn opaque_existential_value_witness_table(protocol_count: usize) -> *const ValueWitnessTable {
    static CACHE: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    if let Some(&existing) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&protocol_count)
    {
        return existing as *const ValueWitnessTable;
    }
    let size = EXISTENTIAL_INLINE_BUFFER_SIZE + (1 + protocol_count) * POINTER_SIZE;
    let table = leak(ValueWitnessTable {
        initialize_buffer_with_copy_of_buffer: init_buffer_with_copy,
        destroy: opaque_existential_destroy,
        initialize_with_copy: opaque_existential_copy_init,
        assign_with_copy: opaque_existential_copy_assign,
        initialize_with_take: opaque_existential_take_init,
        assign_with_take: opaque_existential_take_assign,
        get_enum_tag_single_payload: generic_get_enum_tag_single_payload,
        store_enum_tag_single_payload: generic_store_enum_tag_single_payload,
        size,
        stride: size,
        flags: ((POINTER_SIZE - 1) as u32) | VWT_IS_NON_POD | VWT_IS_NON_INLINE,
        extra_inhabitant_count: 0,
    });
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard.entry(protocol_count).or_insert(table) as *const ValueWitnessTable
}

// ----- Private witness callbacks -----

/// Copies a value into a 3-word buffer; a value too big for it shares its box.
extern "C" fn init_buffer_with_copy(destination: *mut u8, source: *mut u8, type_metadata: *const Metadata) -> *mut u8 {
    let witness = unsafe { value_witness_table(type_metadata) };
    if witness.is_null() {
        return destination;
    }
    let flags = unsafe { (*witness).flags };
    if flags & VWT_IS_NON_INLINE == 0 {
        unsafe { ((*witness).initialize_with_copy)(destination, source, type_metadata) };
        return destination;
    }
    let source_box = unsafe { *(source as *const *mut HeapObject) };
    retain_single(source_box);
    unsafe { *(destination as *mut *mut HeapObject) = source_box };
    let align_mask = (flags & VWT_ALIGNMENT_MASK) as usize;
    unsafe { (source_box as *mut u8).add(align_up(HEAP_OBJECT_HEADER_SIZE, align_mask)) }
}

extern "C" fn bool_get_enum_tag_single_payload(
    enum_value: *const u8,
    empty_cases: u32,
    type_metadata: *const Metadata,
) -> u32 {
    get_enum_tag_single_payload_generic(enum_value, empty_cases, type_metadata, bool_get_extra_inhabitant)
}

extern "C" fn bool_store_enum_tag_single_payload(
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
        bool_store_extra_inhabitant,
    );
}

extern "C" fn bool_get_extra_inhabitant(value: *const u8, _count: u32, _type_metadata: *const Metadata) -> u32 {
    let byte = unsafe { *value };
    u32::from(byte.saturating_sub(1))
}

extern "C" fn bool_store_extra_inhabitant(
    value: *mut u8,
    which_case: u32,
    _count: u32,
    _type_metadata: *const Metadata,
) {
    unsafe { *value = (which_case + 1) as u8 };
}

extern "C" fn pod_destroy(_value: *mut u8, _type_metadata: *const Metadata) {}

extern "C" fn pod_copy(destination: *mut u8, source: *mut u8, type_metadata: *const Metadata) -> *mut u8 {
    let witness = unsafe { value_witness_table(type_metadata) };
    if !witness.is_null() && destination != source {
        let size = unsafe { (*witness).size };
        if size > 0 {
            unsafe { std::ptr::copy(source, destination, size) };
        }
    }
    destination
}

extern "C" fn reference_destroy(value: *mut u8, _type_metadata: *const Metadata) {
    if !value.is_null() {
        unknown_object_release_single(unsafe { *(value as *const usize) });
    }
}

extern "C" fn reference_copy_init(destination: *mut u8, source: *mut u8, _type_metadata: *const Metadata) -> *mut u8 {
    let object = unsafe { *(source as *const usize) };
    unknown_object_retain_single(object);
    unsafe { *(destination as *mut usize) = object };
    destination
}

extern "C" fn reference_copy_assign(destination: *mut u8, source: *mut u8, _type_metadata: *const Metadata) -> *mut u8 {
    let fresh = unsafe { *(source as *const usize) };
    unknown_object_retain_single(fresh);
    let previous = unsafe { std::mem::replace(&mut *(destination as *mut usize), fresh) };
    unknown_object_release_single(previous);
    destination
}

extern "C" fn reference_take_init(destination: *mut u8, source: *mut u8, _type_metadata: *const Metadata) -> *mut u8 {
    unsafe { *(destination as *mut usize) = *(source as *const usize) };
    destination
}

extern "C" fn reference_take_assign(destination: *mut u8, source: *mut u8, _type_metadata: *const Metadata) -> *mut u8 {
    if destination != source {
        let fresh = unsafe { *(source as *const usize) };
        let previous = unsafe { std::mem::replace(&mut *(destination as *mut usize), fresh) };
        unknown_object_release_single(previous);
    }
    destination
}

fn tuple_elements(type_metadata: *const Metadata) -> &'static [TupleElement] {
    let header = unsafe { &*(type_metadata as *const TupleTypeMetadata) };
    let first =
        unsafe { (type_metadata as *const u8).add(std::mem::size_of::<TupleTypeMetadata>()) as *const TupleElement };
    unsafe { std::slice::from_raw_parts(first, header.element_count) }
}

extern "C" fn tuple_destroy(value: *mut u8, type_metadata: *const Metadata) {
    for element in tuple_elements(type_metadata) {
        let witness = unsafe { value_witness_table(element.element_type) };
        if !witness.is_null() {
            unsafe { ((*witness).destroy)(value.add(element.offset), element.element_type) };
        }
    }
}

extern "C" fn tuple_copy_init(destination: *mut u8, source: *mut u8, type_metadata: *const Metadata) -> *mut u8 {
    for element in tuple_elements(type_metadata) {
        let witness = unsafe { value_witness_table(element.element_type) };
        if !witness.is_null() {
            unsafe {
                ((*witness).initialize_with_copy)(
                    destination.add(element.offset),
                    source.add(element.offset),
                    element.element_type,
                );
            }
        }
    }
    destination
}

extern "C" fn tuple_copy_assign(destination: *mut u8, source: *mut u8, type_metadata: *const Metadata) -> *mut u8 {
    for element in tuple_elements(type_metadata) {
        let witness = unsafe { value_witness_table(element.element_type) };
        if !witness.is_null() {
            unsafe {
                ((*witness).assign_with_copy)(
                    destination.add(element.offset),
                    source.add(element.offset),
                    element.element_type,
                );
            }
        }
    }
    destination
}

extern "C" fn tuple_take_init(destination: *mut u8, source: *mut u8, type_metadata: *const Metadata) -> *mut u8 {
    for element in tuple_elements(type_metadata) {
        let witness = unsafe { value_witness_table(element.element_type) };
        if !witness.is_null() {
            unsafe {
                ((*witness).initialize_with_take)(
                    destination.add(element.offset),
                    source.add(element.offset),
                    element.element_type,
                );
            }
        }
    }
    destination
}

extern "C" fn tuple_take_assign(destination: *mut u8, source: *mut u8, type_metadata: *const Metadata) -> *mut u8 {
    for element in tuple_elements(type_metadata) {
        let witness = unsafe { value_witness_table(element.element_type) };
        if !witness.is_null() {
            unsafe {
                ((*witness).assign_with_take)(
                    destination.add(element.offset),
                    source.add(element.offset),
                    element.element_type,
                );
            }
        }
    }
    destination
}

extern "C" fn thick_function_destroy(value: *mut u8, _type_metadata: *const Metadata) {
    let context = unsafe { *(value.add(POINTER_SIZE) as *const *mut HeapObject) };
    release_single(context);
}

extern "C" fn thick_function_copy_init(
    destination: *mut u8,
    source: *mut u8,
    _type_metadata: *const Metadata,
) -> *mut u8 {
    let pair = unsafe { *(source as *const [usize; 2]) };
    retain_single(pair[1] as *mut HeapObject);
    unsafe { *(destination as *mut [usize; 2]) = pair };
    destination
}

extern "C" fn thick_function_copy_assign(
    destination: *mut u8,
    source: *mut u8,
    _type_metadata: *const Metadata,
) -> *mut u8 {
    let fresh = unsafe { *(source as *const [usize; 2]) };
    retain_single(fresh[1] as *mut HeapObject);
    let previous = unsafe { std::mem::replace(&mut *(destination as *mut [usize; 2]), fresh) };
    release_single(previous[1] as *mut HeapObject);
    destination
}

extern "C" fn thick_function_take_init(
    destination: *mut u8,
    source: *mut u8,
    _type_metadata: *const Metadata,
) -> *mut u8 {
    unsafe { *(destination as *mut [usize; 2]) = *(source as *const [usize; 2]) };
    destination
}

extern "C" fn thick_function_take_assign(
    destination: *mut u8,
    source: *mut u8,
    _type_metadata: *const Metadata,
) -> *mut u8 {
    if destination != source {
        let fresh = unsafe { *(source as *const [usize; 2]) };
        let previous = unsafe { std::mem::replace(&mut *(destination as *mut [usize; 2]), fresh) };
        release_single(previous[1] as *mut HeapObject);
    }
    destination
}

extern "C" fn class_existential_copy_init(
    destination: *mut u8,
    source: *mut u8,
    type_metadata: *const Metadata,
) -> *mut u8 {
    let witness = unsafe { value_witness_table(type_metadata) };
    let size = unsafe { (*witness).size };
    let object = unsafe { *(source as *const usize) };
    unknown_object_retain_single(object);
    unsafe { std::ptr::copy(source, destination, size) };
    destination
}

extern "C" fn class_existential_copy_assign(
    destination: *mut u8,
    source: *mut u8,
    type_metadata: *const Metadata,
) -> *mut u8 {
    let witness = unsafe { value_witness_table(type_metadata) };
    let size = unsafe { (*witness).size };
    let fresh = unsafe { *(source as *const usize) };
    let previous = unsafe { *(destination as *const usize) };
    unknown_object_retain_single(fresh);
    unsafe { std::ptr::copy(source, destination, size) };
    unknown_object_release_single(previous);
    destination
}

extern "C" fn class_existential_take_assign(
    destination: *mut u8,
    source: *mut u8,
    type_metadata: *const Metadata,
) -> *mut u8 {
    if destination != source {
        let witness = unsafe { value_witness_table(type_metadata) };
        let size = unsafe { (*witness).size };
        let previous = unsafe { *(destination as *const usize) };
        unsafe { std::ptr::copy(source, destination, size) };
        unknown_object_release_single(previous);
    }
    destination
}

extern "C" fn opaque_existential_destroy(value: *mut u8, _type_metadata: *const Metadata) {
    let dynamic_type = unsafe { *(value.add(EXISTENTIAL_INLINE_BUFFER_SIZE) as *const *const Metadata) };
    let witness = unsafe { value_witness_table(dynamic_type) };
    if witness.is_null() {
        return;
    }
    if unsafe { (*witness).flags } & VWT_IS_NON_INLINE != 0 {
        let boxed = unsafe { *(value as *const *mut HeapObject) };
        release_single(boxed);
    } else {
        unsafe { ((*witness).destroy)(value, dynamic_type) };
    }
}

extern "C" fn opaque_existential_copy_init(
    destination: *mut u8,
    source: *mut u8,
    type_metadata: *const Metadata,
) -> *mut u8 {
    let container_size = unsafe { (*value_witness_table(type_metadata)).size };
    let dynamic_type = unsafe { *(source.add(EXISTENTIAL_INLINE_BUFFER_SIZE) as *const *const Metadata) };
    let tail_bytes = container_size - EXISTENTIAL_INLINE_BUFFER_SIZE;
    unsafe {
        std::ptr::copy(
            source.add(EXISTENTIAL_INLINE_BUFFER_SIZE),
            destination.add(EXISTENTIAL_INLINE_BUFFER_SIZE),
            tail_bytes,
        );
    }
    let witness = unsafe { value_witness_table(dynamic_type) };
    if !witness.is_null() {
        unsafe { ((*witness).initialize_buffer_with_copy_of_buffer)(destination, source, dynamic_type) };
    }
    destination
}

extern "C" fn opaque_existential_copy_assign(
    destination: *mut u8,
    source: *mut u8,
    type_metadata: *const Metadata,
) -> *mut u8 {
    if destination != source {
        opaque_existential_destroy(destination, type_metadata);
        opaque_existential_copy_init(destination, source, type_metadata);
    }
    destination
}

extern "C" fn opaque_existential_take_init(
    destination: *mut u8,
    source: *mut u8,
    type_metadata: *const Metadata,
) -> *mut u8 {
    let container_size = unsafe { (*value_witness_table(type_metadata)).size };
    let dynamic_type = unsafe { *(source.add(EXISTENTIAL_INLINE_BUFFER_SIZE) as *const *const Metadata) };
    let tail_bytes = container_size - EXISTENTIAL_INLINE_BUFFER_SIZE;
    unsafe {
        std::ptr::copy(
            source.add(EXISTENTIAL_INLINE_BUFFER_SIZE),
            destination.add(EXISTENTIAL_INLINE_BUFFER_SIZE),
            tail_bytes,
        );
    }
    let witness = unsafe { value_witness_table(dynamic_type) };
    if witness.is_null() || unsafe { (*witness).flags } & VWT_IS_NON_INLINE != 0 {
        unsafe { std::ptr::copy(source, destination, EXISTENTIAL_INLINE_BUFFER_SIZE) };
    } else {
        unsafe { ((*witness).initialize_with_take)(destination, source, dynamic_type) };
    }
    destination
}

extern "C" fn opaque_existential_take_assign(
    destination: *mut u8,
    source: *mut u8,
    type_metadata: *const Metadata,
) -> *mut u8 {
    if destination != source {
        opaque_existential_destroy(destination, type_metadata);
        opaque_existential_take_init(destination, source, type_metadata);
    }
    destination
}
