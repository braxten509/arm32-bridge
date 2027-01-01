//! Swift 5 heap object allocation, ARC retain/release, and ARM64 tagged `BridgeObject` handling.
//!
//! Used by `super::register` and sibling modules (`boxes`, `casting`, `concurrency`, `errors`,
//! `exclusivity`, `references`, `value_witnesses`) for Swift object lifecycle and ObjC delegation.
//!
//! Uses `super` ABI helpers, `super::{side_table, trampolines}`, `crate::apple::shared::counted`
//! for Objective-C objects, and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: registration, native ARC helpers, allocation/deallocation entry points,
//! retain/release/bridge/unknown-object entry points, uniqueness queries, and private helpers.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::apple::shared::{counted, game_objects};
use crate::loader::symbols::Registry;

use super::side_table::{
    ensure_side_table, has_side_table_bits, is_immortal_bits, release_side_table_weak, side_table_from_bits,
    IMMORTAL_REF_COUNTS, INITIAL_REF_COUNTS, IS_DEINITING_BIT, STRONG_EXTRA_MASK, STRONG_EXTRA_MAX, STRONG_EXTRA_ONE,
    STRONG_EXTRA_SHIFT, UNOWNED_MASK, UNOWNED_ONE, UNOWNED_SHIFT,
};
use super::trampolines::ios_swift_call_with_self;
use super::{
    guest_allocate, guest_deallocate, is_native_swift_object, is_tagged_value, mark_swift_class_metadata, HeapMetadata,
    HeapObject, BRIDGE_OBJECT_OBJC_BIT, BRIDGE_OBJECT_POINTER_MASK, HEAP_METADATA_DESTROY_OFFSET,
    HEAP_OBJECT_HEADER_SIZE, MINIMUM_ALIGNMENT_MASK, TAGGED_POINTER_BIT,
};

/// Registers heap allocation, deallocation, ARC, bridge-object, and uniqueness entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_allocObject", alloc_object as usize);
    registry.function("swift_initStackObject", init_stack_object as usize);
    registry.function("swift_initStaticObject", init_static_object as usize);
    registry.function("swift_verifyEndOfLifetime", verify_end_of_lifetime as usize);
    registry.function("swift_deallocObject", dealloc_object as usize);
    registry.function("swift_deallocClassInstance", dealloc_class_instance as usize);
    registry.function(
        "swift_deallocPartialClassInstance",
        dealloc_partial_class_instance as usize,
    );
    registry.function(
        "swift_deallocUninitializedObject",
        dealloc_uninitialized_object as usize,
    );
    registry.function("swift_slowAlloc", slow_alloc as usize);
    registry.function("swift_slowDealloc", slow_dealloc as usize);
    registry.function("swift_setDeallocating", set_deallocating as usize);
    registry.function("swift_isDeallocating", is_deallocating as usize);

    registry.function("swift_retain", retain_single as usize);
    registry.function("swift_retain_n", retain_multiple as usize);
    registry.function("swift_release", release_single as usize);
    registry.function("swift_release_n", release_multiple as usize);
    registry.function("swift_bridgeObjectRetain", bridge_object_retain_single as usize);
    registry.function("swift_bridgeObjectRetain_n", bridge_object_retain_multiple as usize);
    registry.function("swift_bridgeObjectRelease", bridge_object_release_single as usize);
    registry.function("swift_bridgeObjectRelease_n", bridge_object_release_multiple as usize);
    registry.function("swift_unknownObjectRetain", unknown_object_retain_single as usize);
    registry.function("swift_unknownObjectRetain_n", unknown_object_retain_multiple as usize);
    registry.function("swift_unknownObjectRelease", unknown_object_release_single as usize);
    registry.function("swift_unknownObjectRelease_n", unknown_object_release_multiple as usize);
    registry.function("swift_tryRetain", try_retain as usize);
    registry.function("swift_retainCount", retain_count as usize);
    registry.function(
        "swift_isUniquelyReferenced_nonNull_native",
        is_uniquely_referenced_non_null_native as usize,
    );
    registry.function(
        "swift_isUniquelyReferencedNonObjC_nonNull",
        is_uniquely_referenced_non_objc_non_null as usize,
    );
    registry.function(
        "swift_isUniquelyReferencedNonObjC_nonNull_bridgeObject",
        is_uniquely_referenced_non_objc_non_null_bridge_object as usize,
    );
    registry.function(
        "swift_isUniquelyReferenced_nonNull_bridgeObject",
        is_uniquely_referenced_non_null_bridge_object as usize,
    );
    registry.function(
        "swift_isUniquelyReferenced_native",
        is_uniquely_referenced_native as usize,
    );
    registry.function(
        "swift_isEscapingClosureAtFileLocation",
        is_escaping_closure_at_file_location as usize,
    );
}

/// Retains a native Swift `HeapObject` by `count` strong references.
pub(super) fn native_retain(object: *mut HeapObject, count: u32) {
    if object.is_null() || count == 0 {
        return;
    }
    let header = unsafe { &*object };
    let increment = u64::from(count);
    loop {
        let bits = header.ref_counts.load(Ordering::Relaxed);
        if is_immortal_bits(bits) {
            return;
        }
        if has_side_table_bits(bits) {
            let entry = side_table_from_bits(bits);
            unsafe { (*entry).retain_strong(count) };
            return;
        }
        let current_extra = (bits & STRONG_EXTRA_MASK) >> STRONG_EXTRA_SHIFT;
        if current_extra + increment > STRONG_EXTRA_MAX {
            if let Some(entry) = ensure_side_table(object) {
                unsafe { (*entry).retain_strong(count) };
            }
            return;
        }
        let updated = bits + (increment << STRONG_EXTRA_SHIFT);
        if header
            .ref_counts
            .compare_exchange_weak(bits, updated, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            return;
        }
    }
}

/// Releases `count` strong references on a native Swift `HeapObject`, invoking `destroy` at zero.
pub(super) fn native_release(object: *mut HeapObject, count: u32) {
    if object.is_null() || count == 0 {
        return;
    }
    let header = unsafe { &*object };
    let decrement = u64::from(count);
    let should_destroy = loop {
        let bits = header.ref_counts.load(Ordering::Acquire);
        if is_immortal_bits(bits) {
            return;
        }
        if has_side_table_bits(bits) {
            let entry = side_table_from_bits(bits);
            break unsafe { (*entry).release_strong(count) };
        }
        let current_extra = (bits & STRONG_EXTRA_MASK) >> STRONG_EXTRA_SHIFT;
        if current_extra >= decrement {
            let updated = bits - (decrement << STRONG_EXTRA_SHIFT);
            if header
                .ref_counts
                .compare_exchange_weak(bits, updated, Ordering::Release, Ordering::Acquire)
                .is_ok()
            {
                break false;
            }
            continue;
        }
        if bits & IS_DEINITING_BIT != 0 {
            break false;
        }
        let updated = (bits & !STRONG_EXTRA_MASK) | IS_DEINITING_BIT;
        if header
            .ref_counts
            .compare_exchange_weak(bits, updated, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            break true;
        }
    };
    if should_destroy {
        destroy_native_object(object);
    }
}

/// Atomically retains a native Swift `HeapObject` if it is not deinitializing.
pub(super) fn native_try_retain(object: *mut HeapObject) -> bool {
    if object.is_null() {
        return false;
    }
    let header = unsafe { &*object };
    loop {
        let bits = header.ref_counts.load(Ordering::Acquire);
        if is_immortal_bits(bits) {
            return true;
        }
        if has_side_table_bits(bits) {
            let entry = side_table_from_bits(bits);
            return unsafe { (*entry).try_retain_strong() };
        }
        if bits & IS_DEINITING_BIT != 0 {
            return false;
        }
        let current_extra = (bits & STRONG_EXTRA_MASK) >> STRONG_EXTRA_SHIFT;
        if current_extra + 1 > STRONG_EXTRA_MAX {
            let _ = ensure_side_table(object);
            continue;
        }
        let updated = bits + STRONG_EXTRA_ONE;
        if header
            .ref_counts
            .compare_exchange_weak(bits, updated, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return true;
        }
    }
}

/// Allocates a Swift `HeapObject` from the guest heap and initializes its 16-byte header.
pub(super) extern "C" fn alloc_object(
    metadata: *const HeapMetadata,
    required_size: usize,
    required_alignment_mask: usize,
) -> *mut HeapObject {
    let allocation_size = required_size.max(HEAP_OBJECT_HEADER_SIZE);
    let align_mask = if required_alignment_mask == usize::MAX {
        MINIMUM_ALIGNMENT_MASK
    } else {
        required_alignment_mask.max(MINIMUM_ALIGNMENT_MASK)
    };
    let memory = guest_allocate(allocation_size, align_mask);
    if memory.is_null() {
        return std::ptr::null_mut();
    }
    mark_swift_class_metadata(metadata as usize);
    let object = memory as *mut HeapObject;
    unsafe {
        std::ptr::write(
            object,
            HeapObject {
                metadata,
                ref_counts: AtomicU64::new(INITIAL_REF_COUNTS),
            },
        );
    }
    object
}

/// Deallocates a Swift `HeapObject` after its `destroy` function has run.
pub(super) extern "C" fn dealloc_object(object: *mut HeapObject, _allocated_size: usize, _allocated_align_mask: usize) {
    finalize_object_storage(object);
}

/// Marks `object` as deinitializing without yet freeing its storage.
pub(super) extern "C" fn set_deallocating(object: *mut HeapObject) {
    if object.is_null() {
        return;
    }
    if !is_native_swift_object(object as usize) {
        counted::begin_ending(object as usize);
        return;
    }
    let header = unsafe { &*object };
    loop {
        let bits = header.ref_counts.load(Ordering::Acquire);
        if is_immortal_bits(bits) {
            return;
        }
        if has_side_table_bits(bits) {
            let entry = side_table_from_bits(bits);
            unsafe { (*entry).begin_deiniting() };
            return;
        }
        if bits & IS_DEINITING_BIT != 0 {
            return;
        }
        if header
            .ref_counts
            .compare_exchange_weak(bits, bits | IS_DEINITING_BIT, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return;
        }
    }
}

/// Reports whether `object` has entered deinitialization.
pub(super) extern "C" fn is_deallocating(object: *mut HeapObject) -> bool {
    if object.is_null() {
        return false;
    }
    if !is_native_swift_object(object as usize) {
        return counted::is_ending(object as usize);
    }
    let bits = unsafe { (*object).ref_counts.load(Ordering::Acquire) };
    if is_immortal_bits(bits) {
        return false;
    }
    if has_side_table_bits(bits) {
        let entry = side_table_from_bits(bits);
        return unsafe { (*entry).is_deiniting() };
    }
    bits & IS_DEINITING_BIT != 0
}

/// Retains a Swift or bridged object by one strong reference and returns it.
pub(super) extern "C" fn retain_single(object: *mut HeapObject) -> *mut HeapObject {
    retain_multiple(object, 1)
}

/// Releases one strong reference on a Swift or bridged object.
pub(super) extern "C" fn release_single(object: *mut HeapObject) {
    release_multiple(object, 1);
}

/// Retains an object that may be either native Swift or Objective-C.
pub(super) extern "C" fn unknown_object_retain_single(object: usize) -> usize {
    unknown_object_retain_multiple(object, 1)
}

/// Releases an object that may be either native Swift or Objective-C.
pub(super) extern "C" fn unknown_object_release_single(object: usize) {
    unknown_object_release_multiple(object, 1);
}

/// Reports whether a non-null native Swift `HeapObject` has exactly one strong reference.
pub(super) extern "C" fn is_uniquely_referenced_non_null_native(object: *const HeapObject) -> bool {
    if object.is_null() {
        return false;
    }
    let bits = unsafe { (*object).ref_counts.load(Ordering::Acquire) };
    if is_immortal_bits(bits) {
        return false;
    }
    if has_side_table_bits(bits) {
        let entry = side_table_from_bits(bits);
        let side = unsafe { &*entry };
        return !side.is_deiniting() && side.strong_extra() == 0;
    }
    bits & IS_DEINITING_BIT == 0 && (bits & STRONG_EXTRA_MASK) == 0
}

// ----- Private C-ABI entry points and helpers -----

extern "C" fn init_stack_object(metadata: *const HeapMetadata, object: *mut HeapObject) -> *mut HeapObject {
    if !object.is_null() {
        mark_swift_class_metadata(metadata as usize);
        unsafe {
            std::ptr::write(
                object,
                HeapObject {
                    metadata,
                    ref_counts: AtomicU64::new(INITIAL_REF_COUNTS),
                },
            );
        }
    }
    object
}

extern "C" fn init_static_object(metadata: *const HeapMetadata, object: *mut HeapObject) -> *mut HeapObject {
    if !object.is_null() {
        mark_swift_class_metadata(metadata as usize);
        unsafe {
            std::ptr::write(
                object,
                HeapObject {
                    metadata,
                    ref_counts: AtomicU64::new(IMMORTAL_REF_COUNTS),
                },
            );
        }
    }
    object
}

extern "C" fn verify_end_of_lifetime(_object: *mut HeapObject) {}

pub(super) extern "C" fn dealloc_class_instance(
    object: *mut HeapObject,
    allocated_size: usize,
    allocated_align_mask: usize,
) {
    if object.is_null() {
        return;
    }
    let is_native = is_native_swift_object(object as usize);
    // As `objc_destructInstance` does: associated objects go and weak references read nil.
    crate::apple_objects::remove_associated(object as usize);
    counted::destroy(object as usize);
    if is_native {
        dealloc_object(object, allocated_size, allocated_align_mask);
    } else {
        counted::forget_ending(object as usize);
        game_objects::end_object(object as usize);
        guest_deallocate(object as *mut u8);
    }
}

extern "C" fn dealloc_partial_class_instance(
    object: *mut HeapObject,
    _metadata: *const HeapMetadata,
    allocated_size: usize,
    allocated_align_mask: usize,
) {
    if object.is_null() {
        return;
    }
    if is_native_swift_object(object as usize) {
        set_deallocating(object);
        dealloc_class_instance(object, allocated_size, allocated_align_mask);
    } else {
        counted::release_for_game(object as usize);
    }
}

extern "C" fn dealloc_uninitialized_object(
    object: *mut HeapObject,
    _allocated_size: usize,
    _allocated_align_mask: usize,
) {
    if !object.is_null() {
        guest_deallocate(object as *mut u8);
    }
}

extern "C" fn slow_alloc(bytes: usize, align_mask: usize) -> *mut u8 {
    guest_allocate(bytes, align_mask)
}

extern "C" fn slow_dealloc(pointer: *mut u8, _bytes: usize, _align_mask: usize) {
    guest_deallocate(pointer);
}

extern "C" fn retain_multiple(object: *mut HeapObject, count: u32) -> *mut HeapObject {
    let address = object as usize;
    if address == 0 || is_tagged_value(address) || count == 0 {
        return object;
    }
    let address = without_spare_bits(address);
    if is_native_swift_object(address) {
        native_retain(address as *mut HeapObject, count);
    } else {
        for _ in 0..count {
            counted::retain(address);
        }
    }
    object
}

extern "C" fn release_multiple(object: *mut HeapObject, count: u32) -> *mut HeapObject {
    let address = object as usize;
    if address == 0 || is_tagged_value(address) || count == 0 {
        return object;
    }
    let address = without_spare_bits(address);
    if is_native_swift_object(address) {
        native_release(address as *mut HeapObject, count);
    } else {
        for _ in 0..count {
            counted::release_for_game(address);
        }
    }
    object
}

/// Removes the bits Swift may keep in a reference's unused high and low bits.
fn without_spare_bits(address: usize) -> usize {
    if address & TAGGED_POINTER_BIT != 0 {
        // An Android pointer tag: part of the address.
        address
    } else {
        address & BRIDGE_OBJECT_POINTER_MASK
    }
}

extern "C" fn bridge_object_retain_single(object: usize) -> usize {
    bridge_object_retain_multiple(object, 1)
}

extern "C" fn bridge_object_retain_multiple(object: usize, count: u32) -> usize {
    if object == 0 || object & TAGGED_POINTER_BIT != 0 || count == 0 {
        return object;
    }
    let raw_pointer = object & BRIDGE_OBJECT_POINTER_MASK;
    if raw_pointer == 0 {
        return object;
    }
    if object & BRIDGE_OBJECT_OBJC_BIT != 0 || !is_native_swift_object(raw_pointer) {
        for _ in 0..count {
            counted::retain(raw_pointer);
        }
    } else {
        native_retain(raw_pointer as *mut HeapObject, count);
    }
    object
}

extern "C" fn bridge_object_release_single(object: usize) {
    bridge_object_release_multiple(object, 1);
}

extern "C" fn bridge_object_release_multiple(object: usize, count: u32) {
    if object == 0 || object & TAGGED_POINTER_BIT != 0 || count == 0 {
        return;
    }
    let raw_pointer = object & BRIDGE_OBJECT_POINTER_MASK;
    if raw_pointer == 0 {
        return;
    }
    if object & BRIDGE_OBJECT_OBJC_BIT != 0 || !is_native_swift_object(raw_pointer) {
        for _ in 0..count {
            counted::release_for_game(raw_pointer);
        }
    } else {
        native_release(raw_pointer as *mut HeapObject, count);
    }
}

extern "C" fn unknown_object_retain_multiple(object: usize, count: u32) -> usize {
    retain_multiple(object as *mut HeapObject, count) as usize
}

extern "C" fn unknown_object_release_multiple(object: usize, count: u32) {
    release_multiple(object as *mut HeapObject, count);
}

extern "C" fn try_retain(object: *mut HeapObject) -> *mut HeapObject {
    let address = object as usize;
    if address == 0 {
        return std::ptr::null_mut();
    }
    if is_tagged_value(address) {
        return object;
    }
    if is_native_swift_object(address) {
        if native_try_retain(object) {
            object
        } else {
            std::ptr::null_mut()
        }
    } else {
        match counted::try_retain_live(address) {
            Some(true) => object,
            Some(false) => std::ptr::null_mut(),
            None => {
                counted::retain(address);
                object
            }
        }
    }
}

extern "C" fn retain_count(object: *mut HeapObject) -> usize {
    let address = object as usize;
    if address == 0 || is_tagged_value(address) {
        return 0;
    }
    if !is_native_swift_object(address) {
        return counted::count(address)
            .or_else(|| counted::game_count(address))
            .unwrap_or(1);
    }
    let bits = unsafe { (*object).ref_counts.load(Ordering::Acquire) };
    if is_immortal_bits(bits) {
        return usize::MAX;
    }
    if has_side_table_bits(bits) {
        let entry = side_table_from_bits(bits);
        let side = unsafe { &*entry };
        if side.is_deiniting() {
            return 0;
        }
        return side.strong_extra() as usize + 1;
    }
    if bits & IS_DEINITING_BIT != 0 {
        return 0;
    }
    (((bits & STRONG_EXTRA_MASK) >> STRONG_EXTRA_SHIFT) as usize) + 1
}

extern "C" fn is_uniquely_referenced_non_objc_non_null(object: usize) -> bool {
    is_native_swift_object(object) && is_uniquely_referenced_non_null_native(object as *const HeapObject)
}

extern "C" fn is_uniquely_referenced_non_objc_non_null_bridge_object(object: usize) -> bool {
    if object == 0 || object & (TAGGED_POINTER_BIT | BRIDGE_OBJECT_OBJC_BIT) != 0 {
        return false;
    }
    let raw_pointer = object & BRIDGE_OBJECT_POINTER_MASK;
    is_uniquely_referenced_non_objc_non_null(raw_pointer)
}

extern "C" fn is_uniquely_referenced_non_null_bridge_object(object: usize) -> bool {
    is_uniquely_referenced_non_objc_non_null_bridge_object(object)
}

extern "C" fn is_uniquely_referenced_native(object: *const HeapObject) -> bool {
    !object.is_null() && is_uniquely_referenced_non_null_native(object)
}

extern "C" fn is_escaping_closure_at_file_location(
    object: *const HeapObject,
    _filename: *const u8,
    _filename_length: i32,
    _line: i32,
    _column: i32,
    _verification_type: u32,
) -> bool {
    !object.is_null() && !is_uniquely_referenced_non_null_native(object)
}

fn destroy_native_object(object: *mut HeapObject) {
    let metadata = unsafe { (*object).metadata };
    let destroy = if metadata.is_null() {
        0
    } else {
        unsafe { *((metadata as *const u8).offset(HEAP_METADATA_DESTROY_OFFSET) as *const usize) }
    };
    if destroy == 0 {
        finalize_object_storage(object);
    } else {
        // A Swift destructor takes `self` in x20.
        unsafe { ios_swift_call_with_self(destroy, object as usize) };
    }
}

fn finalize_object_storage(object: *mut HeapObject) {
    if object.is_null() {
        return;
    }
    super::actors::forget_executor_queue(object as usize);
    let header = unsafe { &*object };
    loop {
        let bits = header.ref_counts.load(Ordering::Acquire);
        if is_immortal_bits(bits) {
            return;
        }
        if has_side_table_bits(bits) {
            let entry = side_table_from_bits(bits);
            let side = unsafe { &*entry };
            side.begin_deiniting();
            let previous = side.unowned.fetch_sub(1, Ordering::AcqRel);
            if previous <= 1 {
                side.object.store(0, Ordering::Release);
                release_side_table_weak(entry);
                guest_deallocate(object as *mut u8);
            }
            return;
        }
        let unowned = (bits & UNOWNED_MASK) >> UNOWNED_SHIFT;
        if unowned <= 1 {
            guest_deallocate(object as *mut u8);
            return;
        }
        let updated = (bits - UNOWNED_ONE) | IS_DEINITING_BIT;
        if header
            .ref_counts
            .compare_exchange_weak(bits, updated, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return;
        }
    }
}
