//! Swift 5 unowned and weak reference operations for native and unknown objects.
//!
//! Used by `super::register` to implement `swift_unowned*`, `swift_unknownObjectUnowned*`,
//! `swift_weak*`, and `swift_unknownObjectWeak*` with exact 1-word ARM64 reference layouts.
//!
//! Uses `super::side_table` helpers, `super::heap_object` ARC functions,
//! `crate::apple::shared::counted` for Objective-C weak references, and `crate::loader::report`.
//!
//! Main parts, in order: tagging constants, registration, native unowned operations,
//! unknown-object unowned operations, native weak operations, and unknown-object weak operations.

use std::sync::atomic::Ordering;

use crate::apple::shared::counted;
use crate::loader::report;
use crate::loader::symbols::Registry;

use super::heap_object::{is_deallocating, native_release, native_try_retain};
use super::side_table::{
    ensure_side_table, has_side_table_bits, is_immortal_bits, release_side_table_weak, side_table_from_bits,
    SideTableEntry, UNOWNED_MASK, UNOWNED_SHIFT,
};
use super::{guest_deallocate, is_native_swift_object, is_tagged_value, HeapObject};

/// Low bit tagging a native Swift `SideTableEntry` pointer inside an unknown-object weak slot.
const UNKNOWN_WEAK_NATIVE_TAG: usize = 1;
/// Bit 1 tagging an immortal `HeapObject` stored directly in a native weak slot without a side table.
const IMMORTAL_WEAK_TAG: usize = 2;
/// Maximum inline 31-bit unowned count before promoting to a side table.
const UNOWNED_MAX: u64 = (1u64 << 31) - 1;

/// Registers all native and unknown-object unowned and weak reference entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_unownedRetain", unowned_retain_single as usize);
    registry.function("swift_unownedRetain_n", unowned_retain_multiple as usize);
    registry.function("swift_unownedRelease", unowned_release_single as usize);
    registry.function("swift_unownedRelease_n", unowned_release_multiple as usize);
    registry.function("swift_unownedRetainStrong", unowned_retain_strong as usize);
    registry.function(
        "swift_unownedRetainStrongAndRelease",
        unowned_retain_strong_and_release as usize,
    );
    registry.function("swift_unownedCheck", unowned_check as usize);
    registry.function("swift_unownedRetainCount", unowned_retain_count as usize);

    registry.function("swift_unknownObjectUnownedInit", unknown_unowned_init as usize);
    registry.function("swift_unknownObjectUnownedAssign", unknown_unowned_assign as usize);
    registry.function("swift_unknownObjectUnownedCopyInit", unknown_unowned_copy_init as usize);
    registry.function(
        "swift_unknownObjectUnownedCopyAssign",
        unknown_unowned_copy_assign as usize,
    );
    registry.function("swift_unknownObjectUnownedTakeInit", unknown_unowned_take_init as usize);
    registry.function(
        "swift_unknownObjectUnownedTakeAssign",
        unknown_unowned_take_assign as usize,
    );
    registry.function(
        "swift_unknownObjectUnownedLoadStrong",
        unknown_unowned_load_strong as usize,
    );
    registry.function(
        "swift_unknownObjectUnownedTakeStrong",
        unknown_unowned_take_strong as usize,
    );
    registry.function("swift_unknownObjectUnownedDestroy", unknown_unowned_destroy as usize);

    registry.function("swift_weakInit", weak_init as usize);
    registry.function("swift_weakAssign", weak_assign as usize);
    registry.function("swift_weakLoadStrong", weak_load_strong as usize);
    registry.function("swift_weakTakeStrong", weak_take_strong as usize);
    registry.function("swift_weakDestroy", weak_destroy as usize);
    registry.function("swift_weakCopyInit", weak_copy_init as usize);
    registry.function("swift_weakCopyAssign", weak_copy_assign as usize);
    registry.function("swift_weakTakeInit", weak_take_init as usize);
    registry.function("swift_weakTakeAssign", weak_take_assign as usize);

    registry.function("swift_unknownObjectWeakInit", unknown_weak_init as usize);
    registry.function("swift_unknownObjectWeakAssign", unknown_weak_assign as usize);
    registry.function("swift_unknownObjectWeakLoadStrong", unknown_weak_load_strong as usize);
    registry.function("swift_unknownObjectWeakTakeStrong", unknown_weak_take_strong as usize);
    registry.function("swift_unknownObjectWeakDestroy", unknown_weak_destroy as usize);
    registry.function("swift_unknownObjectWeakCopyInit", unknown_weak_copy_init as usize);
    registry.function("swift_unknownObjectWeakCopyAssign", unknown_weak_copy_assign as usize);
    registry.function("swift_unknownObjectWeakTakeInit", unknown_weak_take_init as usize);
    registry.function("swift_unknownObjectWeakTakeAssign", unknown_weak_take_assign as usize);
}

// ----- Native unowned references -----

extern "C" fn unowned_retain_single(object: *mut HeapObject) -> *mut HeapObject {
    unowned_retain_multiple(object, 1)
}

extern "C" fn unowned_retain_multiple(object: *mut HeapObject, count: i32) -> *mut HeapObject {
    if object.is_null() || count <= 0 || !is_native_swift_object(object as usize) {
        return object;
    }
    let header = unsafe { &*object };
    let increment = count as u64;
    loop {
        let bits = header.ref_counts.load(Ordering::Relaxed);
        if is_immortal_bits(bits) {
            return object;
        }
        if has_side_table_bits(bits) {
            let entry = side_table_from_bits(bits);
            unsafe { (*entry).unowned.fetch_add(count as u32, Ordering::Relaxed) };
            return object;
        }
        let current = (bits & UNOWNED_MASK) >> UNOWNED_SHIFT;
        if current + increment > UNOWNED_MAX {
            if let Some(entry) = ensure_side_table(object) {
                unsafe { (*entry).unowned.fetch_add(count as u32, Ordering::Relaxed) };
            }
            return object;
        }
        let updated = bits + (increment << UNOWNED_SHIFT);
        if header
            .ref_counts
            .compare_exchange_weak(bits, updated, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            return object;
        }
    }
}

extern "C" fn unowned_release_single(object: *mut HeapObject) {
    unowned_release_multiple(object, 1);
}

extern "C" fn unowned_release_multiple(object: *mut HeapObject, count: i32) {
    if object.is_null() || count <= 0 || !is_native_swift_object(object as usize) {
        return;
    }
    let header = unsafe { &*object };
    let decrement = count as u64;
    loop {
        let bits = header.ref_counts.load(Ordering::Acquire);
        if is_immortal_bits(bits) {
            return;
        }
        if has_side_table_bits(bits) {
            let entry = side_table_from_bits(bits);
            let side = unsafe { &*entry };
            let previous = side.unowned.fetch_sub(count as u32, Ordering::AcqRel);
            if previous <= count as u32 {
                side.object.store(0, Ordering::Release);
                release_side_table_weak(entry);
                guest_deallocate(object as *mut u8);
            }
            return;
        }
        let current = (bits & UNOWNED_MASK) >> UNOWNED_SHIFT;
        if current <= decrement {
            guest_deallocate(object as *mut u8);
            return;
        }
        let updated = bits - (decrement << UNOWNED_SHIFT);
        if header
            .ref_counts
            .compare_exchange_weak(bits, updated, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return;
        }
    }
}

extern "C" fn unowned_retain_strong(object: *mut HeapObject) -> *mut HeapObject {
    if object.is_null() {
        return std::ptr::null_mut();
    }
    if !is_native_swift_object(object as usize) {
        counted::retain(object as usize);
        return object;
    }
    if !native_try_retain(object) {
        trap_deallocated_unowned(object as usize);
    }
    object
}

extern "C" fn unowned_retain_strong_and_release(object: *mut HeapObject) {
    if object.is_null() {
        return;
    }
    unowned_retain_strong(object);
    unowned_release_single(object);
}

extern "C" fn unowned_check(object: *mut HeapObject) {
    if !object.is_null() && is_deallocating(object) {
        trap_deallocated_unowned(object as usize);
    }
}

extern "C" fn unowned_retain_count(object: *const HeapObject) -> usize {
    if object.is_null() || !is_native_swift_object(object as usize) {
        return 0;
    }
    let bits = unsafe { (*object).ref_counts.load(Ordering::Acquire) };
    if is_immortal_bits(bits) {
        return usize::MAX;
    }
    if has_side_table_bits(bits) {
        let entry = side_table_from_bits(bits);
        return unsafe { (*entry).unowned.load(Ordering::Acquire) as usize };
    }
    ((bits & UNOWNED_MASK) >> UNOWNED_SHIFT) as usize
}

// ----- Unknown-object unowned references -----

extern "C" fn unknown_unowned_init(reference: *mut usize, value: usize) -> *mut usize {
    if reference.is_null() {
        return reference;
    }
    unsafe { *reference = 0 };
    store_unknown_unowned(reference, value);
    reference
}

extern "C" fn unknown_unowned_assign(reference: *mut usize, value: usize) -> *mut usize {
    if reference.is_null() {
        return reference;
    }
    destroy_unknown_unowned(reference);
    store_unknown_unowned(reference, value);
    reference
}

extern "C" fn unknown_unowned_copy_init(destination: *mut usize, source: *mut usize) -> *mut usize {
    if destination.is_null() {
        return destination;
    }
    let loaded = load_unknown_unowned_strong(source);
    unknown_unowned_init(destination, loaded);
    release_unknown_strong(loaded);
    destination
}

extern "C" fn unknown_unowned_copy_assign(destination: *mut usize, source: *mut usize) -> *mut usize {
    if destination.is_null() || destination == source {
        return destination;
    }
    let loaded = load_unknown_unowned_strong(source);
    unknown_unowned_assign(destination, loaded);
    release_unknown_strong(loaded);
    destination
}

extern "C" fn unknown_unowned_take_init(destination: *mut usize, source: *mut usize) -> *mut usize {
    if destination.is_null() || source.is_null() {
        return destination;
    }
    let current = unsafe { *source };
    if current == 0 || is_tagged_value(current) || is_native_swift_object(current) {
        unsafe {
            *destination = current;
            *source = 0;
        }
    } else {
        let loaded = counted::load_weak_retained(source);
        unsafe { *destination = 0 };
        counted::store_weak(destination, loaded);
        counted::store_weak(source, 0);
        counted::release(loaded);
    }
    destination
}

extern "C" fn unknown_unowned_take_assign(destination: *mut usize, source: *mut usize) -> *mut usize {
    if destination.is_null() || destination == source {
        return destination;
    }
    destroy_unknown_unowned(destination);
    unknown_unowned_take_init(destination, source)
}

extern "C" fn unknown_unowned_load_strong(reference: *mut usize) -> usize {
    load_unknown_unowned_strong(reference)
}

extern "C" fn unknown_unowned_take_strong(reference: *mut usize) -> usize {
    let loaded = load_unknown_unowned_strong(reference);
    destroy_unknown_unowned(reference);
    loaded
}

extern "C" fn unknown_unowned_destroy(reference: *mut usize) {
    destroy_unknown_unowned(reference);
}

// ----- Native weak references -----

extern "C" fn weak_init(reference: *mut usize, value: *mut HeapObject) -> *mut usize {
    if reference.is_null() {
        return reference;
    }
    let stored = create_native_weak_entry(value);
    unsafe { *reference = stored };
    reference
}

extern "C" fn weak_assign(reference: *mut usize, value: *mut HeapObject) -> *mut usize {
    if reference.is_null() {
        return reference;
    }
    let fresh = create_native_weak_entry(value);
    let previous = unsafe { std::mem::replace(&mut *reference, fresh) };
    release_native_weak_entry(previous);
    reference
}

extern "C" fn weak_load_strong(reference: *mut usize) -> *mut HeapObject {
    if reference.is_null() {
        return std::ptr::null_mut();
    }
    load_native_weak_strong(unsafe { *reference })
}

extern "C" fn weak_take_strong(reference: *mut usize) -> *mut HeapObject {
    if reference.is_null() {
        return std::ptr::null_mut();
    }
    let previous = unsafe { std::mem::replace(&mut *reference, 0) };
    let loaded = load_native_weak_strong(previous);
    release_native_weak_entry(previous);
    loaded
}

extern "C" fn weak_destroy(reference: *mut usize) {
    if reference.is_null() {
        return;
    }
    let previous = unsafe { std::mem::replace(&mut *reference, 0) };
    release_native_weak_entry(previous);
}

extern "C" fn weak_copy_init(destination: *mut usize, source: *mut usize) -> *mut usize {
    if destination.is_null() {
        return destination;
    }
    let entry_word = if source.is_null() { 0 } else { unsafe { *source } };
    retain_native_weak_entry(entry_word);
    unsafe { *destination = entry_word };
    destination
}

extern "C" fn weak_copy_assign(destination: *mut usize, source: *mut usize) -> *mut usize {
    if destination.is_null() || destination == source {
        return destination;
    }
    let entry_word = if source.is_null() { 0 } else { unsafe { *source } };
    retain_native_weak_entry(entry_word);
    let previous = unsafe { std::mem::replace(&mut *destination, entry_word) };
    release_native_weak_entry(previous);
    destination
}

extern "C" fn weak_take_init(destination: *mut usize, source: *mut usize) -> *mut usize {
    if destination.is_null() || source.is_null() {
        return destination;
    }
    unsafe {
        *destination = *source;
        *source = 0;
    }
    destination
}

extern "C" fn weak_take_assign(destination: *mut usize, source: *mut usize) -> *mut usize {
    if destination.is_null() || destination == source {
        return destination;
    }
    weak_destroy(destination);
    weak_take_init(destination, source)
}

// ----- Unknown-object weak references -----

extern "C" fn unknown_weak_init(reference: *mut usize, value: usize) -> *mut usize {
    if reference.is_null() {
        return reference;
    }
    unsafe { *reference = 0 };
    store_unknown_weak(reference, value);
    reference
}

extern "C" fn unknown_weak_assign(reference: *mut usize, value: usize) -> *mut usize {
    if reference.is_null() {
        return reference;
    }
    destroy_unknown_weak(reference);
    store_unknown_weak(reference, value);
    reference
}

extern "C" fn unknown_weak_load_strong(reference: *mut usize) -> usize {
    if reference.is_null() {
        return 0;
    }
    let word = unsafe { *reference };
    if word == 0 {
        return 0;
    }
    if is_tagged_value(word) {
        return word;
    }
    if word & UNKNOWN_WEAK_NATIVE_TAG != 0 {
        return load_native_weak_strong(word & !UNKNOWN_WEAK_NATIVE_TAG) as usize;
    }
    counted::load_weak_retained(reference)
}

extern "C" fn unknown_weak_take_strong(reference: *mut usize) -> usize {
    let loaded = unknown_weak_load_strong(reference);
    destroy_unknown_weak(reference);
    loaded
}

extern "C" fn unknown_weak_destroy(reference: *mut usize) {
    destroy_unknown_weak(reference);
}

extern "C" fn unknown_weak_copy_init(destination: *mut usize, source: *mut usize) -> *mut usize {
    if destination.is_null() {
        return destination;
    }
    let loaded = unknown_weak_load_strong(source);
    unknown_weak_init(destination, loaded);
    release_unknown_strong(loaded);
    destination
}

extern "C" fn unknown_weak_copy_assign(destination: *mut usize, source: *mut usize) -> *mut usize {
    if destination.is_null() || destination == source {
        return destination;
    }
    let loaded = unknown_weak_load_strong(source);
    unknown_weak_assign(destination, loaded);
    release_unknown_strong(loaded);
    destination
}

extern "C" fn unknown_weak_take_init(destination: *mut usize, source: *mut usize) -> *mut usize {
    if destination.is_null() || source.is_null() {
        return destination;
    }
    let word = unsafe { *source };
    if word == 0 || is_tagged_value(word) || word & UNKNOWN_WEAK_NATIVE_TAG != 0 {
        unsafe {
            *destination = word;
            *source = 0;
        }
    } else {
        let loaded = counted::load_weak_retained(source);
        unsafe { *destination = 0 };
        counted::store_weak(destination, loaded);
        counted::store_weak(source, 0);
        counted::release(loaded);
    }
    destination
}

extern "C" fn unknown_weak_take_assign(destination: *mut usize, source: *mut usize) -> *mut usize {
    if destination.is_null() || destination == source {
        return destination;
    }
    destroy_unknown_weak(destination);
    unknown_weak_take_init(destination, source)
}

// ----- Private helpers -----

fn store_unknown_unowned(reference: *mut usize, value: usize) {
    if value == 0 || is_tagged_value(value) {
        unsafe { *reference = value };
    } else if is_native_swift_object(value) {
        unowned_retain_single(value as *mut HeapObject);
        unsafe { *reference = value };
    } else {
        counted::store_weak(reference, value);
    }
}

fn destroy_unknown_unowned(reference: *mut usize) {
    if reference.is_null() {
        return;
    }
    let current = unsafe { *reference };
    if current == 0 || is_tagged_value(current) {
        unsafe { *reference = 0 };
    } else if is_native_swift_object(current) {
        unsafe { *reference = 0 };
        unowned_release_single(current as *mut HeapObject);
    } else {
        counted::store_weak(reference, 0);
    }
}

fn load_unknown_unowned_strong(reference: *mut usize) -> usize {
    if reference.is_null() {
        return 0;
    }
    let current = unsafe { *reference };
    if current == 0 || is_tagged_value(current) {
        return current;
    }
    if is_native_swift_object(current) {
        return unowned_retain_strong(current as *mut HeapObject) as usize;
    }
    let loaded = counted::load_weak_retained(reference);
    if loaded == 0 {
        trap_deallocated_unowned(current);
    }
    loaded
}

fn store_unknown_weak(reference: *mut usize, value: usize) {
    if value == 0 || is_tagged_value(value) {
        unsafe { *reference = value };
    } else if is_native_swift_object(value) {
        let entry = create_native_weak_entry(value as *mut HeapObject);
        let tagged = if entry == 0 { 0 } else { entry | UNKNOWN_WEAK_NATIVE_TAG };
        unsafe { *reference = tagged };
    } else {
        counted::store_weak(reference, value);
    }
}

fn destroy_unknown_weak(reference: *mut usize) {
    if reference.is_null() {
        return;
    }
    let word = unsafe { *reference };
    if word == 0 || is_tagged_value(word) {
        unsafe { *reference = 0 };
    } else if word & UNKNOWN_WEAK_NATIVE_TAG != 0 {
        unsafe { *reference = 0 };
        release_native_weak_entry(word & !UNKNOWN_WEAK_NATIVE_TAG);
    } else {
        counted::store_weak(reference, 0);
    }
}

fn create_native_weak_entry(object: *mut HeapObject) -> usize {
    if object.is_null() || is_deallocating(object) {
        return 0;
    }
    let bits = unsafe { (*object).ref_counts.load(Ordering::Acquire) };
    if is_immortal_bits(bits) {
        return (object as usize) | IMMORTAL_WEAK_TAG;
    }
    let Some(entry) = ensure_side_table(object) else {
        return (object as usize) | IMMORTAL_WEAK_TAG;
    };
    let side = unsafe { &*entry };
    if side.is_deiniting() {
        return 0;
    }
    side.weak.fetch_add(1, Ordering::Relaxed);
    entry as usize
}

fn retain_native_weak_entry(entry_word: usize) {
    if entry_word == 0 || entry_word & IMMORTAL_WEAK_TAG != 0 {
        return;
    }
    let entry = entry_word as *mut SideTableEntry;
    unsafe { (*entry).weak.fetch_add(1, Ordering::Relaxed) };
}

fn release_native_weak_entry(entry_word: usize) {
    if entry_word == 0 || entry_word & IMMORTAL_WEAK_TAG != 0 {
        return;
    }
    release_side_table_weak(entry_word as *mut SideTableEntry);
}

fn load_native_weak_strong(entry_word: usize) -> *mut HeapObject {
    if entry_word == 0 {
        return std::ptr::null_mut();
    }
    if entry_word & IMMORTAL_WEAK_TAG != 0 {
        return (entry_word & !IMMORTAL_WEAK_TAG) as *mut HeapObject;
    }
    let entry = entry_word as *mut SideTableEntry;
    let side = unsafe { &*entry };
    // Counted in the side table first: the object itself may be on its way out.
    if !side.try_retain_strong() {
        return std::ptr::null_mut();
    }
    side.object.load(Ordering::Acquire) as usize as *mut HeapObject
}

fn release_unknown_strong(object: usize) {
    if object == 0 || is_tagged_value(object) {
        return;
    }
    if is_native_swift_object(object) {
        native_release(object as *mut HeapObject, 1);
    } else {
        counted::release_for_game(object);
    }
}

fn trap_deallocated_unowned(address: usize) -> ! {
    crate::log!("STOP: attempted to read a deallocated Swift unowned reference ({address:#x})");
    report::finish(1);
}
