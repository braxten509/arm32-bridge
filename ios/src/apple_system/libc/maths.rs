//! The C maths functions (`libm`) a 64-bit game imports beyond the basic ones.
//!
//! Used by `super::register`. Uses the host's `libm` and `crate::loader::symbols`.
//!
//! Apple's arm64 maths functions never set `errno`, but the host's may, so every call here
//! puts the host's error number back. `remquo` and `remquof` also differ: Apple stores 7 quotient
//! bits, and Apple arm64 `long double` is 64-bit IEEE `double` rather than Linux's 128-bit float.
//!
//! Main parts, in order: Apple's number classes, the list of host functions, `register`,
//! `remquo`/`remquof`, `long double` wrappers, powers of ten, `__fpclassifyd`, and the
//! error-number guard.

use crate::loader::symbols::Registry;
use std::num::FpCategory;

const FP_NAN: i32 = 1;
const FP_INFINITE: i32 = 2;
const FP_ZERO: i32 = 3;
const FP_NORMAL: i32 = 4;
const FP_SUBNORMAL: i32 = 5;

/// `remquo` keeps this many low bits of the quotient on Apple's systems.
const QUOTIENT_MASK: i64 = 0x7F;
/// Multiple of the divisor subtracted before counting the low 7 quotient bits.
const QUOTIENT_MODULUS: f64 = (QUOTIENT_MASK + 1) as f64;

extern "C" {
    #[link_name = "lgamma_r"]
    fn host_log_gamma(value: f64, sign: *mut i32) -> f64;
    #[link_name = "lgammaf_r"]
    fn host_log_gamma_float(value: f32, sign: *mut i32) -> f32;
    fn acos(value: f64) -> f64;
    fn frexp(value: f64, exponent: *mut i32) -> f64;
    fn ldexp(value: f64, exponent: i32) -> f64;
    fn pow(base: f64, exponent: f64) -> f64;
    fn powf(base: f32, exponent: f32) -> f32;
    fn fmod(value: f64, divisor: f64) -> f64;
}

/// Declares host maths functions that are called without letting them change `errno`,
/// and `register_host_functions` to register each under its own name.
macro_rules! host_maths {
    ($(fn $name:ident($($argument:ident: $kind:ty),*) -> $result:ty;)*) => {
        mod host {
            extern "C" {
                $(pub fn $name($($argument: $kind),*) -> $result;)*
            }
        }

        mod quiet {
            $(
                pub extern "C" fn $name($($argument: $kind),*) -> $result {
                    super::keeping_errno(|| unsafe { super::host::$name($($argument),*) })
                }
            )*
        }

        fn register_host_functions(registry: &mut Registry) {
            $(registry.function(stringify!($name), quiet::$name as usize);)*
        }
    };
}

host_maths! {
    fn acosh(value: f64) -> f64;
    fn asinh(value: f64) -> f64;
    fn atanh(value: f64) -> f64;
    fn cbrt(value: f64) -> f64;
    fn ceil(value: f64) -> f64;
    fn cosh(value: f64) -> f64;
    fn erf(value: f64) -> f64;
    fn erfc(value: f64) -> f64;
    fn expm1(value: f64) -> f64;
    fn fdim(x: f64, y: f64) -> f64;
    fn floor(value: f64) -> f64;
    fn hypot(x: f64, y: f64) -> f64;
    fn log1p(value: f64) -> f64;
    fn log2(value: f64) -> f64;
    fn logb(value: f64) -> f64;
    fn lrint(value: f64) -> i64;
    fn nan(tag: *const libc::c_char) -> f64;
    fn nextafter(x: f64, y: f64) -> f64;
    fn remainder(x: f64, y: f64) -> f64;
    fn round(value: f64) -> f64;
    fn scalbn(value: f64, exponent: i32) -> f64;
    fn sinh(value: f64) -> f64;
    fn tanh(value: f64) -> f64;
    fn tgamma(value: f64) -> f64;
    fn y0(value: f64) -> f64;
    fn y1(value: f64) -> f64;
    fn acoshf(value: f32) -> f32;
    fn asinhf(value: f32) -> f32;
    fn atanhf(value: f32) -> f32;
    fn cbrtf(value: f32) -> f32;
    fn coshf(value: f32) -> f32;
    fn erff(value: f32) -> f32;
    fn erfcf(value: f32) -> f32;
    fn expm1f(value: f32) -> f32;
    fn hypotf(x: f32, y: f32) -> f32;
    fn log1pf(value: f32) -> f32;
    fn logbf(value: f32) -> f32;
    fn sinhf(value: f32) -> f32;
    fn tanhf(value: f32) -> f32;
    fn tgammaf(value: f32) -> f32;
    fn fdimf(x: f32, y: f32) -> f32;
    fn nextafterf(x: f32, y: f32) -> f32;
    fn remainderf(x: f32, y: f32) -> f32;
    fn j0(value: f64) -> f64;
    fn j1(value: f64) -> f64;
    fn jn(order: i32, value: f64) -> f64;
    fn yn(order: i32, value: f64) -> f64;
    fn nanf(tag: *const libc::c_char) -> f32;
}

pub(super) fn register(registry: &mut Registry) {
    register_host_functions(registry);
    registry.function("lgamma_r", log_gamma as usize);
    registry.function("lgammaf_r", log_gamma_float as usize);
    registry.function("remquo", remquo as usize);
    registry.function("remquof", remquof as usize);
    registry.function("acosl", acosl as usize);
    registry.function("frexpl", frexpl as usize);
    registry.function("ldexpl", ldexpl as usize);
    registry.function("__exp10", exp10 as usize);
    registry.function("__exp10f", exp10f as usize);
    registry.function("__fpclassifyd", fpclassify_double as usize);
}

/// The IEEE remainder of `x / y`; `quotient` gets the low 7 bits of the rounded
/// quotient, with the sign of `x / y`.
extern "C" fn remquo(x: f64, y: f64, quotient: *mut i32) -> f64 {
    let (rest, bits) = keeping_errno(|| unsafe {
        if !x.is_finite() || !y.is_finite() || y == 0.0 {
            return (host::remainder(x, y), 0);
        }
        let period = y * QUOTIENT_MODULUS;
        let (rest, count) = if period.is_finite() {
            // Taking off whole multiples of 128 * y leaves the remainder and the low
            // 7 quotient bits (plus half-way even parity) unchanged.
            let reduced = fmod(x, period);
            let rest = host::remainder(reduced, y);
            (rest, (reduced - rest) / y)
        } else {
            // When 128 * y overflows, |x / y| < 128 so no reduction is needed; halving
            // avoids overflow when x and rest have opposite signs near f64::MAX.
            let rest = host::remainder(x, y);
            (rest, (x * 0.5 - rest * 0.5) / (y * 0.5))
        };
        let low = if count.is_finite() {
            (count.round().abs() as i64 & QUOTIENT_MASK) as i32
        } else {
            0
        };
        let negative = x.is_sign_negative() != y.is_sign_negative();
        (rest, if negative { -low } else { low })
    });
    if !quotient.is_null() {
        unsafe { quotient.write(bits) };
    }
    rest
}

/// The IEEE remainder of `x / y`; `quotient` gets the low 7 bits of the rounded
/// quotient, with the sign of `x / y`.
extern "C" fn remquof(x: f32, y: f32, quotient: *mut i32) -> f32 {
    let (rest, bits) = keeping_errno(|| unsafe {
        // Taking off whole multiples of 128 * y first leaves the low quotient bits
        // and the remainder unchanged, and makes the quotient small enough to count.
        let (wide_x, wide_y) = (f64::from(x), f64::from(y));
        let reduced = fmod(wide_x, wide_y * QUOTIENT_MODULUS);
        let rest = host::remainder(reduced, wide_y);
        let count = (reduced - rest) / wide_y;
        let low = if count.is_finite() {
            (count.round().abs() as i64 & QUOTIENT_MASK) as i32
        } else {
            0
        };
        let negative = x.is_sign_negative() != y.is_sign_negative();
        (rest as f32, if negative { -low } else { low })
    });
    if !quotient.is_null() {
        unsafe { quotient.write(bits) };
    }
    rest
}

/// Apple arm64 `long double` is 64-bit IEEE `double`, not Linux's 128-bit float.
extern "C" fn acosl(value: f64) -> f64 {
    keeping_errno(|| unsafe { acos(value) })
}

extern "C" fn frexpl(value: f64, exponent: *mut i32) -> f64 {
    keeping_errno(|| unsafe { frexp(value, exponent) })
}

extern "C" fn ldexpl(value: f64, exponent: i32) -> f64 {
    keeping_errno(|| unsafe { ldexp(value, exponent) })
}

/// The logarithm of the gamma function; `sign` gets the gamma function's own sign.
extern "C" fn log_gamma(value: f64, sign: *mut i32) -> f64 {
    keeping_errno(|| unsafe { host_log_gamma(value, sign) })
}

extern "C" fn log_gamma_float(value: f32, sign: *mut i32) -> f32 {
    keeping_errno(|| unsafe { host_log_gamma_float(value, sign) })
}

extern "C" fn exp10(value: f64) -> f64 {
    keeping_errno(|| unsafe { pow(10.0, value) })
}

extern "C" fn exp10f(value: f32) -> f32 {
    keeping_errno(|| unsafe { powf(10.0, value) })
}

extern "C" fn fpclassify_double(value: f64) -> i32 {
    class_number(value.classify())
}

/// Apple's number for a class of numbers.
pub(super) fn class_number(class: FpCategory) -> i32 {
    match class {
        FpCategory::Nan => FP_NAN,
        FpCategory::Infinite => FP_INFINITE,
        FpCategory::Zero => FP_ZERO,
        FpCategory::Normal => FP_NORMAL,
        FpCategory::Subnormal => FP_SUBNORMAL,
    }
}

/// Runs a host maths call and puts the error number back as it was.
pub(super) fn keeping_errno<T>(work: impl FnOnce() -> T) -> T {
    let errno = crate::apple_system::host_errno();
    let before = unsafe { *errno };
    let result = work();
    unsafe { *errno = before };
    result
}
