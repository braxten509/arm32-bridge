//! Swift 5 dynamic casting (`swift_dynamicCast*`) across values, classes, protocols, and metatypes.
//!
//! Used by `super::register` and `super::conformances` (for subclass hierarchy checks) to handle
//! Swift `as?`, `as!`, `is`, existential boxing/unboxing, and Objective-C class/protocol casts.
//!
//! Uses `super` ABI helpers, `super::{boxes, composite_metadata, conformances, heap_object,
//! metadata}`, `crate::apple_objects::runtime`, and `crate::loader::{report, symbols}`.
//!
//! Main parts, in order: cast flag constants, registration, shared subclass check, dynamic cast
//! C-ABI entry points, and private existential boxing/unboxing helpers.

use crate::apple_objects::runtime;
use crate::loader::report;
use crate::loader::symbols::Registry;

use super::boxes::alloc_box;
use super::composite_metadata::{
    get_objc_class_from_metadata, ExistentialTypeMetadata, EXISTENTIAL_FLAG_HAS_SUPERCLASS, EXISTENTIAL_FLAG_NON_CLASS,
    PROTOCOL_REFERENCE_OBJC_BIT,
};
use super::conformances::conforms_to_protocol;
use super::heap_object::{release_single, unknown_object_retain_single};
use super::{
    align_up, is_plausible_pointer, is_tagged_value, value_witness_table, HeapObject, Metadata,
    CLASS_SUPERCLASS_OFFSET, EXISTENTIAL_INLINE_BUFFER_SIZE, HEAP_OBJECT_HEADER_SIZE, MAXIMUM_NON_CLASS_METADATA_KIND,
    METADATA_KIND_EXISTENTIAL, METADATA_KIND_FOREIGN_CLASS, METADATA_KIND_METATYPE, METADATA_KIND_OBJC_CLASS_WRAPPER,
    POINTER_SIZE, VWT_ALIGNMENT_MASK, VWT_IS_NON_INLINE,
};

const CAST_FLAG_UNCONDITIONAL: usize = 0x1;
const CAST_FLAG_TAKE_ON_SUCCESS: usize = 0x2;
const CAST_FLAG_DESTROY_ON_FAILURE: usize = 0x4;
const METATYPE_INSTANCE_OFFSET: usize = 8;
const MAXIMUM_CLASS_DEPTH: usize = 128;

/// Registers all `swift_dynamicCast*` conditional and unconditional casting entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_dynamicCast", dynamic_cast as usize);
    registry.function("swift_dynamicCastClass", dynamic_cast_class as usize);
    registry.function(
        "swift_dynamicCastClassUnconditional",
        dynamic_cast_class_unconditional as usize,
    );
    registry.function("swift_dynamicCastObjCClass", dynamic_cast_objc_class as usize);
    registry.function(
        "swift_dynamicCastObjCClassUnconditional",
        dynamic_cast_objc_class_unconditional as usize,
    );
    registry.function(
        "swift_dynamicCastObjCProtocolConditional",
        dynamic_cast_objc_protocol_conditional as usize,
    );
    registry.function(
        "swift_dynamicCastObjCProtocolUnconditional",
        dynamic_cast_objc_protocol_unconditional as usize,
    );
    registry.function("swift_dynamicCastMetatype", dynamic_cast_metatype as usize);
    registry.function(
        "swift_dynamicCastMetatypeUnconditional",
        dynamic_cast_metatype_unconditional as usize,
    );
    registry.function("swift_dynamicCastForeignClass", dynamic_cast_foreign_class as usize);
    registry.function(
        "swift_dynamicCastForeignClassUnconditional",
        dynamic_cast_foreign_class_unconditional as usize,
    );
}

/// Checks whether `subclass` equals or inherits from `superclass` across Swift and ObjC chains.
pub(super) fn is_subclass_metadata(mut subclass: usize, superclass: usize) -> bool {
    if subclass == 0 || superclass == 0 {
        return false;
    }
    if subclass == superclass {
        return true;
    }
    if runtime::lock().is_subclass(subclass, superclass) {
        return true;
    }
    for _ in 0..MAXIMUM_CLASS_DEPTH {
        if !is_plausible_pointer(subclass) {
            return false;
        }
        let parent = unsafe { *((subclass + CLASS_SUPERCLASS_OFFSET) as *const usize) };
        if parent == 0 || parent == subclass {
            return false;
        }
        if parent == superclass {
            return true;
        }
        subclass = parent;
    }
    false
}

// ----- Private C-ABI dynamic cast entry points -----

extern "C" fn dynamic_cast(
    destination: *mut u8,
    source: *mut u8,
    source_type: *const Metadata,
    target_type: *const Metadata,
    flags: usize,
) -> bool {
    if source.is_null() || source_type.is_null() || target_type.is_null() {
        return fail_dynamic_cast(source, source_type, target_type, flags);
    }
    let take_on_success = flags & CAST_FLAG_TAKE_ON_SUCCESS != 0;

    if source_type == target_type {
        if !destination.is_null() {
            transfer_value(destination, source, source_type, take_on_success);
        }
        return true;
    }

    let source_kind = unsafe { (*source_type).kind };
    let target_kind = unsafe { (*target_type).kind };

    if source_kind == METADATA_KIND_EXISTENTIAL {
        return cast_from_existential(destination, source, source_type, target_type, flags);
    }
    if target_kind == METADATA_KIND_EXISTENTIAL {
        return cast_to_existential(destination, source, source_type, target_type, flags);
    }

    if is_class_metadata(source_kind) && is_class_metadata(target_kind) {
        let object = unsafe { *(source as *const usize) };
        let matched = dynamic_cast_class(object, target_type);
        if matched != 0 {
            if !destination.is_null() {
                if !take_on_success {
                    unknown_object_retain_single(matched);
                }
                unsafe { *(destination as *mut usize) = matched };
            }
            return true;
        }
        return fail_dynamic_cast(source, source_type, target_type, flags);
    }

    if source_kind == METADATA_KIND_METATYPE && target_kind == METADATA_KIND_METATYPE {
        let dynamic_meta = unsafe { *(source as *const *const Metadata) };
        let target_instance = unsafe { *((target_type as usize + METATYPE_INSTANCE_OFFSET) as *const *const Metadata) };
        let matched = dynamic_cast_metatype(dynamic_meta, target_instance);
        if !matched.is_null() {
            if !destination.is_null() {
                unsafe { *(destination as *mut *const Metadata) = matched };
            }
            return true;
        }
        return fail_dynamic_cast(source, source_type, target_type, flags);
    }

    fail_dynamic_cast(source, source_type, target_type, flags)
}

extern "C" fn dynamic_cast_class(object: usize, target_type: *const Metadata) -> usize {
    if object == 0 || target_type.is_null() || is_tagged_value(object) || !is_plausible_pointer(object) {
        return 0;
    }
    let isa = unsafe { *(object as *const usize) };
    let target_class = get_objc_class_from_metadata(target_type);
    if target_class != 0 && is_subclass_metadata(isa, target_class) {
        return object;
    }
    if is_subclass_metadata(isa, target_type as usize) {
        return object;
    }
    0
}

extern "C" fn dynamic_cast_class_unconditional(
    object: usize,
    target_type: *const Metadata,
    _filename: *const u8,
    _line: u32,
    _column: u32,
) -> usize {
    let matched = dynamic_cast_class(object, target_type);
    if matched == 0 {
        trap_cast_failure(object, target_type);
    }
    matched
}

extern "C" fn dynamic_cast_objc_class(object: usize, target_class: usize) -> usize {
    if object == 0 || target_class == 0 || is_tagged_value(object) || !is_plausible_pointer(object) {
        return 0;
    }
    if runtime::is_kind_of(object, target_class) {
        return object;
    }
    let isa = unsafe { *(object as *const usize) };
    if is_subclass_metadata(isa, target_class) {
        return object;
    }
    0
}

extern "C" fn dynamic_cast_objc_class_unconditional(
    object: usize,
    target_class: usize,
    _filename: *const u8,
    _line: u32,
    _column: u32,
) -> usize {
    let matched = dynamic_cast_objc_class(object, target_class);
    if matched == 0 {
        trap_cast_failure(object, target_class as *const Metadata);
    }
    matched
}

extern "C" fn dynamic_cast_objc_protocol_conditional(
    object: usize,
    protocol_count: usize,
    protocols: *const usize,
) -> usize {
    if object == 0 || is_tagged_value(object) || !is_plausible_pointer(object) {
        return 0;
    }
    for index in 0..protocol_count {
        if !object_adopts(object, unsafe { *protocols.add(index) }) {
            return 0;
        }
    }
    object
}

extern "C" fn dynamic_cast_objc_protocol_unconditional(
    object: usize,
    protocol_count: usize,
    protocols: *const usize,
    _filename: *const u8,
    _line: u32,
    _column: u32,
) -> usize {
    let matched = dynamic_cast_objc_protocol_conditional(object, protocol_count, protocols);
    if matched == 0 && object != 0 {
        crate::log!("STOP: failed unconditional cast of {object:#x} to an Objective-C protocol");
        report::finish(1);
    }
    matched
}

extern "C" fn dynamic_cast_metatype(source_type: *const Metadata, target_type: *const Metadata) -> *const Metadata {
    if source_type.is_null() || target_type.is_null() {
        return std::ptr::null();
    }
    if source_type == target_type {
        return source_type;
    }
    let source_class = get_objc_class_from_metadata(source_type);
    let target_class = get_objc_class_from_metadata(target_type);
    if source_class != 0 && target_class != 0 && is_subclass_metadata(source_class, target_class) {
        return source_type;
    }
    std::ptr::null()
}

extern "C" fn dynamic_cast_metatype_unconditional(
    source_type: *const Metadata,
    target_type: *const Metadata,
    _filename: *const u8,
    _line: u32,
    _column: u32,
) -> *const Metadata {
    let matched = dynamic_cast_metatype(source_type, target_type);
    if matched.is_null() {
        trap_cast_failure(source_type as usize, target_type);
    }
    matched
}

extern "C" fn dynamic_cast_foreign_class(object: usize, target_type: *const Metadata) -> usize {
    if object == 0 || target_type.is_null() {
        return 0;
    }
    let matched = dynamic_cast_class(object, target_type);
    if matched != 0 {
        matched
    } else {
        object
    }
}

extern "C" fn dynamic_cast_foreign_class_unconditional(
    object: usize,
    target_type: *const Metadata,
    _filename: *const u8,
    _line: u32,
    _column: u32,
) -> usize {
    let matched = dynamic_cast_foreign_class(object, target_type);
    if matched == 0 {
        trap_cast_failure(object, target_type);
    }
    matched
}

// ----- Private helpers -----

/// Whether an Objective-C object answers to the protocol object `protocol`.
fn object_adopts(object: usize, protocol: usize) -> bool {
    let isa = unsafe { *(object as *const usize) };
    runtime::conforms(isa, protocol) || runtime::send(object, "conformsToProtocol:", &[protocol]) != 0
}

fn is_class_metadata(kind: usize) -> bool {
    kind > MAXIMUM_NON_CLASS_METADATA_KIND
        || kind == METADATA_KIND_OBJC_CLASS_WRAPPER
        || kind == METADATA_KIND_FOREIGN_CLASS
}

fn transfer_value(destination: *mut u8, source: *mut u8, type_metadata: *const Metadata, take: bool) {
    let witness = unsafe { value_witness_table(type_metadata) };
    if witness.is_null() {
        return;
    }
    if take {
        unsafe { ((*witness).initialize_with_take)(destination, source, type_metadata) };
    } else {
        unsafe { ((*witness).initialize_with_copy)(destination, source, type_metadata) };
    }
}

fn destroy_value(source: *mut u8, type_metadata: *const Metadata) {
    let witness = unsafe { value_witness_table(type_metadata) };
    if !witness.is_null() && !source.is_null() {
        unsafe { ((*witness).destroy)(source, type_metadata) };
    }
}

fn cast_from_existential(
    destination: *mut u8,
    source: *mut u8,
    source_type: *const Metadata,
    target_type: *const Metadata,
    flags: usize,
) -> bool {
    let header = unsafe { &*(source_type as *const ExistentialTypeMetadata) };
    let is_class_constrained = header.flags & EXISTENTIAL_FLAG_NON_CLASS == 0;
    if is_class_constrained {
        let object = unsafe { *(source as *const usize) };
        let dynamic_type = super::metadata::get_object_type(object);
        let success = dynamic_cast(
            destination,
            source,
            dynamic_type,
            target_type,
            flags & !CAST_FLAG_DESTROY_ON_FAILURE,
        );
        if !success && flags & CAST_FLAG_DESTROY_ON_FAILURE != 0 {
            destroy_value(source, source_type);
        }
        return success;
    }

    let dynamic_type = unsafe { *(source.add(EXISTENTIAL_INLINE_BUFFER_SIZE) as *const *const Metadata) };
    let dynamic_witness = unsafe { value_witness_table(dynamic_type) };
    if dynamic_type.is_null() || dynamic_witness.is_null() {
        return fail_dynamic_cast(source, source_type, target_type, flags);
    }
    let is_boxed = unsafe { (*dynamic_witness).flags } & VWT_IS_NON_INLINE != 0;
    let payload_pointer = if is_boxed {
        let boxed = unsafe { *(source as *const *mut HeapObject) };
        let align_mask = unsafe { ((*dynamic_witness).flags & VWT_ALIGNMENT_MASK) as usize };
        unsafe { (boxed as *mut u8).add(align_up(HEAP_OBJECT_HEADER_SIZE, align_mask)) }
    } else {
        source
    };
    let take_on_success = flags & CAST_FLAG_TAKE_ON_SUCCESS != 0;
    let inner_flags = if is_boxed {
        flags & !(CAST_FLAG_TAKE_ON_SUCCESS | CAST_FLAG_DESTROY_ON_FAILURE)
    } else {
        flags & !CAST_FLAG_DESTROY_ON_FAILURE
    };
    let success = dynamic_cast(destination, payload_pointer, dynamic_type, target_type, inner_flags);
    if success {
        if is_boxed && take_on_success {
            let boxed = unsafe { *(source as *const *mut HeapObject) };
            release_single(boxed);
        }
        return true;
    }
    if flags & CAST_FLAG_DESTROY_ON_FAILURE != 0 {
        destroy_value(source, source_type);
    }
    false
}

fn cast_to_existential(
    destination: *mut u8,
    source: *mut u8,
    source_type: *const Metadata,
    target_type: *const Metadata,
    flags: usize,
) -> bool {
    let header = unsafe { &*(target_type as *const ExistentialTypeMetadata) };
    let is_class_constrained = header.flags & EXISTENTIAL_FLAG_NON_CLASS == 0;
    let has_superclass = header.flags & EXISTENTIAL_FLAG_HAS_SUPERCLASS != 0;
    let protocol_count = header.protocol_count as usize;

    let mut cursor = target_type as usize + std::mem::size_of::<ExistentialTypeMetadata>();
    if has_superclass {
        let superclass = unsafe { *(cursor as *const *const Metadata) };
        cursor += POINTER_SIZE;
        let source_class = get_objc_class_from_metadata(source_type);
        let super_class = get_objc_class_from_metadata(superclass);
        if source_class == 0 || super_class == 0 || !is_subclass_metadata(source_class, super_class) {
            return fail_dynamic_cast(source, source_type, target_type, flags);
        }
    }

    if is_class_constrained && !is_class_metadata(unsafe { (*source_type).kind }) {
        return fail_dynamic_cast(source, source_type, target_type, flags);
    }

    let mut witness_tables = Vec::with_capacity(protocol_count);
    for index in 0..protocol_count {
        let protocol = unsafe { *((cursor + index * POINTER_SIZE) as *const usize) };
        if protocol & PROTOCOL_REFERENCE_OBJC_BIT != 0 {
            // Only class instances can adopt an Objective-C protocol; it adds no witness table.
            let adopted = is_class_metadata(unsafe { (*source_type).kind }) && {
                let object = unsafe { *(source as *const usize) };
                object != 0 && object_adopts(object, protocol & !PROTOCOL_REFERENCE_OBJC_BIT)
            };
            if !adopted {
                return fail_dynamic_cast(source, source_type, target_type, flags);
            }
            continue;
        }
        let witness = conforms_to_protocol(source_type, protocol as *const u8);
        if witness.is_null() {
            return fail_dynamic_cast(source, source_type, target_type, flags);
        }
        witness_tables.push(witness as usize);
    }

    if !destination.is_null() {
        let take_on_success = flags & CAST_FLAG_TAKE_ON_SUCCESS != 0;
        if is_class_constrained {
            let object = unsafe { *(source as *const usize) };
            if !take_on_success {
                unknown_object_retain_single(object);
            }
            unsafe { *(destination as *mut usize) = object };
            for (index, &table) in witness_tables.iter().enumerate() {
                unsafe { *((destination as *mut usize).add(1 + index)) = table };
            }
        } else {
            let source_witness = unsafe { value_witness_table(source_type) };
            let non_inline = !source_witness.is_null() && unsafe { (*source_witness).flags } & VWT_IS_NON_INLINE != 0;
            if non_inline {
                let boxed = alloc_box(source_type);
                transfer_value(boxed.buffer, source, source_type, take_on_success);
                unsafe { *(destination as *mut *mut HeapObject) = boxed.object };
            } else {
                transfer_value(destination, source, source_type, take_on_success);
            }
            unsafe { *(destination.add(EXISTENTIAL_INLINE_BUFFER_SIZE) as *mut *const Metadata) = source_type };
            let tail = unsafe { destination.add(EXISTENTIAL_INLINE_BUFFER_SIZE + POINTER_SIZE) as *mut usize };
            for (index, &table) in witness_tables.iter().enumerate() {
                unsafe { *tail.add(index) = table };
            }
        }
    }
    true
}

fn fail_dynamic_cast(
    source: *mut u8,
    source_type: *const Metadata,
    target_type: *const Metadata,
    flags: usize,
) -> bool {
    if flags & CAST_FLAG_DESTROY_ON_FAILURE != 0 {
        destroy_value(source, source_type);
    }
    if flags & CAST_FLAG_UNCONDITIONAL != 0 {
        trap_cast_failure(source as usize, target_type);
    }
    false
}

fn trap_cast_failure(source_address: usize, target_type: *const Metadata) -> ! {
    let target_name = super::metadata::describe_type_name(target_type);
    crate::log!("STOP: failed unconditional Swift dynamic cast of {source_address:#x} to {target_name}");
    report::finish(1);
}
