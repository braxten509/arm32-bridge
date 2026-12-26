//! Apple's `simd` maths on several numbers at once: `_simd_sin_f4`, `_simd_pow_d2` and so on.
//!
//! Used by `super::register`. Uses Rust's own number functions, the host's `libm` for the rarer ones,
//! and `crate::loader::symbols`.
//!
//! Longer and shorter vectors are cut into these two sizes by Apple's headers. Single numbers are
//! worked out in full precision and rounded once at the end.
//!
//! Main parts, in order: the host functions, one-number and two-number functions, `register`, sine with
//! cosine, and the functions that must not go through full precision.

// Apple passes these the same way: each vector whole, in one register.
#![allow(improper_ctypes_definitions)]

use std::arch::aarch64::{float32x4_t, float64x2_t};
use std::f64::consts::{LN_10, PI};
use std::mem::transmute;

use crate::loader::symbols::{leak, Registry};

extern "C" {
    fn erf(value: f64) -> f64;
    fn erfc(value: f64) -> f64;
    fn tgamma(value: f64) -> f64;
    fn lgamma(value: f64) -> f64;
    fn remainder(value: f64, divisor: f64) -> f64;
    fn nextafter(value: f64, towards: f64) -> f64;
    fn nextafterf(value: f32, towards: f32) -> f32;
}

/// A whole number of half turns is exact, where multiplying by pi first would not be.
fn sine_of_half_turns(value: f64) -> f64 {
    let turns = value % 2.0;
    match turns {
        t if t == 0.0 || t.abs() == 1.0 => 0.0_f64.copysign(value),
        t if t == 0.5 || t == -1.5 => 1.0,
        t if t == -0.5 || t == 1.5 => -1.0,
        _ => (turns * PI).sin(),
    }
}

fn cosine_of_half_turns(value: f64) -> f64 {
    let turns = (value % 2.0).abs();
    match turns {
        t if t == 0.5 || t == 1.5 => 0.0,
        1.0 => -1.0,
        _ => (turns * PI).cos(),
    }
}

/// Defines the four-single and two-double forms of functions and one that registers them all.
macro_rules! each_number {
    ($register:ident: $($four:ident $two:ident $work:expr;)*) => {
        $(
            unsafe extern "C" fn $four(values: float32x4_t) -> float32x4_t {
                let work: fn(f64) -> f64 = $work;
                let values: [f32; 4] = transmute(values);
                transmute(values.map(|value| work(f64::from(value)) as f32))
            }
            unsafe extern "C" fn $two(values: float64x2_t) -> float64x2_t {
                let work: fn(f64) -> f64 = $work;
                let values: [f64; 2] = transmute(values);
                transmute(values.map(work))
            }
        )*
        fn $register(registry: &mut Registry) {
            $(
                registry.function(stringify!($four), $four as usize);
                registry.function(stringify!($two), $two as usize);
            )*
        }
    };
}

macro_rules! each_pair {
    ($register:ident: $($four:ident $two:ident $work:expr;)*) => {
        $(
            unsafe extern "C" fn $four(first: float32x4_t, second: float32x4_t) -> float32x4_t {
                let work: fn(f64, f64) -> f64 = $work;
                let (first, second): ([f32; 4], [f32; 4]) = (transmute(first), transmute(second));
                transmute(std::array::from_fn::<f32, 4, _>(|i| {
                    work(f64::from(first[i]), f64::from(second[i])) as f32
                }))
            }
            unsafe extern "C" fn $two(first: float64x2_t, second: float64x2_t) -> float64x2_t {
                let work: fn(f64, f64) -> f64 = $work;
                let (first, second): ([f64; 2], [f64; 2]) = (transmute(first), transmute(second));
                transmute(std::array::from_fn::<f64, 2, _>(|i| work(first[i], second[i])))
            }
        )*
        fn $register(registry: &mut Registry) {
            $(
                registry.function(stringify!($four), $four as usize);
                registry.function(stringify!($two), $two as usize);
            )*
        }
    };
}

each_number! {
    register_single:
    _simd_sin_f4 _simd_sin_d2 f64::sin;
    _simd_cos_f4 _simd_cos_d2 f64::cos;
    _simd_tan_f4 _simd_tan_d2 f64::tan;
    _simd_asin_f4 _simd_asin_d2 f64::asin;
    _simd_acos_f4 _simd_acos_d2 f64::acos;
    _simd_atan_f4 _simd_atan_d2 f64::atan;
    _simd_sinh_f4 _simd_sinh_d2 f64::sinh;
    _simd_cosh_f4 _simd_cosh_d2 f64::cosh;
    _simd_tanh_f4 _simd_tanh_d2 f64::tanh;
    _simd_asinh_f4 _simd_asinh_d2 f64::asinh;
    _simd_acosh_f4 _simd_acosh_d2 f64::acosh;
    _simd_atanh_f4 _simd_atanh_d2 f64::atanh;
    _simd_sinpi_f4 _simd_sinpi_d2 sine_of_half_turns;
    _simd_cospi_f4 _simd_cospi_d2 cosine_of_half_turns;
    _simd_tanpi_f4 _simd_tanpi_d2 |value| sine_of_half_turns(value) / cosine_of_half_turns(value);
    _simd_exp_f4 _simd_exp_d2 f64::exp;
    _simd_exp2_f4 _simd_exp2_d2 f64::exp2;
    _simd_exp10_f4 _simd_exp10_d2 |value| if value.fract() == 0.0 { 10f64.powf(value) } else { (value * LN_10).exp() };
    _simd_expm1_f4 _simd_expm1_d2 f64::exp_m1;
    _simd_log_f4 _simd_log_d2 f64::ln;
    _simd_log2_f4 _simd_log2_d2 f64::log2;
    _simd_log10_f4 _simd_log10_d2 f64::log10;
    _simd_log1p_f4 _simd_log1p_d2 f64::ln_1p;
    _simd_cbrt_f4 _simd_cbrt_d2 f64::cbrt;
    _simd_round_f4 _simd_round_d2 f64::round;
    _simd_erf_f4 _simd_erf_d2 |value| unsafe { erf(value) };
    _simd_erfc_f4 _simd_erfc_d2 |value| unsafe { erfc(value) };
    _simd_tgamma_f4 _simd_tgamma_d2 |value| unsafe { tgamma(value) };
    _simd_lgamma_f4 _simd_lgamma_d2 |value| unsafe { lgamma(value) };
}

each_pair! {
    register_pairs:
    _simd_atan2_f4 _simd_atan2_d2 f64::atan2;
    _simd_pow_f4 _simd_pow_d2 f64::powf;
    _simd_hypot_f4 _simd_hypot_d2 f64::hypot;
    _simd_fmod_f4 _simd_fmod_d2 |value, divisor| value % divisor;
    _simd_remainder_f4 _simd_remainder_d2 |value, divisor| unsafe { remainder(value, divisor) };
}

/// Two, three or four columns of `NUMBERS` places, one on the slanted line and zero elsewhere.
#[repr(C, align(32))]
struct Columns<T, const NUMBERS: usize>([T; NUMBERS]);

fn identity<T: Copy + From<u8>, const NUMBERS: usize>(step: usize, columns: usize) -> Columns<T, NUMBERS> {
    let mut numbers = [T::from(0); NUMBERS];
    for column in 0..columns {
        numbers[column * step + column] = T::from(1);
    }
    Columns(numbers)
}

pub(super) fn register(registry: &mut Registry) {
    register_single(registry);
    register_pairs(registry);
    registry.function("__sin_f4", _simd_sin_f4 as usize);
    registry.function("__cos_f4", _simd_cos_f4 as usize);
    registry.function("__sin_d2", _simd_sin_d2 as usize);
    registry.function("__cos_d2", _simd_cos_d2 as usize);
    registry.function("_simd_fma_f4", multiply_add_four as usize);
    registry.function("_simd_fma_d2", multiply_add_two as usize);
    registry.function("_simd_nextafter_f4", next_four as usize);
    registry.function("_simd_nextafter_d2", next_two as usize);
    registry.function("_simd_sincos_f4", sine_cosine_four as usize);
    registry.function("_simd_sincos_d2", sine_cosine_two as usize);
    registry.function("_simd_sincospi_f4", sine_cosine_turns_four as usize);
    registry.function("_simd_sincospi_d2", sine_cosine_turns_two as usize);
    registry.function("__sincos", sine_cosine as usize);
    registry.function("__sincosf", sine_cosine_single as usize);
    registry.function("__sincospi", sine_cosine_turns as usize);
    registry.function("__sincospif", sine_cosine_turns_single as usize);
    // A column of three takes the room of four.
    registry.data("matrix_identity_float2x2", leak(identity::<f32, 4>(2, 2)));
    registry.data("matrix_identity_float3x3", leak(identity::<f32, 12>(4, 3)));
    registry.data("matrix_identity_double2x2", leak(identity::<f64, 4>(2, 2)));
    registry.data("matrix_identity_double3x3", leak(identity::<f64, 12>(4, 3)));
    registry.data("matrix_identity_double4x4", leak(identity::<f64, 16>(4, 4)));
    registry.data("matrix_identity_half2x2", leak(half_identity(2, 2)));
    registry.data("matrix_identity_half3x3", leak(half_identity(4, 3)));
    registry.data("matrix_identity_half4x4", leak(half_identity(4, 4)));
}

/// Half-precision numbers, as their bits.
fn half_identity(step: usize, columns: usize) -> Columns<u16, 16> {
    const ONE: u16 = 0x3C00;
    let Columns(numbers) = identity::<u16, 16>(step, columns);
    Columns(numbers.map(|number| number * ONE))
}

// ----- Sine with cosine -----

unsafe extern "C" fn sine_cosine_four(values: float32x4_t, sines: *mut float32x4_t, cosines: *mut float32x4_t) {
    *sines = _simd_sin_f4(values);
    *cosines = _simd_cos_f4(values);
}

unsafe extern "C" fn sine_cosine_two(values: float64x2_t, sines: *mut float64x2_t, cosines: *mut float64x2_t) {
    *sines = _simd_sin_d2(values);
    *cosines = _simd_cos_d2(values);
}

unsafe extern "C" fn sine_cosine_turns_four(values: float32x4_t, sines: *mut float32x4_t, cosines: *mut float32x4_t) {
    *sines = _simd_sinpi_f4(values);
    *cosines = _simd_cospi_f4(values);
}

unsafe extern "C" fn sine_cosine_turns_two(values: float64x2_t, sines: *mut float64x2_t, cosines: *mut float64x2_t) {
    *sines = _simd_sinpi_d2(values);
    *cosines = _simd_cospi_d2(values);
}

unsafe extern "C" fn sine_cosine(value: f64, sine: *mut f64, cosine: *mut f64) {
    (*sine, *cosine) = value.sin_cos();
}

unsafe extern "C" fn sine_cosine_single(value: f32, sine: *mut f32, cosine: *mut f32) {
    (*sine, *cosine) = value.sin_cos();
}

unsafe extern "C" fn sine_cosine_turns(value: f64, sine: *mut f64, cosine: *mut f64) {
    *sine = sine_of_half_turns(value);
    *cosine = cosine_of_half_turns(value);
}

unsafe extern "C" fn sine_cosine_turns_single(value: f32, sine: *mut f32, cosine: *mut f32) {
    *sine = sine_of_half_turns(f64::from(value)) as f32;
    *cosine = cosine_of_half_turns(f64::from(value)) as f32;
}

// ----- Functions with one rounding of their own -----

unsafe extern "C" fn multiply_add_four(first: float32x4_t, second: float32x4_t, added: float32x4_t) -> float32x4_t {
    let (first, second): ([f32; 4], [f32; 4]) = (transmute(first), transmute(second));
    let added: [f32; 4] = transmute(added);
    transmute(std::array::from_fn::<f32, 4, _>(|i| {
        first[i].mul_add(second[i], added[i])
    }))
}

unsafe extern "C" fn multiply_add_two(first: float64x2_t, second: float64x2_t, added: float64x2_t) -> float64x2_t {
    let (first, second): ([f64; 2], [f64; 2]) = (transmute(first), transmute(second));
    let added: [f64; 2] = transmute(added);
    transmute(std::array::from_fn::<f64, 2, _>(|i| {
        first[i].mul_add(second[i], added[i])
    }))
}

unsafe extern "C" fn next_four(values: float32x4_t, towards: float32x4_t) -> float32x4_t {
    let (values, towards): ([f32; 4], [f32; 4]) = (transmute(values), transmute(towards));
    transmute(std::array::from_fn::<f32, 4, _>(|i| nextafterf(values[i], towards[i])))
}

unsafe extern "C" fn next_two(values: float64x2_t, towards: float64x2_t) -> float64x2_t {
    let (values, towards): ([f64; 2], [f64; 2]) = (transmute(values), transmute(towards));
    transmute(std::array::from_fn::<f64, 2, _>(|i| nextafter(values[i], towards[i])))
}
