//! Swift 5 heap value boxes (`swift_allocBox`, `swift_makeBoxUnique`, `swift_projectBox`).
//!
//! Used by `super::register`, `super::casting`, and `super::value_witnesses` for heap-captured
//! closure variables and out-of-line existential payloads.
//!
//! Uses `super` ABI helpers, `super::heap_object` for allocation and ARC,
//! `crate::loader::symbols::{leak, Registry}`, and `rustc_hash`.
//!
//! Main parts, in order: `BoxHeapMetadata` and caches, registration, public box entry points,
//! and private box metadata builders and destructor.

use std::sync::atomic::AtomicU64;
use std::sync::{Mutex, OnceLock};

use rustc_hash::FxHashMap as HashMap;

use crate::loader::symbols::{leak, Registry};

use super::heap_object::{alloc_object, dealloc_object, is_uniquely_referenced_non_null_native, release_single};
use super::side_table::IMMORTAL_REF_COUNTS;
use super::{
    align_up, guest_allocate, value_witness_table, BoxPair, HeapMetadata, HeapObject, Metadata, ValueWitnessTable,
    HEAP_OBJECT_HEADER_SIZE, METADATA_KIND_HEAP_LOCAL_VARIABLE, MINIMUM_ALIGNMENT_MASK, VWT_ALIGNMENT_MASK,
};

/// Full heap metadata layout allocated for Swift value boxes (`swift_allocBox`).
#[repr(C)]
struct BoxHeapMetadata {
    destroy: extern "C" fn(*mut HeapObject),
    value_witness: *const ValueWitnessTable,
    kind: usize,
    captured_type: *const Metadata,
    payload_offset: usize,
    total_size: usize,
    align_mask: usize,
}

static BOX_METADATA_CACHE: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
static EMPTY_BOX: OnceLock<usize> = OnceLock::new();

/// Registers Swift value-box runtime entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_allocBox", alloc_box as usize);
    registry.function("swift_makeBoxUnique", make_box_unique as usize);
    registry.function("swift_deallocBox", dealloc_box as usize);
    registry.function("swift_projectBox", project_box as usize);
    registry.function("swift_allocEmptyBox", alloc_empty_box as usize);
}

/// Allocates a Swift heap box holding a value described by `type_metadata`.
pub(super) extern "C" fn alloc_box(type_metadata: *const Metadata) -> BoxPair {
    let box_metadata = box_metadata_for(type_metadata);
    let (payload_offset, total_size, align_mask) = unsafe {
        let record = &*box_metadata_header(box_metadata);
        (record.payload_offset, record.total_size, record.align_mask)
    };
    let object = alloc_object(box_metadata, total_size, align_mask);
    if object.is_null() {
        return BoxPair {
            object: std::ptr::null_mut(),
            buffer: std::ptr::null_mut(),
        };
    }
    let buffer = unsafe { (object as *mut u8).add(payload_offset) };
    BoxPair { object, buffer }
}

/// Ensures the box referenced in `buffer` is uniquely owned, copying its payload if shared.
extern "C" fn make_box_unique(buffer: *mut u8, type_metadata: *const Metadata, align_mask: usize) -> BoxPair {
    if buffer.is_null() {
        return BoxPair {
            object: std::ptr::null_mut(),
            buffer: std::ptr::null_mut(),
        };
    }
    let slot = buffer as *mut *mut HeapObject;
    let existing_box = unsafe { *slot };
    let header_offset = align_up(HEAP_OBJECT_HEADER_SIZE, align_mask);
    if !existing_box.is_null() && is_uniquely_referenced_non_null_native(existing_box) {
        let value_address = unsafe { (existing_box as *mut u8).add(header_offset) };
        return BoxPair {
            object: existing_box,
            buffer: value_address,
        };
    }
    let fresh = alloc_box(type_metadata);
    if !existing_box.is_null() && !fresh.buffer.is_null() {
        let old_value = unsafe { (existing_box as *mut u8).add(header_offset) };
        let witness = unsafe { value_witness_table(type_metadata) };
        if !witness.is_null() {
            unsafe { ((*witness).initialize_with_copy)(fresh.buffer, old_value, type_metadata) };
        }
    }
    unsafe { *slot = fresh.object };
    release_single(existing_box);
    fresh
}

/// Deallocates an uninitialized Swift value box without destroying its payload.
extern "C" fn dealloc_box(object: *mut HeapObject) {
    dealloc_object(object, 0, 0);
}

/// Projects the address of the stored value inside a Swift value box.
extern "C" fn project_box(object: *mut HeapObject) -> *mut u8 {
    if object.is_null() {
        return std::ptr::null_mut();
    }
    let metadata = unsafe { (*object).metadata };
    let offset = if !metadata.is_null() && unsafe { (*metadata).kind } == METADATA_KIND_HEAP_LOCAL_VARIABLE {
        unsafe { (*box_metadata_header(metadata)).payload_offset }
    } else {
        HEAP_OBJECT_HEADER_SIZE
    };
    unsafe { (object as *mut u8).add(offset) }
}

/// Returns the immortal singleton empty box for zero-sized captured values.
extern "C" fn alloc_empty_box() -> *mut HeapObject {
    let address = *EMPTY_BOX.get_or_init(|| {
        let empty_metadata = box_metadata_for(std::ptr::null());
        // From the game heap, so it reads as a Swift object on Android too.
        let object = guest_allocate(HEAP_OBJECT_HEADER_SIZE, MINIMUM_ALIGNMENT_MASK) as *mut HeapObject;
        if !object.is_null() {
            let header = HeapObject {
                metadata: empty_metadata,
                ref_counts: AtomicU64::new(IMMORTAL_REF_COUNTS),
            };
            unsafe { std::ptr::write(object, header) };
        }
        object as usize
    });
    address as *mut HeapObject
}

extern "C" fn destroy_box_object(object: *mut HeapObject) {
    if object.is_null() {
        return;
    }
    let metadata = unsafe { (*object).metadata };
    let (captured_type, payload_offset, total_size, align_mask) = unsafe {
        let record = &*box_metadata_header(metadata);
        (
            record.captured_type,
            record.payload_offset,
            record.total_size,
            record.align_mask,
        )
    };
    if !captured_type.is_null() {
        let witness = unsafe { value_witness_table(captured_type) };
        if !witness.is_null() {
            let value_address = unsafe { (object as *mut u8).add(payload_offset) };
            unsafe { ((*witness).destroy)(value_address, captured_type) };
        }
    }
    dealloc_object(object, total_size, align_mask);
}

fn box_metadata_header(address_point: *const HeapMetadata) -> *const BoxHeapMetadata {
    unsafe { (address_point as *const u8).offset(-16) as *const BoxHeapMetadata }
}

fn box_metadata_for(type_metadata: *const Metadata) -> *const HeapMetadata {
    let cache = BOX_METADATA_CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    let key = type_metadata as usize;
    if let Some(&existing) = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key) {
        return existing as *const HeapMetadata;
    }
    let (payload_size, align_mask) = unsafe {
        let witness = value_witness_table(type_metadata);
        if witness.is_null() {
            (0, MINIMUM_ALIGNMENT_MASK)
        } else {
            ((*witness).size, ((*witness).flags & VWT_ALIGNMENT_MASK) as usize)
        }
    };
    let payload_offset = align_up(HEAP_OBJECT_HEADER_SIZE, align_mask);
    let total_size = payload_offset.saturating_add(payload_size).max(HEAP_OBJECT_HEADER_SIZE);
    let box_align_mask = align_mask.max(MINIMUM_ALIGNMENT_MASK);
    let full = leak(BoxHeapMetadata {
        destroy: destroy_box_object,
        value_witness: std::ptr::null(),
        kind: METADATA_KIND_HEAP_LOCAL_VARIABLE,
        captured_type: type_metadata,
        payload_offset,
        total_size,
        align_mask: box_align_mask,
    });
    let address_point = full + HEAP_OBJECT_HEADER_SIZE;
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard.entry(key).or_insert(address_point) as *const HeapMetadata
}
