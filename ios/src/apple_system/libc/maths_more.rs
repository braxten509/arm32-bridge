//! The rest of Apple's maths library.
//!
//! Whole-number rounding, picking and combining, number classes, turns measured in half circles,
//! `long double` names and the rounding mode.
//!
//! Used by `super::register`. Uses the host's `libm` for what follows the rounding mode, Rust's
//! own number functions for the rest, and `crate::loader::symbols`.
//!
//! On Apple's 64-bit ARM `long double` is `double`, so each name ending in `l` is the plain one.
//! Compilers turn most of these into single instructions, but a game built without that, or one
//! that takes a function's address, needs the real thing.
//!
//! Main parts, in order: host functions, `register`, rounding and combining, number classes,
//! half-circle turns, log-gamma's sign, and the floating-point surroundings (`fenv.h`).

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::OnceLock;

use crate::loader::symbols::{leak, Registry};

/// `FP_ILOGB0` and `FP_ILOGBNAN` on Apple's systems (the host's differ).
const NO_EXPONENT: i32 = i32::MIN;
const SINGLE_EXPONENT_BITS: u32 = 0x7F80_0000;
const FULL_TURN: f64 = 2.0;
/// The rounding-mode bits of `FPCR`, which `fegetround` answers as they are.
const ROUNDING_BITS: u64 = 0x00C0_0000;
/// Invalid, divide by zero, overflow, underflow, inexact, and Apple's `FE_FLUSHTOZERO`.
const EXCEPTION_BITS: u64 = 0x9F;

extern "C" {
    fn rint(value: f64) -> f64;
    fn rintf(value: f32) -> f32;
    fn nearbyint(value: f64) -> f64;
    fn nearbyintf(value: f32) -> f32;
    fn llrint(value: f64) -> i64;
    fn llrintf(value: f32) -> i64;
    #[link_name = "lgamma_r"]
    fn host_log_gamma(value: f64, sign: *mut i32) -> f64;
    #[link_name = "lgammaf_r"]
    fn host_log_gamma_float(value: f32, sign: *mut i32) -> f32;
    #[link_name = "frexpf"]
    fn host_frexpf(value: f32, exponent: *mut i32) -> f32;
}

/// Functions whose `long double` form is the `double` one: the game's `sinl` is `sin`.
const LONG_DOUBLE_NAMES: &[&str] = &[
    "acosh",
    "asin",
    "asinh",
    "atan",
    "atan2",
    "atanh",
    "cbrt",
    "ceil",
    "copysign",
    "cos",
    "cosh",
    "erf",
    "erfc",
    "exp",
    "exp2",
    "expm1",
    "fabs",
    "fdim",
    "floor",
    "fma",
    "fmax",
    "fmin",
    "fmod",
    "hypot",
    "ilogb",
    "lgamma",
    "llrint",
    "llround",
    "log",
    "log10",
    "log1p",
    "log2",
    "logb",
    "lrint",
    "lround",
    "modf",
    "nan",
    "nearbyint",
    "nextafter",
    "nexttoward",
    "pow",
    "remainder",
    "remquo",
    "rint",
    "round",
    "scalbln",
    "scalbn",
    "sin",
    "sinh",
    "sqrt",
    "tan",
    "tanh",
    "tgamma",
    "trunc",
];

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "rint": rint, "rintf": rintf, "nearbyint": nearbyint, "nearbyintf": nearbyintf, "llrint": llrint, "llrintf": llrintf,
        "frexpf": host_frexpf, "lround": round_to_whole, "llround": round_to_whole,
        "lroundf": round_single_to_whole, "llroundf": round_single_to_whole, "roundf": round_single,
        "trunc": truncate, "truncf": truncate_single, "ceilf": ceiling_single, "floorf": floor_single,
        "fabs": absolute, "fabsf": absolute_single, "sqrt": square_root, "sqrtf": square_root_single,
        "nexttowardf": next_single, "copysign": copy_sign, "copysignf": copy_sign_single, "fmax": larger, "fmaxf": larger_single,
        "fmin": smaller, "fminf": smaller_single, "fma": multiply_add, "fmaf": multiply_add_single,
        "ilogb": exponent, "ilogbf": exponent_single, "scalbln": scale, "scalbnf": scale_single,
        "scalblnf": scale_single_long, "finite": is_finite, "significand": significand,
        "__fpclassifyf": classify_single, "__isnand": is_nan, "__isnanf": is_nan_single, "__isinfd": is_infinite,
        "__isinff": is_infinite_single, "__isfinited": is_finite, "__isfinitef": is_finite_single,
        "__isnormald": is_normal, "__isnormalf": is_normal_single, "__signbitd": sign_bit,
        "__signbitf": sign_bit_single, "__sinpi": sine_of_half_turns, "__cospi": cosine_of_half_turns,
        "__tanpi": tangent_of_half_turns, "__sinpif": sine_of_half_turns_single,
        "__cospif": cosine_of_half_turns_single, "__tanpif": tangent_of_half_turns_single,
        "__sincospi_stret": both_of_half_turns, "__sincospif_stret": both_of_half_turns_single,
        "lgamma": log_gamma, "lgammaf": log_gamma_single, "gamma": log_gamma,
        "fegetround": rounding_mode, "fesetround": set_rounding_mode, "feclearexcept": clear_exceptions,
        "feraiseexcept": raise_exceptions, "fetestexcept": test_exceptions, "fegetenv": store_surroundings,
        "fesetenv": load_surroundings, "feholdexcept": hold_exceptions, "feupdateenv": update_surroundings,
    );
    registry.data("signgam", gamma_sign() as *const AtomicI32 as usize);
    registry.data("_FE_DFL_ENV", leak([0u64; 2]));
    registry.data("_FE_DFL_DISABLE_SSE_DENORMS_ENV", leak([0u64, 1 << 24]));
    same_as(registry, "drem", "remainder");
    same_as(registry, "nexttoward", "nextafter");
}

/// The next `float` from `from` toward `to`, which may lie between two of them.
extern "C" fn next_single(from: f32, to: f64) -> f32 {
    match f64::from(from).partial_cmp(&to) {
        None => f32::NAN,
        Some(std::cmp::Ordering::Less) => from.next_up(),
        Some(std::cmp::Ordering::Greater) => from.next_down(),
        Some(std::cmp::Ordering::Equal) => to as f32,
    }
}

/// Gives each `long double` name its `double` function, once all of those are known.
pub(super) fn register_long_double_names(registry: &mut Registry) {
    for name in LONG_DOUBLE_NAMES {
        same_as(registry, &format!("{name}l"), name);
    }
}

fn same_as(registry: &mut Registry, name: &str, plain: &str) {
    if let Some((address, _)) = registry.get(plain) {
        registry.function(name, address);
    }
}

// ----- Rounding and combining -----

extern "C" fn round_to_whole(value: f64) -> i64 {
    value.round() as i64
}

extern "C" fn round_single_to_whole(value: f32) -> i64 {
    value.round() as i64
}

extern "C" fn round_single(value: f32) -> f32 {
    value.round()
}

extern "C" fn truncate(value: f64) -> f64 {
    value.trunc()
}

extern "C" fn truncate_single(value: f32) -> f32 {
    value.trunc()
}

extern "C" fn ceiling_single(value: f32) -> f32 {
    value.ceil()
}

extern "C" fn floor_single(value: f32) -> f32 {
    value.floor()
}

extern "C" fn absolute(value: f64) -> f64 {
    value.abs()
}

extern "C" fn absolute_single(value: f32) -> f32 {
    value.abs()
}

extern "C" fn square_root(value: f64) -> f64 {
    value.sqrt()
}

extern "C" fn square_root_single(value: f32) -> f32 {
    value.sqrt()
}

extern "C" fn copy_sign(value: f64, sign: f64) -> f64 {
    value.copysign(sign)
}

extern "C" fn copy_sign_single(value: f32, sign: f32) -> f32 {
    value.copysign(sign)
}

extern "C" fn larger(x: f64, y: f64) -> f64 {
    x.max(y)
}

extern "C" fn larger_single(x: f32, y: f32) -> f32 {
    x.max(y)
}

extern "C" fn smaller(x: f64, y: f64) -> f64 {
    x.min(y)
}

extern "C" fn smaller_single(x: f32, y: f32) -> f32 {
    x.min(y)
}

extern "C" fn multiply_add(x: f64, y: f64, z: f64) -> f64 {
    x.mul_add(y, z)
}

extern "C" fn multiply_add_single(x: f32, y: f32, z: f32) -> f32 {
    x.mul_add(y, z)
}

/// The power of two in `value`, as `ilogb` counts it.
extern "C" fn exponent(value: f64) -> i32 {
    if value == 0.0 || value.is_nan() {
        return NO_EXPONENT;
    }
    if value.is_infinite() {
        return i32::MAX;
    }
    let raw = (value.to_bits() >> 52 & 0x7FF) as i32;
    if raw != 0 {
        return raw - 1023;
    }
    let fraction = value.to_bits() << 12;
    -1023 - fraction.leading_zeros() as i32
}

extern "C" fn exponent_single(value: f32) -> i32 {
    exponent(f64::from(value))
}

/// `value` times two to the power `by`, stepping where one step would leave the range of numbers.
extern "C" fn scale(value: f64, by: i64) -> f64 {
    let mut rest = by.clamp(-5000, 5000) as i32;
    let mut value = value;
    while rest > 1023 {
        value *= f64::from_bits(0x7FE0_0000_0000_0000);
        rest -= 1023;
    }
    while rest < -969 {
        // Two steps of 2^-969 keep a number that ends up subnormal from being rounded twice.
        value *= f64::from_bits((1023 - 969) << 52);
        rest += 969;
    }
    value * f64::from_bits(((1023 + rest) as u64) << 52)
}

extern "C" fn scale_single(value: f32, by: i32) -> f32 {
    scale_single_long(value, i64::from(by))
}

/// Exact as a `double`, then rounded once to a `float`.
extern "C" fn scale_single_long(value: f32, by: i64) -> f32 {
    scale(f64::from(value), by.clamp(-600, 600)) as f32
}

/// The number between 1 and 2 left when the power of two is taken out.
extern "C" fn significand(value: f64) -> f64 {
    if value == 0.0 || !value.is_finite() {
        return value;
    }
    scale(value, -i64::from(exponent(value)))
}

// ----- Number classes -----

extern "C" fn classify_single(value: f32) -> i32 {
    super::maths::class_number(value.classify())
}

extern "C" fn is_nan(value: f64) -> i32 {
    i32::from(value.is_nan())
}

extern "C" fn is_nan_single(value: f32) -> i32 {
    i32::from(value.is_nan())
}

extern "C" fn is_infinite(value: f64) -> i32 {
    i32::from(value.is_infinite())
}

extern "C" fn is_infinite_single(value: f32) -> i32 {
    i32::from(value.is_infinite())
}

extern "C" fn is_finite(value: f64) -> i32 {
    i32::from(value.is_finite())
}

extern "C" fn is_finite_single(value: f32) -> i32 {
    i32::from(value.is_finite())
}

extern "C" fn is_normal(value: f64) -> i32 {
    i32::from(value.is_normal())
}

extern "C" fn is_normal_single(value: f32) -> i32 {
    i32::from(value.is_normal() && value.to_bits() & SINGLE_EXPONENT_BITS != 0)
}

extern "C" fn sign_bit(value: f64) -> i32 {
    i32::from(value.is_sign_negative())
}

extern "C" fn sign_bit_single(value: f32) -> i32 {
    i32::from(value.is_sign_negative())
}

// ----- Turns in half circles: __sinpi(0.5) is exactly 1 -----

#[repr(C)]
struct Both {
    sine: f64,
    cosine: f64,
}

#[repr(C)]
struct BothSingle {
    sine: f32,
    cosine: f32,
}

/// The sine and cosine of `value` half circles: exact at every quarter turn.
fn half_turns(value: f64) -> (f64, f64) {
    if !value.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    let within = value % FULL_TURN;
    let quarter = (within * 2.0).round();
    let angle = (within - quarter * 0.5) * std::f64::consts::PI;
    let (sine, cosine) = (angle.sin(), angle.cos());
    let (sine, cosine) = match (quarter as i64).rem_euclid(4) {
        0 => (sine, cosine),
        1 => (cosine, -sine),
        2 => (-sine, -cosine),
        _ => (-cosine, sine),
    };
    // A whole number of half circles has a zero sine with the angle's own sign, and no "-0" cosine.
    let sine = if sine == 0.0 { 0.0_f64.copysign(value) } else { sine };
    (sine, cosine + 0.0)
}

extern "C" fn sine_of_half_turns(value: f64) -> f64 {
    half_turns(value).0
}

extern "C" fn cosine_of_half_turns(value: f64) -> f64 {
    half_turns(value).1
}

extern "C" fn tangent_of_half_turns(value: f64) -> f64 {
    let (sine, cosine) = half_turns(value);
    sine / cosine
}

extern "C" fn sine_of_half_turns_single(value: f32) -> f32 {
    half_turns(f64::from(value)).0 as f32
}

extern "C" fn cosine_of_half_turns_single(value: f32) -> f32 {
    half_turns(f64::from(value)).1 as f32
}

extern "C" fn tangent_of_half_turns_single(value: f32) -> f32 {
    tangent_of_half_turns(f64::from(value)) as f32
}

extern "C" fn both_of_half_turns(value: f64) -> Both {
    let (sine, cosine) = half_turns(value);
    Both { sine, cosine }
}

extern "C" fn both_of_half_turns_single(value: f32) -> BothSingle {
    let (sine, cosine) = half_turns(f64::from(value));
    BothSingle {
        sine: sine as f32,
        cosine: cosine as f32,
    }
}

// ----- Log-gamma, which leaves its sign in `signgam` -----

fn gamma_sign() -> &'static AtomicI32 {
    static SIGN: OnceLock<&'static AtomicI32> = OnceLock::new();
    SIGN.get_or_init(|| Box::leak(Box::new(AtomicI32::new(0))))
}

extern "C" fn log_gamma(value: f64) -> f64 {
    let mut sign = 0;
    let answer = super::maths::keeping_errno(|| unsafe { host_log_gamma(value, &mut sign) });
    gamma_sign().store(sign, Ordering::Relaxed);
    answer
}

extern "C" fn log_gamma_single(value: f32) -> f32 {
    let mut sign = 0;
    let answer = super::maths::keeping_errno(|| unsafe { host_log_gamma_float(value, &mut sign) });
    gamma_sign().store(sign, Ordering::Relaxed);
    answer
}

// ----- fenv.h: Apple's fenv_t is { fpsr, fpcr }, 8 bytes each -----

#[repr(C)]
struct Surroundings {
    status: u64,
    control: u64,
}

fn control() -> u64 {
    let value: u64;
    unsafe { std::arch::asm!("mrs {}, fpcr", out(reg) value) };
    value
}

fn set_control(value: u64) {
    unsafe { std::arch::asm!("msr fpcr, {}", in(reg) value) };
}

fn status() -> u64 {
    let value: u64;
    unsafe { std::arch::asm!("mrs {}, fpsr", out(reg) value) };
    value
}

fn set_status(value: u64) {
    unsafe { std::arch::asm!("msr fpsr, {}", in(reg) value) };
}

extern "C" fn rounding_mode() -> i32 {
    (control() & ROUNDING_BITS) as i32
}

extern "C" fn set_rounding_mode(mode: i32) -> i32 {
    if mode as u32 as u64 & !ROUNDING_BITS != 0 {
        return 1;
    }
    set_control(control() & !ROUNDING_BITS | mode as u64);
    0
}

extern "C" fn clear_exceptions(which: i32) -> i32 {
    set_status(status() & !(which as u64 & EXCEPTION_BITS));
    0
}

extern "C" fn raise_exceptions(which: i32) -> i32 {
    set_status(status() | which as u64 & EXCEPTION_BITS);
    0
}

extern "C" fn test_exceptions(which: i32) -> i32 {
    (status() & which as u64 & EXCEPTION_BITS) as i32
}

unsafe extern "C" fn store_surroundings(out: *mut Surroundings) -> i32 {
    out.write(Surroundings {
        status: status(),
        control: control(),
    });
    0
}

unsafe extern "C" fn load_surroundings(from: *const Surroundings) -> i32 {
    set_status((*from).status);
    set_control((*from).control);
    0
}

unsafe extern "C" fn hold_exceptions(out: *mut Surroundings) -> i32 {
    store_surroundings(out);
    set_status(status() & !EXCEPTION_BITS);
    0
}

/// Goes back to `from`, keeping what was raised since.
unsafe extern "C" fn update_surroundings(from: *const Surroundings) -> i32 {
    let raised = status() & EXCEPTION_BITS;
    load_surroundings(from);
    set_status(status() | raised);
    0
}
