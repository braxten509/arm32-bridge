//! CoreFoundation `CFBitVector` / `CFMutableBitVector` object class and C functions.
//!
//! Used by `super::register` at startup. Bits are numbered from the most significant bit of byte
//! zero, matching CoreFoundation's specification. Uses `super::CFRange`,
//! `crate::apple::shared::{object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: instance-layout constants and class cache, `register`, private storage
//! and range helpers, and all `CFBitVector*` C entry points.

use std::sync::{Mutex, OnceLock};

use super::CFRange;
use crate::apple::shared::{object, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

/// Instance size (`isa` plus boxed `Mutex<Vec<bool>>` pointer) for `__CFBitVector`.
const BIT_VECTOR_INSTANCE_SIZE: usize = 16;
/// Byte offset of the boxed bit-storage pointer inside a `__CFBitVector` instance.
const BIT_VECTOR_SLOT_OFFSET: usize = 8;
const BITS_PER_BYTE: usize = 8;
const HIGH_BIT_MASK: u8 = 0x80;
const NOT_FOUND: isize = -1;

static BIT_VECTOR: OnceLock<usize> = OnceLock::new();
static BIT_VECTOR_TYPE_ID: OnceLock<usize> = OnceLock::new();

/// Defines `__CFBitVector` and registers all `CFBitVector*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let class = object::define_class("__CFBitVector", "NSObject", BIT_VECTOR_INSTANCE_SIZE);
    let type_id = type_ids::register(class);
    let _ = BIT_VECTOR.set(class);
    let _ = BIT_VECTOR_TYPE_ID.set(type_id);
    registry.function("CFBitVectorCreate", cf_bit_vector_create as usize);
    registry.function("CFBitVectorCreateCopy", cf_bit_vector_create_copy as usize);
    registry.function("CFBitVectorCreateMutable", cf_bit_vector_create_mutable as usize);
    registry.function(
        "CFBitVectorCreateMutableCopy",
        cf_bit_vector_create_mutable_copy as usize,
    );
    registry.function("CFBitVectorGetTypeID", cf_bit_vector_get_type_id as usize);
    registry.function("CFBitVectorGetCount", cf_bit_vector_get_count as usize);
    registry.function("CFBitVectorSetCount", cf_bit_vector_set_count as usize);
    registry.function("CFBitVectorGetBitAtIndex", cf_bit_vector_get_bit_at_index as usize);
    registry.function("CFBitVectorSetBitAtIndex", cf_bit_vector_set_bit_at_index as usize);
    registry.function("CFBitVectorContainsBit", cf_bit_vector_contains_bit as usize);
    registry.function("CFBitVectorFlipBitAtIndex", cf_bit_vector_flip_bit_at_index as usize);
    registry.function("CFBitVectorFlipBits", cf_bit_vector_flip_bits as usize);
    registry.function("CFBitVectorGetBits", cf_bit_vector_get_bits as usize);
    registry.function("CFBitVectorGetCountOfBit", cf_bit_vector_get_count_of_bit as usize);
    registry.function(
        "CFBitVectorGetFirstIndexOfBit",
        cf_bit_vector_get_first_index_of_bit as usize,
    );
    registry.function(
        "CFBitVectorGetLastIndexOfBit",
        cf_bit_vector_get_last_index_of_bit as usize,
    );
    registry.function("CFBitVectorSetAllBits", cf_bit_vector_set_all_bits as usize);
    registry.function("CFBitVectorSetBits", cf_bit_vector_set_bits as usize);
}

fn bit_vector(object: Id) -> Option<&'static Mutex<Vec<bool>>> {
    let class = *BIT_VECTOR.get()?;
    if object == 0 || runtime::lock().class_of(object) != class {
        return None;
    }
    unsafe { (*((object + BIT_VECTOR_SLOT_OFFSET) as *const *const Mutex<Vec<bool>>)).as_ref() }
}

fn make_bit_vector(bits: Vec<bool>) -> Id {
    let Some(&class) = BIT_VECTOR.get() else { return 0 };
    let object = runtime::alloc_instance(class);
    unsafe {
        *((object + BIT_VECTOR_SLOT_OFFSET) as *mut *mut Mutex<Vec<bool>>) = Box::into_raw(Box::new(Mutex::new(bits)))
    };
    object
}

fn clamped_bounds(length: usize, range: CFRange) -> (usize, usize) {
    let start = range.location.max(0) as usize;
    let count = range.length.max(0) as usize;
    let clamped_start = start.min(length);
    let clamped_end = clamped_start.saturating_add(count).min(length);
    (clamped_start, clamped_end)
}

extern "C" fn cf_bit_vector_get_type_id() -> usize {
    *BIT_VECTOR_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_bit_vector_create(_allocator: usize, bytes: *const u8, count: isize) -> Id {
    let count = count.max(0) as usize;
    let bits = (0..count)
        .map(|i| {
            !bytes.is_null() && unsafe { *bytes.add(i / BITS_PER_BYTE) } & (HIGH_BIT_MASK >> (i % BITS_PER_BYTE)) != 0
        })
        .collect();
    make_bit_vector(bits)
}

extern "C" fn cf_bit_vector_create_copy(_allocator: usize, vector: Id) -> Id {
    bit_vector(vector).map_or(0, |bits_lock| {
        make_bit_vector(
            bits_lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone(),
        )
    })
}

extern "C" fn cf_bit_vector_create_mutable_copy(allocator: usize, _capacity: isize, vector: Id) -> Id {
    cf_bit_vector_create_copy(allocator, vector)
}

extern "C" fn cf_bit_vector_create_mutable(_allocator: usize, _capacity: isize) -> Id {
    make_bit_vector(Vec::new())
}

extern "C" fn cf_bit_vector_get_count(vector: Id) -> isize {
    bit_vector(vector).map_or(0, |bits_lock| {
        bits_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).len() as isize
    })
}

extern "C" fn cf_bit_vector_set_count(vector: Id, count: isize) {
    if let Some(bits_lock) = bit_vector(vector) {
        bits_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .resize(count.max(0) as usize, false);
    }
}

extern "C" fn cf_bit_vector_get_bit_at_index(vector: Id, index: isize) -> u32 {
    if index < 0 {
        return 0;
    }
    bit_vector(vector).map_or(0, |bits_lock| {
        bits_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(index as usize)
            .copied()
            .unwrap_or(false) as u32
    })
}

extern "C" fn cf_bit_vector_set_bit_at_index(vector: Id, index: isize, value: u32) {
    if index < 0 {
        return;
    }
    if let Some(bits_lock) = bit_vector(vector) {
        if let Some(bit) = bits_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(index as usize)
        {
            *bit = value != 0;
        }
    }
}

extern "C" fn cf_bit_vector_contains_bit(vector: Id, range: CFRange, value: u32) -> bool {
    cf_bit_vector_get_first_index_of_bit(vector, range, value) != NOT_FOUND
}

extern "C" fn cf_bit_vector_flip_bit_at_index(vector: Id, index: isize) {
    if index < 0 {
        return;
    }
    if let Some(bits_lock) = bit_vector(vector) {
        if let Some(bit) = bits_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(index as usize)
        {
            *bit = !*bit;
        }
    }
}

extern "C" fn cf_bit_vector_flip_bits(vector: Id, range: CFRange) {
    if let Some(bits_lock) = bit_vector(vector) {
        let mut bits = bits_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (start, end) = clamped_bounds(bits.len(), range);
        for bit in &mut bits[start..end] {
            *bit = !*bit;
        }
    }
}

extern "C" fn cf_bit_vector_get_bits(vector: Id, range: CFRange, bytes: *mut u8) {
    if bytes.is_null() {
        return;
    }
    let Some(bits_lock) = bit_vector(vector) else {
        return;
    };
    let bits = bits_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (start, end) = clamped_bounds(bits.len(), range);
    let count = end - start;
    let byte_count = count.div_ceil(BITS_PER_BYTE);
    for byte_index in 0..byte_count {
        unsafe { *bytes.add(byte_index) = 0 };
    }
    for (offset, &bit) in bits[start..end].iter().enumerate() {
        if bit {
            unsafe {
                let target = bytes.add(offset / BITS_PER_BYTE);
                *target |= HIGH_BIT_MASK >> (offset % BITS_PER_BYTE);
            }
        }
    }
}

extern "C" fn cf_bit_vector_get_count_of_bit(vector: Id, range: CFRange, value: u32) -> isize {
    let target = value != 0;
    bit_vector(vector).map_or(0, |bits_lock| {
        let bits = bits_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (start, end) = clamped_bounds(bits.len(), range);
        bits[start..end].iter().filter(|&&bit| bit == target).count() as isize
    })
}

extern "C" fn cf_bit_vector_get_first_index_of_bit(vector: Id, range: CFRange, value: u32) -> isize {
    let target = value != 0;
    bit_vector(vector).map_or(NOT_FOUND, |bits_lock| {
        let bits = bits_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (start, end) = clamped_bounds(bits.len(), range);
        bits[start..end]
            .iter()
            .position(|&bit| bit == target)
            .map_or(NOT_FOUND, |offset| (start + offset) as isize)
    })
}

extern "C" fn cf_bit_vector_get_last_index_of_bit(vector: Id, range: CFRange, value: u32) -> isize {
    let target = value != 0;
    bit_vector(vector).map_or(NOT_FOUND, |bits_lock| {
        let bits = bits_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (start, end) = clamped_bounds(bits.len(), range);
        bits[start..end]
            .iter()
            .rposition(|&bit| bit == target)
            .map_or(NOT_FOUND, |offset| (start + offset) as isize)
    })
}

extern "C" fn cf_bit_vector_set_all_bits(vector: Id, value: u32) {
    let target = value != 0;
    if let Some(bits_lock) = bit_vector(vector) {
        let mut bits = bits_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        bits.fill(target);
    }
}

extern "C" fn cf_bit_vector_set_bits(vector: Id, range: CFRange, value: u32) {
    let target = value != 0;
    if let Some(bits_lock) = bit_vector(vector) {
        let mut bits = bits_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (start, end) = clamped_bounds(bits.len(), range);
        bits[start..end].fill(target);
    }
}
