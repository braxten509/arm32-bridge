//! CoreFoundation `CFBitVector` / `CFMutableBitVector` object class and C functions.
//!
//! Used by `super::register` at startup. Bits are numbered from the most significant bit of byte
//! zero, matching CoreFoundation's specification. Uses `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: instance-layout constants and class cache, `register`, private storage
//! helpers, and `CFBitVector*` C entry points.

use std::sync::{Mutex, OnceLock};

use crate::apple::shared::object::define_class;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

/// Instance size (`isa` plus boxed `Mutex<Vec<bool>>` pointer) for `__CFBitVector`.
const BIT_VECTOR_INSTANCE_SIZE: usize = 16;
/// Byte offset of the boxed bit-storage pointer inside a `__CFBitVector` instance.
const BIT_VECTOR_SLOT_OFFSET: usize = 8;

static BIT_VECTOR: OnceLock<usize> = OnceLock::new();

/// Defines `__CFBitVector` and registers all `CFBitVector*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let class = define_class("__CFBitVector", "NSObject", BIT_VECTOR_INSTANCE_SIZE);
    let _ = BIT_VECTOR.set(class);
    registry.function("CFBitVectorCreate", cf_bit_vector_create as usize);
    registry.function("CFBitVectorCreateCopy", cf_bit_vector_create_copy as usize);
    registry.function("CFBitVectorCreateMutable", cf_bit_vector_create_mutable as usize);
    registry.function(
        "CFBitVectorCreateMutableCopy",
        cf_bit_vector_create_mutable_copy as usize,
    );
    registry.function("CFBitVectorGetCount", cf_bit_vector_get_count as usize);
    registry.function("CFBitVectorSetCount", cf_bit_vector_set_count as usize);
    registry.function("CFBitVectorGetBitAtIndex", cf_bit_vector_get_bit_at_index as usize);
    registry.function("CFBitVectorSetBitAtIndex", cf_bit_vector_set_bit_at_index as usize);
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

extern "C" fn cf_bit_vector_create(_allocator: usize, bytes: *const u8, count: isize) -> Id {
    let count = count.max(0) as usize;
    let bits = (0..count)
        .map(|i| !bytes.is_null() && unsafe { *bytes.add(i / 8) } & (0x80 >> (i % 8)) != 0)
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
