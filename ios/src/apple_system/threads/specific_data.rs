//! Apple per-thread data keys, including the fixed-number keys of `pthread_key_init_np`.
//!
//! Used by `super::register` and, at a thread's end, by `super::storage_table`, which holds the values.
//! Uses `crate::loader::symbols` for registration.
//!
//! Apple's `pthread_key_t` is 8 bytes. Numbers below 256 are fixed keys a program picks itself;
//! made keys start at 256. A key is its value's place in the thread's table, as on an iPhone, where
//! games may read the table themselves.
//!
//! Main parts, in order: key ranges, `register`, the entry points, and `run_destructors`.

use super::storage_table::{clear_key, existing_table, table, Table, KEY_COUNT};
use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Keys below this belong to the system itself on Apple.
const FIRST_FIXED_KEY: usize = 10;
const FIRST_MADE_KEY: usize = 256;
const APPLE_EINVAL: i32 = 22;
const APPLE_EAGAIN: i32 = 35;
/// What `KEYS` holds for a key that is free, and for one in use that has no destructor.
const FREE: usize = 0;
const NO_DESTRUCTOR: usize = 1;

type Destructor = Option<unsafe extern "C" fn(*mut libc::c_void)>;

/// Each key's destructor, or one of the two marks above.
static KEYS: [AtomicUsize; KEY_COUNT] = [const { AtomicUsize::new(FREE) }; KEY_COUNT];

pub(super) fn register(registry: &mut Registry) {
    registry.function("pthread_key_create", create as usize);
    registry.function("pthread_key_delete", delete as usize);
    registry.function("pthread_getspecific", get as usize);
    registry.function("pthread_setspecific", set as usize);
    registry.function("pthread_key_init_np", initialize_fixed as usize);
}

extern "C" fn create(out: *mut u64, destructor: Destructor) -> i32 {
    if out.is_null() {
        return APPLE_EINVAL;
    }
    let Some(key) = (FIRST_MADE_KEY..KEY_COUNT).find(|&key| take(key, destructor)) else {
        return APPLE_EAGAIN;
    };
    unsafe { *out = key as u64 };
    0
}

/// Only made keys can be deleted. The value goes in every thread, so the next key made here starts empty.
extern "C" fn delete(key: u64) -> i32 {
    let key = key as usize;
    if !is_made(key) {
        return APPLE_EINVAL;
    }
    clear_key(key);
    KEYS[key].store(FREE, Ordering::Release);
    0
}

extern "C" fn get(key: u64) -> *mut libc::c_void {
    let value = existing_table().and_then(|table| table.get(key as usize));
    value.map_or(0, |value| value.load(Ordering::Relaxed)) as *mut libc::c_void
}

/// A fixed key works without being set up first.
extern "C" fn set(key: u64, value: *const libc::c_void) -> i32 {
    let key = key as usize;
    if !(FIRST_FIXED_KEY..FIRST_MADE_KEY).contains(&key) && !is_made(key) {
        return APPLE_EINVAL;
    }
    table()[key].store(value as usize, Ordering::Relaxed);
    0
}

/// `pthread_key_init_np`: gives a fixed key its destructor. Asked again, the key and every
/// thread's value stay as they are.
extern "C" fn initialize_fixed(key: i32, destructor: Destructor) -> i32 {
    match usize::try_from(key) {
        Ok(key) if (FIRST_FIXED_KEY..FIRST_MADE_KEY).contains(&key) => {
            take(key, destructor);
            0
        }
        _ => APPLE_EINVAL,
    }
}

/// Runs the destructor of every key that has a value in an ending thread's table; gives whether one ran.
pub(super) fn run_destructors(table: &Table) -> bool {
    let mut ran = false;
    for (key, value) in KEYS.iter().zip(table) {
        let destructor = key.load(Ordering::Acquire);
        if destructor <= NO_DESTRUCTOR {
            continue;
        }
        let value = value.swap(0, Ordering::AcqRel);
        if value != 0 {
            let destructor: unsafe extern "C" fn(usize) = unsafe { std::mem::transmute(destructor) };
            unsafe { destructor(value) };
            ran = true;
        }
    }
    ran
}

/// Marks a free key as used; gives whether it was free.
fn take(key: usize, destructor: Destructor) -> bool {
    let mark = destructor.map_or(NO_DESTRUCTOR, |destructor| destructor as usize);
    KEYS[key]
        .compare_exchange(FREE, mark, Ordering::AcqRel, Ordering::Relaxed)
        .is_ok()
}

fn is_made(key: usize) -> bool {
    (FIRST_MADE_KEY..KEY_COUNT).contains(&key) && KEYS[key].load(Ordering::Acquire) != FREE
}
