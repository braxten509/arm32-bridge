//! Compiler helpers for atomics too big, or too unevenly placed, for the game's own code.
//!
//! Used by `super::register`. Uses `crate::loader::symbols`.
//!
//! Sizes the game's own inline code handles without a lock (1, 2, 4, 8 and 16 bytes, evenly placed)
//! are done the same way here, so both kinds of access agree; anything else is done under one lock.
//! Every order is served as the strongest one.
//!
//! Main parts, in order: the lock, `register`, the calls by address and size, and the 16-byte pair.

use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;

/// Held while touching an atomic that one processor access can't cover.
static LARGE_ATOMICS: Mutex<()> = Mutex::new(());

pub(super) fn register(registry: &mut Registry) {
    registry.function("__atomic_load", atomic_load as usize);
    registry.function("__atomic_store", atomic_store as usize);
    registry.function("__atomic_exchange", atomic_exchange as usize);
    registry.function("__atomic_compare_exchange", atomic_compare_exchange as usize);
    registry.function("__atomic_is_lock_free", is_lock_free as usize);
}

fn under_lock<R>(work: impl FnOnce() -> R) -> R {
    let _held = LARGE_ATOMICS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work()
}

extern "C" fn is_lock_free(size: usize, place: usize) -> bool {
    matches!(size, 1 | 2 | 4 | 8 | 16) && place.is_multiple_of(size)
}

/// `__atomic_load(size, source, destination, order)`.
unsafe extern "C" fn atomic_load(size: usize, source: *mut u8, destination: *mut u8, _order: i32) {
    macro_rules! load {
        ($atomic:ty, $plain:ty) => {
            destination
                .cast::<$plain>()
                .write_unaligned((*source.cast::<$atomic>()).load(Ordering::SeqCst))
        };
    }
    match size {
        1 => load!(AtomicU8, u8),
        2 if is_lock_free(size, source as usize) => load!(AtomicU16, u16),
        4 if is_lock_free(size, source as usize) => load!(AtomicU32, u32),
        8 if is_lock_free(size, source as usize) => load!(AtomicU64, u64),
        16 if is_lock_free(size, source as usize) => {
            destination
                .cast::<[u64; 2]>()
                .write_unaligned(change_pair(source, |old| old));
        }
        _ => under_lock(|| std::ptr::copy(source, destination, size)),
    }
}

/// `__atomic_store(size, target, value, order)`.
unsafe extern "C" fn atomic_store(size: usize, target: *mut u8, value: *const u8, _order: i32) {
    macro_rules! store {
        ($atomic:ty, $plain:ty) => {
            (*target.cast::<$atomic>()).store(value.cast::<$plain>().read_unaligned(), Ordering::SeqCst)
        };
    }
    match size {
        1 => store!(AtomicU8, u8),
        2 if is_lock_free(size, target as usize) => store!(AtomicU16, u16),
        4 if is_lock_free(size, target as usize) => store!(AtomicU32, u32),
        8 if is_lock_free(size, target as usize) => store!(AtomicU64, u64),
        16 if is_lock_free(size, target as usize) => {
            let new = value.cast::<[u64; 2]>().read_unaligned();
            change_pair(target, |_| new);
        }
        _ => under_lock(|| std::ptr::copy(value, target, size)),
    }
}

/// `__atomic_exchange(size, target, value, old value, order)`.
unsafe extern "C" fn atomic_exchange(size: usize, target: *mut u8, value: *const u8, old: *mut u8, _order: i32) {
    macro_rules! exchange {
        ($atomic:ty, $plain:ty) => {{
            let new = value.cast::<$plain>().read_unaligned();
            old.cast::<$plain>()
                .write_unaligned((*target.cast::<$atomic>()).swap(new, Ordering::SeqCst))
        }};
    }
    match size {
        1 => exchange!(AtomicU8, u8),
        2 if is_lock_free(size, target as usize) => exchange!(AtomicU16, u16),
        4 if is_lock_free(size, target as usize) => exchange!(AtomicU32, u32),
        8 if is_lock_free(size, target as usize) => exchange!(AtomicU64, u64),
        16 if is_lock_free(size, target as usize) => {
            let new = value.cast::<[u64; 2]>().read_unaligned();
            old.cast::<[u64; 2]>().write_unaligned(change_pair(target, |_| new));
        }
        _ => under_lock(|| {
            // The new value may lie where the old one goes.
            let new = std::slice::from_raw_parts(value, size).to_vec();
            std::ptr::copy(target, old, size);
            std::ptr::copy_nonoverlapping(new.as_ptr(), target, size);
        }),
    }
}

/// `__atomic_compare_exchange(size, target, expected, wanted, order, order when it fails)`: on a
/// mismatch, `expected` gets what is there.
unsafe extern "C" fn atomic_compare_exchange(
    size: usize,
    target: *mut u8,
    expected: *mut u8,
    wanted: *const u8,
    _order: i32,
    _failure_order: i32,
) -> bool {
    macro_rules! compare {
        ($atomic:ty, $plain:ty) => {{
            let old = expected.cast::<$plain>().read_unaligned();
            let new = wanted.cast::<$plain>().read_unaligned();
            let place = &*target.cast::<$atomic>();
            match place.compare_exchange(old, new, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => true,
                Err(now) => {
                    expected.cast::<$plain>().write_unaligned(now);
                    false
                }
            }
        }};
    }
    match size {
        1 => compare!(AtomicU8, u8),
        2 if is_lock_free(size, target as usize) => compare!(AtomicU16, u16),
        4 if is_lock_free(size, target as usize) => compare!(AtomicU32, u32),
        8 if is_lock_free(size, target as usize) => compare!(AtomicU64, u64),
        16 if is_lock_free(size, target as usize) => {
            let old = expected.cast::<[u64; 2]>().read_unaligned();
            let new = wanted.cast::<[u64; 2]>().read_unaligned();
            let found = change_pair(target, |now| if now == old { new } else { now });
            if found != old {
                expected.cast::<[u64; 2]>().write_unaligned(found);
            }
            found == old
        }
        _ => under_lock(|| {
            let same = std::slice::from_raw_parts(target, size) == std::slice::from_raw_parts(expected, size);
            if same {
                std::ptr::copy(wanted, target, size);
            } else {
                std::ptr::copy(target, expected, size);
            }
            same
        }),
    }
}

/// Changes 16 bytes in one step and gives what was there: the pair that was read only counts when
/// writing succeeds, so a plain read writes the same value back (as Apple's compiler does it).
unsafe fn change_pair(place: *mut u8, change: impl Fn([u64; 2]) -> [u64; 2]) -> [u64; 2] {
    let read = || {
        let (low, high): (u64, u64);
        std::arch::asm!(
            "2:",
            "ldaxp {low}, {high}, [{place}]",
            "stlxp {status:w}, {low}, {high}, [{place}]",
            "cbnz {status:w}, 2b",
            place = in(reg) place,
            low = out(reg) low,
            high = out(reg) high,
            status = out(reg) _,
            options(nostack),
        );
        [low, high]
    };
    let mut seen = read();
    loop {
        let new = change(seen);
        if new == seen {
            return seen;
        }
        let (low, high): (u64, u64);
        std::arch::asm!(
            "2:",
            "ldaxp {low}, {high}, [{place}]",
            "cmp {low}, {old_low}",
            "ccmp {high}, {old_high}, #0, eq",
            "b.ne 3f",
            "stlxp {status:w}, {new_low}, {new_high}, [{place}]",
            "cbnz {status:w}, 2b",
            "b 4f",
            "3:",
            "clrex",
            "4:",
            place = in(reg) place,
            old_low = in(reg) seen[0],
            old_high = in(reg) seen[1],
            new_low = in(reg) new[0],
            new_high = in(reg) new[1],
            low = out(reg) low,
            high = out(reg) high,
            status = out(reg) _,
            options(nostack),
        );
        let now = [low, high];
        if now == seen {
            return seen;
        }
        // A torn read is possible without the write, so the value is read again properly.
        seen = read();
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// A mismatch must leave the target alone and tell what is there, for both ways of doing it.
    #[own_test]
    fn exchange_and_compare_agree_for_pairs_and_large_values() {
        unsafe fn check<const WORDS: usize>() {
            #[repr(align(16))]
            struct Shared<const WORDS: usize>([u64; WORDS]);
            let size = WORDS * 8;
            let mut target = Shared([1; WORDS]);
            let place = target.0.as_mut_ptr().cast::<u8>();
            let (two, three, mut seen) = ([2u64; WORDS], [3u64; WORDS], [0u64; WORDS]);
            atomic_exchange(size, place, two.as_ptr().cast(), seen.as_mut_ptr().cast(), 5);
            assert_eq!(seen, [1; WORDS]);
            let mut expected = [9u64; WORDS];
            let wanted = three.as_ptr().cast();
            assert!(!atomic_compare_exchange(
                size,
                place,
                expected.as_mut_ptr().cast(),
                wanted,
                5,
                5
            ));
            assert_eq!((expected, target.0), (two, two));
            assert!(atomic_compare_exchange(
                size,
                place,
                expected.as_mut_ptr().cast(),
                wanted,
                5,
                5
            ));
            atomic_load(size, place, seen.as_mut_ptr().cast(), 5);
            assert_eq!(seen, three);
        }
        unsafe {
            check::<2>();
            check::<3>();
        }
    }
}
