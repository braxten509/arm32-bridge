//! Apple's vForce: one math function applied to every element of an array.
//!
//! Used by `super::register`. Uses `super::samples` and `loader::symbols`.
//!
//! Each name comes twice: `vvsinf` for floats and `vvsin` for doubles; the count is passed by address.
//!
//! Main parts, in order: the macros that make the pairs, the special helpers, and `register`.

use std::f64::consts::PI;

use super::samples::{at, length, map1, map2, put, Complex};
use crate::loader::symbols::Registry;

/// The bits of a double that hold its exponent, and how much the stored exponent is shifted.
const EXPONENT_BITS: u64 = 0x7ff;
const EXPONENT_PLACE: u32 = 52;
const EXPONENT_BIAS: i32 = 1023;

/// Registers `vvnameF` and `vvname` for a function of one array.
macro_rules! unary {
    ($registry:ident, $($name:literal: $value:ident => $body:expr;)*) => {$({
        extern "C" fn single(output: *mut f32, input: *const f32, count: *const i32) {
            unsafe { map1(input, 1, output, 1, length(count), |$value: f32| $body) }
        }
        extern "C" fn double(output: *mut f64, input: *const f64, count: *const i32) {
            unsafe { map1(input, 1, output, 1, length(count), |$value: f64| $body) }
        }
        $registry.function(concat!($name, "f"), single as usize);
        $registry.function($name, double as usize);
    })*};
}

/// The same for a function of two arrays, in the order vForce takes them.
macro_rules! binary {
    ($registry:ident, $($name:literal: ($first:ident, $second:ident) => $body:expr;)*) => {$({
        extern "C" fn single(output: *mut f32, first: *const f32, second: *const f32, count: *const i32) {
            unsafe { map2(first, 1, second, 1, output, 1, length(count), |$first: f32, $second: f32| $body) }
        }
        extern "C" fn double(output: *mut f64, first: *const f64, second: *const f64, count: *const i32) {
            unsafe { map2(first, 1, second, 1, output, 1, length(count), |$first: f64, $second: f64| $body) }
        }
        $registry.function(concat!($name, "f"), single as usize);
        $registry.function($name, double as usize);
    })*};
}

extern "C" {
    /// The C library's IEEE remainder; Rust's `%` is `fmod`, which rounds the quotient toward zero instead.
    fn remainder(dividend: f64, divisor: f64) -> f64;
}

/// Exact for floats too: their remainder is a float, so going through double rounds nothing.
fn remainder_of<T: Into<f64>>(dividend: T, divisor: T) -> f64 {
    unsafe { remainder(dividend.into(), divisor.into()) }
}

/// `x` brought into (-1, 1] by whole turns, so large arguments keep their precision.
fn half_turns(value: f64) -> f64 {
    value - 2.0 * (value / 2.0).round_ties_even()
}

/// `sin(pi * x)`, exact at whole numbers.
fn sine_pi<T: Into<f64>>(value: T) -> f64 {
    let value = value.into();
    if value == value.trunc() {
        return 0.0f64.copysign(value);
    }
    (half_turns(value) * PI).sin()
}

/// `cos(pi * x)`, exact at half numbers.
fn cosine_pi<T: Into<f64>>(value: T) -> f64 {
    let value = value.into();
    let turns = half_turns(value).abs();
    if turns == 0.5 {
        return 0.0;
    }
    (turns * PI).cos()
}

fn tangent_pi<T: Into<f64>>(value: T) -> f64 {
    let value = value.into();
    sine_pi(value) / cosine_pi(value)
}

/// The power of two in `value`, as `logb` gives it.
fn exponent<T: Into<f64>>(value: T) -> f64 {
    let value: f64 = value.into();
    if value == 0.0 {
        return f64::NEG_INFINITY;
    }
    if !value.is_finite() {
        return value.abs();
    }
    let stored = ((value.to_bits() >> EXPONENT_PLACE) & EXPONENT_BITS) as i32;
    if stored != 0 {
        return f64::from(stored - EXPONENT_BIAS);
    }
    // A subnormal: count from its highest set bit.
    let fraction = value.to_bits() & ((1 << EXPONENT_PLACE) - 1);
    f64::from(63 - fraction.leading_zeros() as i32 - EXPONENT_BIAS - EXPONENT_PLACE as i32 + 1)
}

/// The next number after `value` in the direction of `toward`.
macro_rules! step_toward {
    ($value:expr, $toward:expr) => {{
        let (value, toward) = ($value, $toward);
        if value.is_nan() || toward.is_nan() {
            value + toward
        } else if value == toward {
            toward
        } else if value < toward {
            value.next_up()
        } else {
            value.next_down()
        }
    }};
}

/// Registers `vvpows` (every element to the same power).
macro_rules! scalar_power {
    ($registry:ident, $name:literal, $kind:ty) => {{
        extern "C" fn power(output: *mut $kind, exponent: *const $kind, input: *const $kind, count: *const i32) {
            unsafe {
                let exponent = at(exponent, 1, 0);
                map1(input, 1, output, 1, length(count), |value: $kind| value.powf(exponent));
            }
        }
        $registry.function($name, power as usize);
    }};
}

/// Registers `vvsincos` (sines and cosines together) and `vvcosisin` (as interleaved complex numbers).
macro_rules! both_waves {
    ($registry:ident, $pair_name:literal, $complex_name:literal, $kind:ty) => {{
        extern "C" fn pair(sines: *mut $kind, cosines: *mut $kind, input: *const $kind, count: *const i32) {
            unsafe {
                for index in 0..length(count) {
                    let (sine, cosine) = at(input, 1, index).sin_cos();
                    put(sines, 1, index, sine);
                    put(cosines, 1, index, cosine);
                }
            }
        }
        extern "C" fn complex(output: *mut Complex<$kind>, input: *const $kind, count: *const i32) {
            unsafe {
                map1(input, 1, output, 1, length(count), |value: $kind| {
                    let (sine, cosine) = value.sin_cos();
                    Complex {
                        real: cosine,
                        imaginary: sine,
                    }
                });
            }
        }
        $registry.function($pair_name, pair as usize);
        $registry.function($complex_name, complex as usize);
    }};
}

/// Registers every `vv*` function.
pub(super) fn register(registry: &mut Registry) {
    unary!(registry,
        "vvacos": x => x.acos();
        "vvacosh": x => x.acosh();
        "vvasin": x => x.asin();
        "vvasinh": x => x.asinh();
        "vvatan": x => x.atan();
        "vvatanh": x => x.atanh();
        "vvcbrt": x => x.cbrt();
        "vvceil": x => x.ceil();
        "vvcos": x => x.cos();
        "vvcosh": x => x.cosh();
        "vvcospi": x => cosine_pi(x) as _;
        "vvexp": x => x.exp();
        "vvexp2": x => x.exp2();
        "vvexpm1": x => x.exp_m1();
        "vvfabs": x => x.abs();
        "vvfloor": x => x.floor();
        "vvint": x => x.trunc();
        "vvtrunc": x => x.trunc();
        "vvlog": x => x.ln();
        "vvlog10": x => x.log10();
        "vvlog1p": x => x.ln_1p();
        "vvlog2": x => x.log2();
        "vvlogb": x => exponent(x) as _;
        "vvnint": x => x.round_ties_even();
        "vvrec": x => x.recip();
        "vvrsqrt": x => x.sqrt().recip();
        "vvsin": x => x.sin();
        "vvsinh": x => x.sinh();
        "vvsinpi": x => sine_pi(x) as _;
        "vvsqrt": x => x.sqrt();
        "vvtan": x => x.tan();
        "vvtanh": x => x.tanh();
        "vvtanpi": x => tangent_pi(x) as _;
    );
    binary!(registry,
        "vvatan2": (y, x) => y.atan2(x);
        "vvcopysign": (magnitude, sign) => magnitude.copysign(sign);
        "vvdiv": (dividend, divisor) => dividend / divisor;
        "vvfmod": (dividend, divisor) => dividend % divisor;
        "vvnextafter": (value, toward) => step_toward!(value, toward);
        "vvpow": (exponent, base) => base.powf(exponent);
        "vvremainder": (dividend, divisor) => remainder_of(dividend, divisor) as _;
    );
    scalar_power!(registry, "vvpowsf", f32);
    scalar_power!(registry, "vvpows", f64);
    both_waves!(registry, "vvsincosf", "vvcosisinf", f32);
    both_waves!(registry, "vvsincos", "vvcosisin", f64);
}
