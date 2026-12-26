//! Helper functions Apple's compiler calls for work the processor has no instruction for.
//!
//! Used by `super::register`. Uses `crate::loader::symbols`.
//!
//! 128-bit integers travel in register pairs, as Rust's own C calls pass them. A divide by
//! zero must not stop the program: compiled C gets an unchecked answer, not a trap.
//!
//! Main parts, in order: the lock for large atomics, `register`, 128-bit division and
//! conversion, the stack check, `__powidf2`, complex numbers, and `__atomic_load`.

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
    registry.function("__floattisf", float_from_signed as usize);
    registry.function("__floatuntidf", double_from_unsigned as usize);
    registry.function("__floatuntisf", float_from_unsigned as usize);
    registry.function("__fixdfti", signed_from_double as usize);
    registry.function("__fixsfti", signed_from_float as usize);
    registry.function("__fixunsdfti", unsigned_from_double as usize);
    registry.function("__fixunssfti", unsigned_from_float as usize);
    registry.function("__multi3", multiply as usize);
    registry.function("__muloti4", multiply_checked as usize);
    registry.function("__powidf2", power_of_double as usize);
    registry.function("__mulsc3", multiply_complex_floats as usize);
    registry.function("__muldc3", multiply_complex as usize);
    registry.function("__divsc3", divide_complex_floats as usize);
    registry.function("__divdc3", divide_complex as usize);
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

extern "C" fn float_from_signed(value: i128) -> f32 {
    value as f32
}

extern "C" fn double_from_unsigned(value: u128) -> f64 {
    value as f64
}

extern "C" fn float_from_unsigned(value: u128) -> f32 {
    value as f32
}

/// A number too big for the answer gives the biggest one, as Apple's helpers do.
extern "C" fn signed_from_double(value: f64) -> i128 {
    value as i128
}

extern "C" fn signed_from_float(value: f32) -> i128 {
    value as i128
}

extern "C" fn unsigned_from_double(value: f64) -> u128 {
    value as u128
}

extern "C" fn unsigned_from_float(value: f32) -> u128 {
    value as u128
}

extern "C" fn multiply(first: i128, second: i128) -> i128 {
    first.wrapping_mul(second)
}

/// `__muloti4`: also tells whether the answer did not fit.
unsafe extern "C" fn multiply_checked(first: i128, second: i128, too_big: *mut i32) -> i128 {
    let (product, overflowed) = first.overflowing_mul(second);
    *too_big = i32::from(overflowed);
    product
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

/// A complex number of C, which travels in two number registers.
#[repr(C)]
struct Complex<Number> {
    real: Number,
    imaginary: Number,
}

/// The compiler works these out itself, and calls only when both parts came out as "not a number".
extern "C" fn multiply_complex(real: f64, imaginary: f64, by_real: f64, by_imaginary: f64) -> Complex<f64> {
    let has_infinity = |first: f64, second: f64| first.is_infinite() || second.is_infinite();
    let answer = Complex {
        real: real * by_real - imaginary * by_imaginary,
        imaginary: real * by_imaginary + imaginary * by_real,
    };
    if !answer.real.is_nan() || !answer.imaginary.is_nan() {
        return answer;
    }
    let (first_infinite, second_infinite) = (has_infinity(real, imaginary), has_infinity(by_real, by_imaginary));
    if !first_infinite && !second_infinite {
        return answer;
    }
    // C's rule: an infinite factor gives an infinite answer in that direction.
    let settle = |part: f64, infinite: bool| match (infinite, part.is_infinite(), part.is_nan()) {
        (true, true, _) => 1f64.copysign(part),
        (true, false, _) | (false, _, true) => 0f64.copysign(part),
        _ => part,
    };
    let (real, imaginary) = (settle(real, first_infinite), settle(imaginary, first_infinite));
    let by_real = settle(by_real, second_infinite);
    let by_imaginary = settle(by_imaginary, second_infinite);
    Complex {
        real: f64::INFINITY * (real * by_real - imaginary * by_imaginary),
        imaginary: f64::INFINITY * (real * by_imaginary + imaginary * by_real),
    }
}

extern "C" fn multiply_complex_floats(real: f32, imaginary: f32, by_real: f32, by_imaginary: f32) -> Complex<f32> {
    let answer = multiply_complex(real.into(), imaginary.into(), by_real.into(), by_imaginary.into());
    Complex {
        real: answer.real as f32,
        imaginary: answer.imaginary as f32,
    }
}

/// Divides with the divisor scaled near 1 first, so that its square neither overflows nor vanishes.
extern "C" fn divide_complex(real: f64, imaginary: f64, by_real: f64, by_imaginary: f64) -> Complex<f64> {
    let largest = by_real.abs().max(by_imaginary.abs());
    let scale = if largest.is_normal() {
        largest.log2().floor().exp2()
    } else {
        1.0
    };
    let (by_real, by_imaginary) = (by_real / scale, by_imaginary / scale);
    let square = by_real * by_real + by_imaginary * by_imaginary;
    if square == 0.0 && (!real.is_nan() || !imaginary.is_nan()) {
        return Complex {
            real: f64::INFINITY.copysign(by_real) * real,
            imaginary: f64::INFINITY.copysign(by_real) * imaginary,
        };
    }
    Complex {
        real: (real * by_real + imaginary * by_imaginary) / square / scale,
        imaginary: (imaginary * by_real - real * by_imaginary) / square / scale,
    }
}

extern "C" fn divide_complex_floats(real: f32, imaginary: f32, by_real: f32, by_imaginary: f32) -> Complex<f32> {
    let answer = divide_complex(real.into(), imaginary.into(), by_real.into(), by_imaginary.into());
    Complex {
        real: answer.real as f32,
        imaginary: answer.imaginary as f32,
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
