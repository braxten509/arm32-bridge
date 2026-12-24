//! Swift 5 composite type metadata constructors: tuples, functions, metatypes, and existentials.
//!
//! Used by `super::register`, `super::{casting, metadata, type_names}` to construct and cache
//! tuple, function, metatype, existential, existential-metatype, ObjC-class-wrapper, and
//! foreign-type metadata records.
//!
//! Uses `super` ABI helpers, `super::value_witnesses` for witness table builders,
//! `crate::loader::symbols::{leak, Registry}`, and `rustc_hash`.
//!
//! Main parts, in order: flag constants, composite metadata structs, global caches, registration,
//! builtin metadata helpers, and composite metadata C-ABI constructors.

use std::sync::{Mutex, OnceLock};

use rustc_hash::FxHashMap as HashMap;

use crate::loader::symbols::{leak, Registry};

use super::value_witnesses::{
    bool_value_witness_table, class_existential_value_witness_table, opaque_existential_value_witness_table,
    pod_value_witness_table, reference_value_witness_table, thick_function_value_witness_table,
    tuple_value_witness_table, POINTER_EXTRA_INHABITANTS,
};
use super::{
    align_up, is_swift_metadata, value_witness_table, Metadata, MetadataResponse, ValueWitnessTable,
    MAXIMUM_NON_CLASS_METADATA_KIND, METADATA_KIND_EXISTENTIAL, METADATA_KIND_EXISTENTIAL_METATYPE,
    METADATA_KIND_FUNCTION, METADATA_KIND_METATYPE, METADATA_KIND_OBJC_CLASS_WRAPPER, METADATA_KIND_OPAQUE,
    METADATA_KIND_TUPLE, METADATA_STATE_COMPLETE, POINTER_SIZE, VWT_ALIGNMENT_MASK, VWT_IS_NON_BITWISE_TAKABLE,
    VWT_IS_NON_POD,
};

const TUPLE_ELEMENT_COUNT_MASK: usize = 0xFFFF;
const FUNCTION_CONVENTION_SHIFT: usize = 16;
const FUNCTION_CONVENTION_MASK: usize = 0xFF;
const FUNCTION_CONVENTION_BLOCK: usize = 1;
const FUNCTION_CONVENTION_THIN: usize = 2;
const FUNCTION_CONVENTION_FOREIGN: usize = 3;
const FUNCTION_PARAM_COUNT_MASK: usize = 0xFFFF;
/// Existential `Flags`: the low 24 bits count the witness tables a value carries.
pub(super) const EXISTENTIAL_WITNESS_COUNT_MASK: u32 = 0x00FF_FFFF;
/// Low bit of a protocol reference that is an Objective-C protocol, which has no witness table.
pub(super) const PROTOCOL_REFERENCE_OBJC_BIT: usize = 1;
/// Existential `Flags`: bit 31 = non-class (opaque), bit 30 = has superclass constraint.
pub(super) const EXISTENTIAL_FLAG_NON_CLASS: u32 = 1 << 31;
pub(super) const EXISTENTIAL_FLAG_HAS_SUPERCLASS: u32 = 1 << 30;

/// Element descriptor trailing a `TupleTypeMetadata`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct TupleElement {
    pub element_type: *const Metadata,
    pub offset: usize,
}

/// Swift 5 `TupleTypeMetadata` header (element descriptors follow immediately in memory).
#[repr(C)]
pub(super) struct TupleTypeMetadata {
    pub kind: usize,
    pub element_count: usize,
    pub labels: *const u8,
}

/// Swift 5 `ExistentialTypeMetadata` header (optional superclass + protocol descriptors follow).
#[repr(C)]
pub(super) struct ExistentialTypeMetadata {
    pub kind: usize,
    pub flags: u32,
    pub protocol_count: u32,
}

/// Swift 5 `MetatypeMetadata` (full allocation includes leading `ValueWitnessTable*`).
#[repr(C)]
struct FullMetatypeMetadata {
    value_witness: *const ValueWitnessTable,
    kind: usize,
    instance_type: *const Metadata,
}

/// Swift 5 `ExistentialMetatypeMetadata`.
#[repr(C)]
struct FullExistentialMetatypeMetadata {
    value_witness: *const ValueWitnessTable,
    kind: usize,
    instance_type: *const Metadata,
    flags: u32,
}

/// Swift 5 `ObjCClassWrapperMetadata`.
#[repr(C)]
struct FullObjCClassWrapperMetadata {
    value_witness: *const ValueWitnessTable,
    kind: usize,
    class_pointer: usize,
}

/// Builtin scalar/POD metadata container with leading value witness table pointer.
#[repr(C)]
struct FullBuiltinMetadata {
    value_witness: *const ValueWitnessTable,
    kind: usize,
}

static TUPLE_CACHE: OnceLock<Mutex<HashMap<(Vec<usize>, usize), usize>>> = OnceLock::new();
static FUNCTION_CACHE: OnceLock<Mutex<HashMap<(usize, usize, Vec<usize>), usize>>> = OnceLock::new();
static METATYPE_CACHE: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
static EXISTENTIAL_CACHE: OnceLock<Mutex<HashMap<(usize, usize, Vec<usize>), usize>>> = OnceLock::new();
static EXISTENTIAL_METATYPE_CACHE: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
static OBJC_WRAPPER_CACHE: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
static FOREIGN_CACHE: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();

/// Registers composite metadata constructors.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_getTupleTypeMetadata", get_tuple_type_metadata as usize);
    registry.function("swift_getTupleTypeMetadata2", get_tuple_type_metadata_two as usize);
    registry.function("swift_getTupleTypeMetadata3", get_tuple_type_metadata_three as usize);
    registry.function("swift_getFunctionTypeMetadata", get_function_type_metadata as usize);
    registry.function(
        "swift_getFunctionTypeMetadata0",
        get_function_type_metadata_zero as usize,
    );
    registry.function(
        "swift_getFunctionTypeMetadata1",
        get_function_type_metadata_one as usize,
    );
    registry.function(
        "swift_getFunctionTypeMetadata2",
        get_function_type_metadata_two as usize,
    );
    registry.function(
        "swift_getFunctionTypeMetadata3",
        get_function_type_metadata_three as usize,
    );
    registry.function("swift_getMetatypeMetadata", get_metatype_metadata as usize);
    registry.function(
        "swift_getExistentialTypeMetadata",
        get_existential_type_metadata as usize,
    );
    registry.function(
        "swift_getExistentialMetatypeMetadata",
        get_existential_metatype_metadata as usize,
    );
    registry.function("swift_getObjCClassMetadata", get_objc_class_metadata as usize);
    registry.function("swift_getObjCClassFromMetadata", get_objc_class_from_metadata as usize);
    registry.function("swift_getObjCClassFromObject", get_objc_class_from_object as usize);
    registry.function("swift_getForeignTypeMetadata", get_foreign_type_metadata as usize);
}

/// Returns a cached builtin opaque POD metadata for standard scalar layouts.
pub(super) fn builtin_pod_metadata(size: usize, align_mask: usize, extra_inhabitants: u32) -> *const Metadata {
    static CACHE: OnceLock<Mutex<HashMap<(usize, usize, u32), usize>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    let key = (size, align_mask, extra_inhabitants);
    if let Some(&existing) = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key) {
        return existing as *const Metadata;
    }
    let witness = pod_value_witness_table(size, align_mask, extra_inhabitants);
    let full = leak(FullBuiltinMetadata {
        value_witness: witness,
        kind: METADATA_KIND_OPAQUE,
    });
    let address_point = full + POINTER_SIZE;
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard.entry(key).or_insert(address_point) as *const Metadata
}

/// Returns the metadata of `Bool`.
pub(super) fn bool_metadata() -> *const Metadata {
    static METADATA: OnceLock<usize> = OnceLock::new();
    *METADATA.get_or_init(|| {
        let full = leak(FullBuiltinMetadata {
            value_witness: bool_value_witness_table(),
            kind: METADATA_KIND_OPAQUE,
        });
        full + POINTER_SIZE
    }) as *const Metadata
}

/// Returns the canonical `Any` existential metadata (opaque, zero protocols).
pub(super) fn any_existential_metadata() -> *const Metadata {
    get_existential_type_metadata(1, std::ptr::null(), 0, std::ptr::null())
}

/// Returns the canonical `AnyObject` existential metadata (class-constrained, zero protocols).
pub(super) fn any_object_existential_metadata() -> *const Metadata {
    get_existential_type_metadata(0, std::ptr::null(), 0, std::ptr::null())
}

/// Constructs or returns cached metatype metadata (`T.Type`).
pub(super) extern "C" fn get_metatype_metadata(instance_type: *const Metadata) -> *const Metadata {
    let cache = METATYPE_CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    let key = instance_type as usize;
    if let Some(&existing) = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key) {
        return existing as *const Metadata;
    }
    let witness = pod_value_witness_table(POINTER_SIZE, POINTER_SIZE - 1, POINTER_EXTRA_INHABITANTS);
    let full = leak(FullMetatypeMetadata {
        value_witness: witness,
        kind: METADATA_KIND_METATYPE,
        instance_type,
    });
    let address_point = full + POINTER_SIZE;
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard.entry(key).or_insert(address_point) as *const Metadata
}

/// Wraps a pure Objective-C class pointer in `ObjCClassWrapperMetadata`, or returns a Swift class as-is.
pub(super) extern "C" fn get_objc_class_metadata(class_pointer: usize) -> *const Metadata {
    if class_pointer == 0 {
        return std::ptr::null();
    }
    if is_swift_metadata(class_pointer) {
        return class_pointer as *const Metadata;
    }
    let cache = OBJC_WRAPPER_CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    if let Some(&existing) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&class_pointer)
    {
        return existing as *const Metadata;
    }
    let full = leak(FullObjCClassWrapperMetadata {
        value_witness: reference_value_witness_table(),
        kind: METADATA_KIND_OBJC_CLASS_WRAPPER,
        class_pointer,
    });
    let address_point = full + POINTER_SIZE;
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard.entry(class_pointer).or_insert(address_point) as *const Metadata
}

/// Extracts the Objective-C class pointer from either a Swift class or `ObjCClassWrapperMetadata`.
pub(super) extern "C" fn get_objc_class_from_metadata(type_metadata: *const Metadata) -> usize {
    if type_metadata.is_null() {
        return 0;
    }
    let kind = unsafe { (*type_metadata).kind };
    if kind == METADATA_KIND_OBJC_CLASS_WRAPPER {
        unsafe { (*((type_metadata as *const u8).offset(-8) as *const FullObjCClassWrapperMetadata)).class_pointer }
    } else if kind > MAXIMUM_NON_CLASS_METADATA_KIND {
        type_metadata as usize
    } else {
        0
    }
}

// ----- Private C-ABI constructors -----

extern "C" fn get_tuple_type_metadata(
    _request: usize,
    flags: usize,
    elements: *const *const Metadata,
    labels: *const u8,
    proposed_witnesses: *const ValueWitnessTable,
) -> MetadataResponse {
    let count = flags & TUPLE_ELEMENT_COUNT_MASK;
    let mut element_list = Vec::with_capacity(count);
    if !elements.is_null() {
        for index in 0..count {
            element_list.push(unsafe { *elements.add(index) as usize });
        }
    }
    let cache = TUPLE_CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    let key = (element_list.clone(), labels as usize);
    if let Some(&existing) = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key) {
        return MetadataResponse {
            value: existing as *const Metadata,
            state: METADATA_STATE_COMPLETE,
        };
    }

    let mut current_offset = 0usize;
    let mut max_align_mask = 0usize;
    let mut is_non_pod = false;
    let mut is_non_bitwise_takable = false;
    let mut descriptors = Vec::with_capacity(count);
    for &element_address in &element_list {
        let element_metadata = element_address as *const Metadata;
        let witness = unsafe { value_witness_table(element_metadata) };
        let (element_size, element_align, element_flags) = if witness.is_null() {
            (POINTER_SIZE, POINTER_SIZE - 1, 0u32)
        } else {
            unsafe {
                (
                    (*witness).size,
                    ((*witness).flags & VWT_ALIGNMENT_MASK) as usize,
                    (*witness).flags,
                )
            }
        };
        current_offset = align_up(current_offset, element_align);
        descriptors.push(TupleElement {
            element_type: element_metadata,
            offset: current_offset,
        });
        current_offset = current_offset.saturating_add(element_size);
        max_align_mask = max_align_mask.max(element_align);
        if element_flags & VWT_IS_NON_POD != 0 {
            is_non_pod = true;
        }
        if element_flags & VWT_IS_NON_BITWISE_TAKABLE != 0 {
            is_non_bitwise_takable = true;
        }
    }
    let stride = if current_offset == 0 {
        1
    } else {
        align_up(current_offset, max_align_mask)
    };
    let witness_pointer = if !proposed_witnesses.is_null() {
        proposed_witnesses
    } else if !is_non_pod {
        pod_value_witness_table(current_offset, max_align_mask, 0)
    } else {
        tuple_value_witness_table(current_offset, stride, max_align_mask, is_non_bitwise_takable)
    };

    let word_count = 4 + count * 2;
    let mut storage = vec![0usize; word_count].into_boxed_slice();
    storage[0] = witness_pointer as usize;
    storage[1] = METADATA_KIND_TUPLE;
    storage[2] = count;
    storage[3] = labels as usize;
    for (index, element) in descriptors.iter().enumerate() {
        storage[4 + index * 2] = element.element_type as usize;
        storage[4 + index * 2 + 1] = element.offset;
    }
    let base = Box::leak(storage).as_ptr() as usize;
    let address_point = base + POINTER_SIZE;
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let canonical = *guard.entry(key).or_insert(address_point);
    MetadataResponse {
        value: canonical as *const Metadata,
        state: METADATA_STATE_COMPLETE,
    }
}

extern "C" fn get_tuple_type_metadata_two(
    request: usize,
    element_zero: *const Metadata,
    element_one: *const Metadata,
    labels: *const u8,
    proposed_witnesses: *const ValueWitnessTable,
) -> MetadataResponse {
    let elements = [element_zero, element_one];
    get_tuple_type_metadata(request, 2, elements.as_ptr(), labels, proposed_witnesses)
}

extern "C" fn get_tuple_type_metadata_three(
    request: usize,
    element_zero: *const Metadata,
    element_one: *const Metadata,
    element_two: *const Metadata,
    labels: *const u8,
    proposed_witnesses: *const ValueWitnessTable,
) -> MetadataResponse {
    let elements = [element_zero, element_one, element_two];
    get_tuple_type_metadata(request, 3, elements.as_ptr(), labels, proposed_witnesses)
}

extern "C" fn get_function_type_metadata(
    flags: usize,
    parameters: *const *const Metadata,
    parameter_flags: *const u32,
    result_type: *const Metadata,
) -> *const Metadata {
    let parameter_count = flags & FUNCTION_PARAM_COUNT_MASK;
    let mut parameter_list = Vec::with_capacity(parameter_count);
    if !parameters.is_null() {
        for index in 0..parameter_count {
            parameter_list.push(unsafe { *parameters.add(index) as usize });
        }
    }
    let cache = FUNCTION_CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    let mut key_words = parameter_list.clone();
    if !parameter_flags.is_null() {
        key_words.extend((0..parameter_count).map(|index| unsafe { *parameter_flags.add(index) } as usize));
    }
    let key = (flags, result_type as usize, key_words);
    if let Some(&existing) = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key) {
        return existing as *const Metadata;
    }

    let convention = (flags >> FUNCTION_CONVENTION_SHIFT) & FUNCTION_CONVENTION_MASK;
    let is_thin = convention == FUNCTION_CONVENTION_THIN || convention == FUNCTION_CONVENTION_FOREIGN;
    let witness = if convention == FUNCTION_CONVENTION_BLOCK {
        reference_value_witness_table()
    } else if is_thin {
        pod_value_witness_table(POINTER_SIZE, POINTER_SIZE - 1, POINTER_EXTRA_INHABITANTS)
    } else {
        thick_function_value_witness_table()
    };

    let extra_flag_words = if parameter_flags.is_null() {
        0
    } else {
        parameter_count.div_ceil(2)
    };
    let word_count = 4 + parameter_count + extra_flag_words;
    let mut storage = vec![0usize; word_count].into_boxed_slice();
    storage[0] = witness as usize;
    storage[1] = METADATA_KIND_FUNCTION;
    storage[2] = flags;
    storage[3] = result_type as usize;
    for (index, &parameter) in parameter_list.iter().enumerate() {
        storage[4 + index] = parameter;
    }
    if !parameter_flags.is_null() && parameter_count > 0 {
        let destination = unsafe { storage.as_mut_ptr().add(4 + parameter_count) as *mut u32 };
        unsafe { std::ptr::copy_nonoverlapping(parameter_flags, destination, parameter_count) };
    }
    let base = Box::leak(storage).as_ptr() as usize;
    let address_point = base + POINTER_SIZE;
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard.entry(key).or_insert(address_point) as *const Metadata
}

extern "C" fn get_function_type_metadata_zero(flags: usize, result_type: *const Metadata) -> *const Metadata {
    get_function_type_metadata(flags, std::ptr::null(), std::ptr::null(), result_type)
}

extern "C" fn get_function_type_metadata_one(
    flags: usize,
    argument_zero: *const Metadata,
    result_type: *const Metadata,
) -> *const Metadata {
    let parameters = [argument_zero];
    get_function_type_metadata(flags, parameters.as_ptr(), std::ptr::null(), result_type)
}

extern "C" fn get_function_type_metadata_two(
    flags: usize,
    argument_zero: *const Metadata,
    argument_one: *const Metadata,
    result_type: *const Metadata,
) -> *const Metadata {
    let parameters = [argument_zero, argument_one];
    get_function_type_metadata(flags, parameters.as_ptr(), std::ptr::null(), result_type)
}

extern "C" fn get_function_type_metadata_three(
    flags: usize,
    argument_zero: *const Metadata,
    argument_one: *const Metadata,
    argument_two: *const Metadata,
    result_type: *const Metadata,
) -> *const Metadata {
    let parameters = [argument_zero, argument_one, argument_two];
    get_function_type_metadata(flags, parameters.as_ptr(), std::ptr::null(), result_type)
}

extern "C" fn get_existential_type_metadata(
    class_constraint: usize,
    superclass_constraint: *const Metadata,
    protocol_count: usize,
    protocols: *const usize,
) -> *const Metadata {
    let mut protocol_list = Vec::with_capacity(protocol_count);
    if !protocols.is_null() {
        for index in 0..protocol_count {
            protocol_list.push(unsafe { *protocols.add(index) });
        }
    }
    let cache = EXISTENTIAL_CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    let key = (class_constraint, superclass_constraint as usize, protocol_list.clone());
    if let Some(&existing) = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key) {
        return existing as *const Metadata;
    }

    let is_class_constrained = class_constraint == 0 || !superclass_constraint.is_null();
    let has_superclass = !superclass_constraint.is_null();
    let witness_count = protocol_list
        .iter()
        .filter(|&&reference| reference & PROTOCOL_REFERENCE_OBJC_BIT == 0)
        .count();
    let mut flags = (witness_count as u32) & EXISTENTIAL_WITNESS_COUNT_MASK;
    if !is_class_constrained {
        flags |= EXISTENTIAL_FLAG_NON_CLASS;
    }
    if has_superclass {
        flags |= EXISTENTIAL_FLAG_HAS_SUPERCLASS;
    }
    let witness = if is_class_constrained {
        class_existential_value_witness_table(witness_count)
    } else {
        opaque_existential_value_witness_table(witness_count)
    };
    let header_words = 3 + usize::from(has_superclass);
    let mut storage = vec![0usize; header_words + protocol_count].into_boxed_slice();
    storage[0] = witness as usize;
    storage[1] = METADATA_KIND_EXISTENTIAL;
    storage[2] = ((protocol_count as u64) << 32 | u64::from(flags)) as usize;
    let mut write_index = 3;
    if has_superclass {
        storage[write_index] = superclass_constraint as usize;
        write_index += 1;
    }
    for (index, &protocol) in protocol_list.iter().enumerate() {
        storage[write_index + index] = protocol;
    }
    let base = Box::leak(storage).as_ptr() as usize;
    let address_point = base + POINTER_SIZE;
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard.entry(key).or_insert(address_point) as *const Metadata
}

extern "C" fn get_existential_metatype_metadata(instance_type: *const Metadata) -> *const Metadata {
    let cache = EXISTENTIAL_METATYPE_CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    let key = instance_type as usize;
    if let Some(&existing) = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key) {
        return existing as *const Metadata;
    }
    let is_existential = !instance_type.is_null() && unsafe { (*instance_type).kind } == METADATA_KIND_EXISTENTIAL;
    let flags = if is_existential {
        unsafe { (*(instance_type as *const ExistentialTypeMetadata)).flags }
    } else {
        0
    };
    let witness_count = (flags & EXISTENTIAL_WITNESS_COUNT_MASK) as usize;
    let size = (1 + witness_count) * POINTER_SIZE;
    let witness = pod_value_witness_table(size, POINTER_SIZE - 1, POINTER_EXTRA_INHABITANTS);
    let full = leak(FullExistentialMetatypeMetadata {
        value_witness: witness,
        kind: METADATA_KIND_EXISTENTIAL_METATYPE,
        instance_type,
        flags,
    });
    let address_point = full + POINTER_SIZE;
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard.entry(key).or_insert(address_point) as *const Metadata
}

extern "C" fn get_objc_class_from_object(object: usize) -> usize {
    if object == 0 || super::is_tagged_value(object) || !super::is_plausible_pointer(object) {
        return 0;
    }
    unsafe { *(object as *const usize) }
}

extern "C" fn get_foreign_type_metadata(_request: usize, non_unique: *const Metadata) -> MetadataResponse {
    if non_unique.is_null() {
        return MetadataResponse {
            value: std::ptr::null(),
            state: METADATA_STATE_COMPLETE,
        };
    }
    let cache = FOREIGN_CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    let key = non_unique as usize;
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let canonical = *guard.entry(key).or_insert(key);
    MetadataResponse {
        value: canonical as *const Metadata,
        state: METADATA_STATE_COMPLETE,
    }
}
