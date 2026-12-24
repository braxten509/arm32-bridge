//! Swift 5 memory exclusivity tracking and array value-witness loops.
//!
//! Used by `super::register` to implement `swift_beginAccess` / `swift_endAccess` and the seven
//! `swift_array*` bulk witness helpers, and by `super::concurrency` around each job.
//!
//! Uses `super` ABI helpers and `crate::loader::{report, symbols}`.
//!
//! Main parts, in order: flag constants, `AccessRecord`, registration, the per-job access list
//! swap, exclusivity tracking entry points, and array value-witness loops.

use std::cell::Cell;

use crate::loader::symbols::Registry;

use super::{value_witness_table, Metadata, ValueWitnessTable, VWT_IS_NON_BITWISE_TAKABLE, VWT_IS_NON_POD};

/// `ExclusivityFlags`: bit 0 selects Read (0) vs Modify (1).
const ACCESS_ACTION_MASK: usize = 0x1;
/// `ExclusivityFlags`: modify access action value.
const ACCESS_ACTION_MODIFY: usize = 0x1;
/// `ExclusivityFlags`: bit 5 enables dynamic exclusivity tracking (`SWIFT_ACCESS_TRACKING`).
const ACCESS_TRACKING_BIT: usize = 0x20;
/// `ExclusivityFlags`: bit 6 requests a warning instead of aborting on conflict.
const ACCESS_NO_ABORT_BIT: usize = 0x40;
/// Active access node stored inline inside the caller's 3- or 4-word `ValueBuffer` (24 bytes).
#[repr(C)]
struct AccessRecord {
    pointer: usize,
    next: *mut AccessRecord,
    flags: usize,
}

thread_local! {
    /// Head of this thread's active dynamic exclusivity accesses (intrusive linked list).
    static ACTIVE_ACCESSES: Cell<*mut AccessRecord> = const { Cell::new(std::ptr::null_mut()) };
}

/// Registers exclusivity tracking and array witness loop entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_beginAccess", begin_access as usize);
    registry.function("swift_endAccess", end_access as usize);

    registry.function("swift_arrayInitWithCopy", array_init_with_copy as usize);
    registry.function(
        "swift_arrayInitWithTakeFrontToBack",
        array_init_with_take_front_to_back as usize,
    );
    registry.function(
        "swift_arrayInitWithTakeBackToFront",
        array_init_with_take_back_to_front as usize,
    );
    registry.function(
        "swift_arrayAssignWithCopyFrontToBack",
        array_assign_with_copy_front_to_back as usize,
    );
    registry.function(
        "swift_arrayAssignWithCopyBackToFront",
        array_assign_with_copy_back_to_front as usize,
    );
    registry.function("swift_arrayAssignWithTake", array_assign_with_take as usize);
    registry.function("swift_arrayDestroy", array_destroy as usize);
}

/// Replaces this thread's list of accesses in progress, returning the old one.
///
/// Each Swift job starts with its own list: a task that suspends leaves its records behind.
pub(super) fn swap_active_accesses(accesses: usize) -> usize {
    ACTIVE_ACCESSES.with(|cell| cell.replace(accesses as *mut AccessRecord)) as usize
}

/// Begins a tracked read or modify access to `pointer`, recording it in caller-owned `buffer`.
extern "C" fn begin_access(pointer: *mut u8, buffer: *mut u8, flags: usize, program_counter: *const u8) {
    if buffer.is_null() {
        return;
    }
    let record = buffer as *mut AccessRecord;
    if pointer.is_null() || flags & ACCESS_TRACKING_BIT == 0 {
        unsafe {
            std::ptr::write(
                record,
                AccessRecord {
                    pointer: 0,
                    next: std::ptr::null_mut(),
                    flags: 0,
                },
            );
        }
        return;
    }

    let target_address = pointer as usize;
    let is_modify = flags & ACCESS_ACTION_MASK == ACCESS_ACTION_MODIFY;
    let head = ACTIVE_ACCESSES.with(Cell::get);
    let mut cursor = head;
    while !cursor.is_null() {
        let active = unsafe { &*cursor };
        if active.pointer == target_address {
            let active_is_modify = active.flags & ACCESS_ACTION_MASK == ACCESS_ACTION_MODIFY;
            if is_modify || active_is_modify {
                crate::log!(
                    "Swift exclusivity conflict on {target_address:#x} (pc {:#x}, new_modify={is_modify}, active_modify={active_is_modify})",
                    program_counter as usize
                );
                if flags & ACCESS_NO_ABORT_BIT == 0 {
                    crate::loader::report::finish(1);
                }
                break;
            }
        }
        cursor = active.next;
    }

    unsafe {
        std::ptr::write(
            record,
            AccessRecord {
                pointer: target_address,
                next: head,
                flags,
            },
        );
    }
    ACTIVE_ACCESSES.with(|cell| cell.set(record));
}

/// Ends a tracked access previously started with `swift_beginAccess` on `buffer`.
extern "C" fn end_access(buffer: *mut u8) {
    if buffer.is_null() {
        return;
    }
    let record = buffer as *mut AccessRecord;
    if unsafe { (*record).pointer } == 0 {
        return;
    }
    ACTIVE_ACCESSES.with(|cell| {
        let head = cell.get();
        if head == record {
            cell.set(unsafe { (*record).next });
            return;
        }
        let mut previous = head;
        while !previous.is_null() {
            let next = unsafe { (*previous).next };
            if next == record {
                unsafe { (*previous).next = (*record).next };
                return;
            }
            previous = next;
        }
    });
    unsafe {
        (*record).pointer = 0;
        (*record).next = std::ptr::null_mut();
    }
}

/// Initializes `count` elements in `destination` by copying from `source` via `ValueWitnessTable`.
extern "C" fn array_init_with_copy(
    destination: *mut u8,
    source: *mut u8,
    count: usize,
    type_metadata: *const Metadata,
) {
    let Some(witness) = array_witness(destination, source, count, type_metadata) else {
        return;
    };
    let stride = witness.stride;
    if witness.flags & VWT_IS_NON_POD == 0 {
        unsafe { std::ptr::copy_nonoverlapping(source, destination, count.saturating_mul(stride)) };
        return;
    }
    for index in 0..count {
        let offset = index * stride;
        unsafe {
            (witness.initialize_with_copy)(destination.add(offset), source.add(offset), type_metadata);
        }
    }
}

/// Moves `count` elements front-to-back into uninitialized `destination` via `ValueWitnessTable`.
extern "C" fn array_init_with_take_front_to_back(
    destination: *mut u8,
    source: *mut u8,
    count: usize,
    type_metadata: *const Metadata,
) {
    let Some(witness) = array_witness(destination, source, count, type_metadata) else {
        return;
    };
    let stride = witness.stride;
    if witness.flags & VWT_IS_NON_BITWISE_TAKABLE == 0 {
        unsafe { std::ptr::copy(source, destination, count.saturating_mul(stride)) };
        return;
    }
    for index in 0..count {
        let offset = index * stride;
        unsafe {
            (witness.initialize_with_take)(destination.add(offset), source.add(offset), type_metadata);
        }
    }
}

/// Moves `count` elements back-to-front into uninitialized `destination` via `ValueWitnessTable`.
extern "C" fn array_init_with_take_back_to_front(
    destination: *mut u8,
    source: *mut u8,
    count: usize,
    type_metadata: *const Metadata,
) {
    let Some(witness) = array_witness(destination, source, count, type_metadata) else {
        return;
    };
    let stride = witness.stride;
    if witness.flags & VWT_IS_NON_BITWISE_TAKABLE == 0 {
        unsafe { std::ptr::copy(source, destination, count.saturating_mul(stride)) };
        return;
    }
    for index in (0..count).rev() {
        let offset = index * stride;
        unsafe {
            (witness.initialize_with_take)(destination.add(offset), source.add(offset), type_metadata);
        }
    }
}

/// Assigns `count` elements front-to-back by copying from `source` into initialized `destination`.
extern "C" fn array_assign_with_copy_front_to_back(
    destination: *mut u8,
    source: *mut u8,
    count: usize,
    type_metadata: *const Metadata,
) {
    let Some(witness) = array_witness(destination, source, count, type_metadata) else {
        return;
    };
    let stride = witness.stride;
    if witness.flags & VWT_IS_NON_POD == 0 {
        unsafe { std::ptr::copy(source, destination, count.saturating_mul(stride)) };
        return;
    }
    for index in 0..count {
        let offset = index * stride;
        unsafe {
            (witness.assign_with_copy)(destination.add(offset), source.add(offset), type_metadata);
        }
    }
}

/// Assigns `count` elements back-to-front by copying from `source` into initialized `destination`.
extern "C" fn array_assign_with_copy_back_to_front(
    destination: *mut u8,
    source: *mut u8,
    count: usize,
    type_metadata: *const Metadata,
) {
    let Some(witness) = array_witness(destination, source, count, type_metadata) else {
        return;
    };
    let stride = witness.stride;
    if witness.flags & VWT_IS_NON_POD == 0 {
        unsafe { std::ptr::copy(source, destination, count.saturating_mul(stride)) };
        return;
    }
    for index in (0..count).rev() {
        let offset = index * stride;
        unsafe {
            (witness.assign_with_copy)(destination.add(offset), source.add(offset), type_metadata);
        }
    }
}

/// Assigns `count` elements by taking from `source` into initialized `destination`.
extern "C" fn array_assign_with_take(
    destination: *mut u8,
    source: *mut u8,
    count: usize,
    type_metadata: *const Metadata,
) {
    let Some(witness) = array_witness(destination, source, count, type_metadata) else {
        return;
    };
    let stride = witness.stride;
    if witness.flags & VWT_IS_NON_POD == 0 {
        unsafe { std::ptr::copy(source, destination, count.saturating_mul(stride)) };
        return;
    }
    for index in 0..count {
        let offset = index * stride;
        unsafe {
            (witness.assign_with_take)(destination.add(offset), source.add(offset), type_metadata);
        }
    }
}

/// Destroys `count` elements starting at `begin` via `ValueWitnessTable`.
extern "C" fn array_destroy(begin: *mut u8, count: usize, type_metadata: *const Metadata) {
    if begin.is_null() || count == 0 || type_metadata.is_null() {
        return;
    }
    let witness = unsafe { value_witness_table(type_metadata) };
    if witness.is_null() {
        return;
    }
    let witness_ref = unsafe { &*witness };
    if witness_ref.flags & VWT_IS_NON_POD == 0 {
        return;
    }
    let stride = witness_ref.stride;
    for index in 0..count {
        unsafe { (witness_ref.destroy)(begin.add(index * stride), type_metadata) };
    }
}

fn array_witness(
    destination: *mut u8,
    source: *mut u8,
    count: usize,
    type_metadata: *const Metadata,
) -> Option<&'static ValueWitnessTable> {
    if destination.is_null() || source.is_null() || count == 0 || type_metadata.is_null() {
        return None;
    }
    let witness = unsafe { value_witness_table(type_metadata) };
    if witness.is_null() {
        None
    } else {
        Some(unsafe { &*witness })
    }
}
