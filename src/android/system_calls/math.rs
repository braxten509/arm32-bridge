//! `libm` floating-point math handlers for ARM32 softfp callers.
//!
//! Used by `super::handler_for` and `ios/src/guest32/`. Uses `crate::engine::runtime` and host
//! `libm` C functions alongside Rust standard library math methods.
//!
//! Under ARM32 Android softfp, a `double` arrives in a register pair (or 8-aligned stack slot)
//! and returns in `r0:r1`, while a `float` arrives and returns in `r0`. Main parts, in order:
//! host `libm` imports, helper macros, `ilogb`, and `handler` dispatch.

use crate::engine::runtime::{mem, ArgSource, Handler, Ret};
use crate::handler;

#[allow(non_upper_case_globals)]
mod host_math {
    extern "C" {
        pub fn sin(x: f64) -> f64;
        pub fn cos(x: f64) -> f64;
        pub fn tan(x: f64) -> f64;
        pub fn asin(x: f64) -> f64;
        pub fn acos(x: f64) -> f64;
        pub fn atan(x: f64) -> f64;
        pub fn sinh(x: f64) -> f64;
        pub fn cosh(x: f64) -> f64;
        pub fn tanh(x: f64) -> f64;
        pub fn asinh(x: f64) -> f64;
        pub fn acosh(x: f64) -> f64;
        pub fn atanh(x: f64) -> f64;
        pub fn exp(x: f64) -> f64;
        pub fn exp2(x: f64) -> f64;
        pub fn expm1(x: f64) -> f64;
        pub fn log(x: f64) -> f64;
        pub fn log10(x: f64) -> f64;
        pub fn log1p(x: f64) -> f64;
        pub fn logb(x: f64) -> f64;
        pub fn cbrt(x: f64) -> f64;
        pub fn ceil(x: f64) -> f64;
        pub fn floor(x: f64) -> f64;
        pub fn sqrt(x: f64) -> f64;
        pub fn rint(x: f64) -> f64;
        pub fn nearbyint(x: f64) -> f64;
        pub fn erf(x: f64) -> f64;
        pub fn erfc(x: f64) -> f64;
        pub fn lgamma(x: f64) -> f64;
        pub fn tgamma(x: f64) -> f64;
        pub fn atan2(y: f64, x: f64) -> f64;
        pub fn pow(x: f64, y: f64) -> f64;
        pub fn fmod(x: f64, y: f64) -> f64;
        pub fn hypot(x: f64, y: f64) -> f64;
        pub fn remainder(x: f64, y: f64) -> f64;
        pub fn nextafter(x: f64, y: f64) -> f64;
        pub fn remquo(x: f64, y: f64, quotient: *mut i32) -> f64;
        pub fn modf(x: f64, integer: *mut f64) -> f64;
        pub fn frexp(x: f64, exponent: *mut i32) -> f64;
        pub fn scalbn(x: f64, exponent: i32) -> f64;
        pub fn lrint(x: f64) -> i64;
        pub fn llrint(x: f64) -> i64;
        pub fn sinf(x: f32) -> f32;
        pub fn cosf(x: f32) -> f32;
        pub fn tanf(x: f32) -> f32;
        pub fn asinf(x: f32) -> f32;
        pub fn acosf(x: f32) -> f32;
        pub fn atanf(x: f32) -> f32;
        pub fn exp2f(x: f32) -> f32;
        pub fn expf(x: f32) -> f32;
        pub fn logf(x: f32) -> f32;
        pub fn sqrtf(x: f32) -> f32;
        pub fn floorf(x: f32) -> f32;
        pub fn ceilf(x: f32) -> f32;
        pub fn atan2f(y: f32, x: f32) -> f32;
        pub fn powf(x: f32, y: f32) -> f32;
        pub fn fmodf(x: f32, y: f32) -> f32;
        pub fn nextafterf(x: f32, y: f32) -> f32;
    }
}

macro_rules! unary_double {
    ($function:path) => {
        handler!(|uc, args| Ret::F64(unsafe { $function(args.f64()) }))
    };
}
macro_rules! binary_double {
    ($function:path) => {
        handler!(|uc, args| {
            let x = args.f64();
            let y = args.f64();
            Ret::F64(unsafe { $function(x, y) })
        })
    };
}
macro_rules! unary_float {
    ($function:path) => {
        handler!(|uc, args| Ret::F32(unsafe { $function(args.f32()) }))
    };
}
macro_rules! binary_float {
    ($function:path) => {
        handler!(|uc, args| {
            let x = args.f32();
            let y = args.f32();
            Ret::F32(unsafe { $function(x, y) })
        })
    };
}

/// ilogb: the binary exponent; FP_ILOGB0 / FP_ILOGBNAN are INT_MIN / INT_MAX on bionic.
fn ilogb(x: f64) -> i32 {
    if x == 0.0 {
        i32::MIN
    } else if x.is_nan() {
        i32::MAX
    } else if x.is_infinite() {
        i32::MAX
    } else {
        x.abs().log2().floor() as i32
    }
}

pub fn handler(name: &str) -> Option<Handler> {
    match name {
        "sin" => unary_double!(host_math::sin),
        "cos" => unary_double!(host_math::cos),
        "tan" => unary_double!(host_math::tan),
        "asin" => unary_double!(host_math::asin),
        "acos" => unary_double!(host_math::acos),
        "atan" => unary_double!(host_math::atan),
        "sinh" => unary_double!(host_math::sinh),
        "cosh" => unary_double!(host_math::cosh),
        "tanh" => unary_double!(host_math::tanh),
        "asinh" => unary_double!(host_math::asinh),
        "acosh" => unary_double!(host_math::acosh),
        "atanh" => unary_double!(host_math::atanh),
        "exp" => unary_double!(host_math::exp),
        "exp2" => unary_double!(host_math::exp2),
        "expm1" => unary_double!(host_math::expm1),
        "log" => unary_double!(host_math::log),
        "log10" => unary_double!(host_math::log10),
        "log1p" => unary_double!(host_math::log1p),
        "logb" => unary_double!(host_math::logb),
        "cbrt" => unary_double!(host_math::cbrt),
        "ceil" => unary_double!(host_math::ceil),
        "floor" => unary_double!(host_math::floor),
        "sqrt" => unary_double!(host_math::sqrt),
        "rint" => unary_double!(host_math::rint),
        "nearbyint" => unary_double!(host_math::nearbyint),
        "erf" => unary_double!(host_math::erf),
        "erfc" => unary_double!(host_math::erfc),
        "lgamma" => unary_double!(host_math::lgamma),
        "tgamma" => unary_double!(host_math::tgamma),
        "atan2" => binary_double!(host_math::atan2),
        "pow" => binary_double!(host_math::pow),
        "fmod" => binary_double!(host_math::fmod),
        "hypot" => binary_double!(host_math::hypot),
        "remainder" => binary_double!(host_math::remainder),
        "nextafter" => binary_double!(host_math::nextafter),
        "sinf" => unary_float!(host_math::sinf),
        "cosf" => unary_float!(host_math::cosf),
        "tanf" => unary_float!(host_math::tanf),
        "asinf" => unary_float!(host_math::asinf),
        "acosf" => unary_float!(host_math::acosf),
        "atanf" => unary_float!(host_math::atanf),
        "exp2f" => unary_float!(host_math::exp2f),
        "expf" => unary_float!(host_math::expf),
        "logf" => unary_float!(host_math::logf),
        "sqrtf" => unary_float!(host_math::sqrtf),
        "floorf" => unary_float!(host_math::floorf),
        "ceilf" => unary_float!(host_math::ceilf),
        "atan2f" => binary_float!(host_math::atan2f),
        "powf" => binary_float!(host_math::powf),
        "fmodf" => binary_float!(host_math::fmodf),
        "nextafterf" => binary_float!(host_math::nextafterf),
        // Float and double functions Rust's standard library has itself.
        "acoshf" => handler!(|uc, args| Ret::F32(args.f32().acosh())),
        "asinhf" => handler!(|uc, args| Ret::F32(args.f32().asinh())),
        "atanhf" => handler!(|uc, args| Ret::F32(args.f32().atanh())),
        "cbrtf" => handler!(|uc, args| Ret::F32(args.f32().cbrt())),
        "coshf" => handler!(|uc, args| Ret::F32(args.f32().cosh())),
        "sinhf" => handler!(|uc, args| Ret::F32(args.f32().sinh())),
        "tanhf" => handler!(|uc, args| Ret::F32(args.f32().tanh())),
        "log10f" => handler!(|uc, args| Ret::F32(args.f32().log10())),
        "log2f" => handler!(|uc, args| Ret::F32(args.f32().log2())),
        "log2" => handler!(|uc, args| Ret::F64(args.f64().log2())),
        "roundf" => handler!(|uc, args| Ret::F32(args.f32().round())),
        "round" => handler!(|uc, args| Ret::F64(args.f64().round())),
        "truncf" => handler!(|uc, args| Ret::F32(args.f32().trunc())),
        "trunc" => handler!(|uc, args| Ret::F64(args.f64().trunc())),
        // The default rounding mode: to nearest, ties to even.
        "rintf" | "nearbyintf" => handler!(|uc, args| Ret::F32(args.f32().round_ties_even())),
        "fmaf" => handler!(|uc, args| {
            let (x, y, z) = (args.f32(), args.f32(), args.f32());
            Ret::F32(x.mul_add(y, z))
        }),
        "fma" => handler!(|uc, args| {
            let (x, y, z) = (args.f64(), args.f64(), args.f64());
            Ret::F64(x.mul_add(y, z))
        }),
        "fmaxf" => handler!(|uc, args| {
            let (x, y) = (args.f32(), args.f32());
            Ret::F32(x.max(y))
        }),
        "fminf" => handler!(|uc, args| {
            let (x, y) = (args.f32(), args.f32());
            Ret::F32(x.min(y))
        }),
        // Like C's: a NaN gives way to the other number.
        "fmax" => handler!(|uc, args| {
            let (x, y) = (args.f64(), args.f64());
            Ret::F64(x.max(y))
        }),
        "fmin" => handler!(|uc, args| {
            let (x, y) = (args.f64(), args.f64());
            Ret::F64(x.min(y))
        }),
        "ldexpf" | "scalbnf" => handler!(|uc, args| {
            let (x, exponent) = (args.f32(), args.i32());
            Ret::F32((x as f64 * 2f64.powi(exponent)) as f32)
        }),
        "ilogb" => handler!(|uc, args| Ret::U32(ilogb(args.f64()) as u32)),
        "ilogbf" => handler!(|uc, args| Ret::U32(ilogb(args.f32() as f64) as u32)),
        "modff" => handler!(|uc, args| {
            let (x, integer_out) = (args.f32(), args.u32());
            let integer = x.trunc();
            mem().write_u32(integer_out, integer.to_bits());
            Ret::F32(if x.is_infinite() {
                0.0f32.copysign(x)
            } else {
                x - integer
            })
        }),
        "sincos" => handler!(|uc, args| {
            let (x, sine_out, cosine_out) = (args.f64(), args.u32(), args.u32());
            mem().write_u64(sine_out, x.sin().to_bits());
            mem().write_u64(cosine_out, x.cos().to_bits());
            Ret::Void
        }),
        "sincosf" => handler!(|uc, args| {
            let (x, sine_out, cosine_out) = (args.f32(), args.u32(), args.u32());
            mem().write_u32(sine_out, x.sin().to_bits());
            mem().write_u32(cosine_out, x.cos().to_bits());
            Ret::Void
        }),
        "ldexp" | "scalbn" | "scalbnl" => handler!(|uc, args| {
            let x = args.f64();
            let exponent = args.i32();
            Ret::F64(unsafe { host_math::scalbn(x, exponent) })
        }),
        "modf" => handler!(|uc, args| {
            let x = args.f64();
            let integer_out = args.u32();
            let mut integer = 0.0;
            let fraction = unsafe { host_math::modf(x, &mut integer) };
            mem().write_u64(integer_out, integer.to_bits());
            Ret::F64(fraction)
        }),
        "frexp" => handler!(|uc, args| {
            let x = args.f64();
            let exponent_out = args.u32();
            let mut exponent = 0;
            let fraction = unsafe { host_math::frexp(x, &mut exponent) };
            mem().write_u32(exponent_out, exponent as u32);
            Ret::F64(fraction)
        }),
        "remquo" => handler!(|uc, args| {
            let x = args.f64();
            let y = args.f64();
            let quotient_out = args.u32();
            let mut quotient = 0;
            let result = unsafe { host_math::remquo(x, y, &mut quotient) };
            mem().write_u32(quotient_out, quotient as u32);
            Ret::F64(result)
        }),
        // long is 32 bits on ARM32.
        "lrint" => {
            handler!(|uc, args| Ret::U32(
                unsafe { host_math::lrint(args.f64()) }.clamp(i32::MIN as i64, i32::MAX as i64) as u32
            ))
        }
        "lrintf" => handler!(|uc, args| Ret::U32(
            (args.f32().round_ties_even() as f64).clamp(i32::MIN as f64, i32::MAX as f64) as i32 as u32
        )),
        "llrint" => handler!(|uc, args| Ret::U64(unsafe { host_math::llrint(args.f64()) } as u64)),
        "isnan" | "__isnan" => handler!(|uc, args| Ret::U32(args.f64().is_nan() as u32)),
        "isnanf" | "__isnanf" => handler!(|uc, args| Ret::U32(args.f32().is_nan() as u32)),
        "__isfinitef" | "isfinitef" => handler!(|uc, args| Ret::U32(args.f32().is_finite() as u32)),
        "__isfinite" | "isfinite" => handler!(|uc, args| Ret::U32(args.f64().is_finite() as u32)),
        "__signbit" => handler!(|uc, args| Ret::U32(args.f64().is_sign_negative() as u32)),
        // bionic: FP_INFINITE 1, FP_NAN 2, FP_NORMAL 4, FP_SUBNORMAL 8, FP_ZERO 16.
        "__fpclassifyd" | "__fpclassify" => handler!(|uc, args| {
            use std::num::FpCategory::*;
            Ret::U32(match args.f64().classify() {
                Infinite => 1,
                Nan => 2,
                Normal => 4,
                Subnormal => 8,
                Zero => 16,
            })
        }),
        _ => None,
    }
}
