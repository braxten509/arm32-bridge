//! Helper functions Apple's compiler calls for work the processor has no instruction for.
//!
//! Used by `super::register`. Uses `crate::loader::symbols`.
//!
//! 128-bit integers travel in register pairs, as Rust's own C calls pass them. A divide by
//! zero must not stop the program: compiled C gets an unchecked answer, not a trap.
//!
//! Main parts, in order: the lock for large atomics, `register`, 128-bit division and
//! conversion, the stack check, `__powidf2`, and `__atomic_load`.

use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;

/// Held while copying an atomic too big (or too unevenly placed) for one processor access.
/// Any other `__atomic_*` stand-in for such objects must take the same lock.
pub(crate) static LARGE_ATOMICS: Mutex<()> = Mutex::new(());

pub(super) fn register(registry: &mut Registry) {
    registry.function("__divti3", divide_signed as usize);
    registry.function("__udivti3", divide_unsigned as usize);
    registry.function("__umodti3", modulo_unsigned as usize);
    registry.function("__modti3", modulo_signed as usize);
    registry.function("__chkstk_darwin", check_stack as usize);
    registry.function("__floattidf", double_from_signed as usize);
    registry.function("__powidf2", power_of_double as usize);
    registry.function("__atomic_load", atomic_load as usize);
}

extern "C" fn divide_signed(dividend: i128, divisor: i128) -> i128 {
    if divisor == 0 {
        0
    } else {
        dividend.wrapping_div(divisor)
    }
}

extern "C" fn divide_unsigned(dividend: u128, divisor: u128) -> u128 {
    dividend.checked_div(divisor).unwrap_or(0)
}

extern "C" fn modulo_unsigned(dividend: u128, divisor: u128) -> u128 {
    dividend.checked_rem(divisor).unwrap_or(dividend)
}

extern "C" fn modulo_signed(dividend: i128, divisor: i128) -> i128 {
    if divisor == 0 {
        dividend
    } else {
        dividend.wrapping_rem(divisor)
    }
}

/// Called before a function takes a lot of stack, with every register still in use. The
/// host grows the stack by itself, so nothing is touched.
#[unsafe(naked)]
unsafe extern "C" fn check_stack() {
    std::arch::naked_asm!("ret");
}

extern "C" fn double_from_signed(value: i128) -> f64 {
    value as f64
}

/// `base` to a whole power, by repeated squaring in compiler-rt's order (so the
/// rounding comes out the same).
extern "C" fn power_of_double(mut base: f64, mut exponent: i32) -> f64 {
    let reciprocal = exponent < 0;
    let mut result = 1.0;
    loop {
        if exponent & 1 != 0 {
            result *= base;
        }
        exponent /= 2;
        if exponent == 0 {
            break;
        }
        base *= base;
    }
    if reciprocal {
        1.0 / result
    } else {
        result
    }
}

/// `__atomic_load(size, source, destination, order)`. Sizes the game's own inline code
/// handles without a lock (1, 2, 4, 8 and 16 bytes, evenly placed) are read the same way
/// here; anything else is copied under a lock. Every order is served as the strongest one.
unsafe extern "C" fn atomic_load(size: usize, source: *const u8, destination: *mut u8, _order: i32) {
    let aligned = size.is_power_of_two() && (source as usize).is_multiple_of(size);
    match size {
        1 if aligned => destination.write((*source.cast::<AtomicU8>()).load(Ordering::SeqCst)),
        2 if aligned => destination
            .cast::<u16>()
            .write_unaligned((*source.cast::<AtomicU16>()).load(Ordering::SeqCst)),
        4 if aligned => destination
            .cast::<u32>()
            .write_unaligned((*source.cast::<AtomicU32>()).load(Ordering::SeqCst)),
        8 if aligned => destination
            .cast::<u64>()
            .write_unaligned((*source.cast::<AtomicU64>()).load(Ordering::SeqCst)),
        16 if aligned => destination.cast::<[u64; 2]>().write_unaligned(load_pair(source)),
        _ => {
            let _held = LARGE_ATOMICS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            std::ptr::copy(source, destination, size);
        }
    }
}

/// A single-copy atomic read of 16 bytes: the exclusive pair load only counts when
/// writing the same value back succeeds (as Apple's compiler does it).
unsafe fn load_pair(source: *const u8) -> [u64; 2] {
    let (low, high): (u64, u64);
    std::arch::asm!(
        "2:",
        "ldaxp {low}, {high}, [{source}]",
        "stlxp {status:w}, {low}, {high}, [{source}]",
        "cbnz {status:w}, 2b",
        source = in(reg) source,
        low = out(reg) low,
        high = out(reg) high,
        status = out(reg) _,
        options(nostack),
    );
    [low, high]
}
