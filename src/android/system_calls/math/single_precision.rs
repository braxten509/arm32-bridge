//! Single-precision (`float`) `libm` handlers for ARM32 softfp callers.
//!
//! Used by `super::handler`. Uses `super` (`clamp_long`, `double_to_i32_clamped`,
//! `double_to_i64_clamped`, `ilogb`, `write_signgam`, `fenv`) and `crate::engine::runtime`.
//!
//! Under ARM32 Android softfp, `float` arguments arrive in `r0..r3` (4-byte slots) and return
//! in `r0`. Rounding-mode-sensitive calls (`rintf`, `nearbyintf`, `lrintf`, `llrintf`) read the
//! guest CPU's live `FPSCR` rounding mode.
//!
//! Main parts, in order: host `libm` float imports, helper macros, rounding and `nexttowardf`
//! helpers, `handler` dispatch, and unit tests.

use super::{clamp_long, double_to_i32_clamped, double_to_i64_clamped, fenv, ilogb, write_signgam};
use crate::engine::runtime::{mem, ArgSource, GuestCpu, Handler, Ret};
use crate::handler;

#[allow(non_upper_case_globals)]
mod host_float {
    use libc::{c_char, c_long};

    extern "C" {
        pub fn sinf(x: f32) -> f32;
        pub fn cosf(x: f32) -> f32;
        pub fn tanf(x: f32) -> f32;
        pub fn asinf(x: f32) -> f32;
        pub fn acosf(x: f32) -> f32;
        pub fn atanf(x: f32) -> f32;
        pub fn exp2f(x: f32) -> f32;
        pub fn expf(x: f32) -> f32;
        pub fn expm1f(x: f32) -> f32;
        pub fn logf(x: f32) -> f32;
        pub fn log1pf(x: f32) -> f32;
        pub fn logbf(x: f32) -> f32;
        pub fn sqrtf(x: f32) -> f32;
        pub fn floorf(x: f32) -> f32;
        pub fn ceilf(x: f32) -> f32;
        pub fn erff(x: f32) -> f32;
        pub fn erfcf(x: f32) -> f32;
        pub fn lgammaf_r(x: f32, sign: *mut i32) -> f32;
        pub fn tgammaf(x: f32) -> f32;
        pub fn j0f(x: f32) -> f32;
        pub fn j1f(x: f32) -> f32;
        pub fn jnf(order: i32, x: f32) -> f32;
        pub fn y0f(x: f32) -> f32;
        pub fn y1f(x: f32) -> f32;
        pub fn ynf(order: i32, x: f32) -> f32;
        pub fn significandf(x: f32) -> f32;
        pub fn atan2f(y: f32, x: f32) -> f32;
        pub fn powf(x: f32, y: f32) -> f32;
        pub fn fmodf(x: f32, y: f32) -> f32;
        pub fn fdimf(x: f32, y: f32) -> f32;
        pub fn hypotf(x: f32, y: f32) -> f32;
        pub fn remainderf(x: f32, y: f32) -> f32;
        pub fn nextafterf(x: f32, y: f32) -> f32;
        pub fn scalbf(x: f32, exponent: f32) -> f32;
        pub fn scalblnf(x: f32, exponent: c_long) -> f32;
        pub fn modff(x: f32, integer: *mut f32) -> f32;
        pub fn frexpf(x: f32, exponent: *mut i32) -> f32;
        pub fn remquof(x: f32, y: f32, quotient: *mut i32) -> f32;
        pub fn lroundf(x: f32) -> c_long;
        pub fn llroundf(x: f32) -> i64;
        pub fn nanf(tag: *const c_char) -> f32;
    }
}

macro_rules! unary_float {
    ($function:path) => {
        handler!(|uc, args| Ret::F32(unsafe { $function(args.f32()) }))
    };
}

macro_rules! binary_float {
    ($function:path) => {
        handler!(|uc, args| {
            let first = args.f32();
            let second = args.f32();
            Ret::F32(unsafe { $function(first, second) })
        })
    };
}

fn round_float(value: f32, mode: u32) -> f32 {
    match mode {
        1 => value.ceil(),
        2 => value.floor(),
        3 => value.trunc(),
        _ => value.round_ties_even(),
    }
}

fn next_toward_float(value: f32, target: f64) -> f32 {
    if value.is_nan() || target.is_nan() {
        return f32::NAN;
    }
    let widened = value as f64;
    if widened == target {
        return target as f32;
    }
    let direction = if widened < target {
        f32::INFINITY
    } else {
        f32::NEG_INFINITY
    };
    unsafe { host_float::nextafterf(value, direction) }
}

/// Dispatches single-precision `libm` calls from guest code.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "sinf" => unary_float!(host_float::sinf),
        "cosf" => unary_float!(host_float::cosf),
        "tanf" => unary_float!(host_float::tanf),
        "asinf" => unary_float!(host_float::asinf),
        "acosf" => unary_float!(host_float::acosf),
        "atanf" => unary_float!(host_float::atanf),
        "exp2f" => unary_float!(host_float::exp2f),
        "expf" => unary_float!(host_float::expf),
        "expm1f" => unary_float!(host_float::expm1f),
        "logf" => unary_float!(host_float::logf),
        "log1pf" => unary_float!(host_float::log1pf),
        "logbf" => unary_float!(host_float::logbf),
        "sqrtf" => unary_float!(host_float::sqrtf),
        "floorf" => unary_float!(host_float::floorf),
        "ceilf" => unary_float!(host_float::ceilf),
        "erff" => unary_float!(host_float::erff),
        "erfcf" => unary_float!(host_float::erfcf),
        "tgammaf" => unary_float!(host_float::tgammaf),
        "j0f" => unary_float!(host_float::j0f),
        "j1f" => unary_float!(host_float::j1f),
        "y0f" => unary_float!(host_float::y0f),
        "y1f" => unary_float!(host_float::y1f),
        "significandf" => unary_float!(host_float::significandf),
        "atan2f" => binary_float!(host_float::atan2f),
        "powf" => binary_float!(host_float::powf),
        "fmodf" => binary_float!(host_float::fmodf),
        "fdimf" => binary_float!(host_float::fdimf),
        "hypotf" => binary_float!(host_float::hypotf),
        "remainderf" | "dremf" => binary_float!(host_float::remainderf),
        "nextafterf" => binary_float!(host_float::nextafterf),
        "scalbf" => binary_float!(host_float::scalbf),
        "jnf" => handler!(|uc, args| {
            let (order, value) = (args.i32(), args.f32());
            Ret::F32(unsafe { host_float::jnf(order, value) })
        }),
        "ynf" => handler!(|uc, args| {
            let (order, value) = (args.i32(), args.f32());
            Ret::F32(unsafe { host_float::ynf(order, value) })
        }),
        "lgammaf" | "gammaf" => handler!(|uc, args| {
            let mut sign = 0;
            let result = unsafe { host_float::lgammaf_r(args.f32(), &mut sign) };
            write_signgam(sign);
            Ret::F32(result)
        }),
        "lgammaf_r" | "gammaf_r" => handler!(|uc, args| {
            let (value, sign_out) = (args.f32(), args.u32());
            let mut sign = 0;
            let result = unsafe { host_float::lgammaf_r(value, &mut sign) };
            if sign_out != 0 {
                mem().write_u32(sign_out, sign as u32);
            }
            Ret::F32(result)
        }),
        "nexttowardf" => handler!(|uc, args| {
            let (value, target) = (args.f32(), args.f64());
            Ret::F32(next_toward_float(value, target))
        }),
        "acoshf" => handler!(|uc, args| Ret::F32(args.f32().acosh())),
        "asinhf" => handler!(|uc, args| Ret::F32(args.f32().asinh())),
        "atanhf" => handler!(|uc, args| Ret::F32(args.f32().atanh())),
        "cbrtf" => handler!(|uc, args| Ret::F32(args.f32().cbrt())),
        "coshf" => handler!(|uc, args| Ret::F32(args.f32().cosh())),
        "sinhf" => handler!(|uc, args| Ret::F32(args.f32().sinh())),
        "tanhf" => handler!(|uc, args| Ret::F32(args.f32().tanh())),
        "log10f" => handler!(|uc, args| Ret::F32(args.f32().log10())),
        "log2f" => handler!(|uc, args| Ret::F32(args.f32().log2())),
        "roundf" => handler!(|uc, args| Ret::F32(args.f32().round())),
        "truncf" => handler!(|uc, args| Ret::F32(args.f32().trunc())),
        "fabsf" => handler!(|uc, args| Ret::F32(args.f32().abs())),
        "copysignf" => handler!(|uc, args| {
            let (magnitude, sign) = (args.f32(), args.f32());
            Ret::F32(magnitude.copysign(sign))
        }),
        "rintf" => handler!(|uc, args| {
            let value = args.f32();
            let rounded = round_float(value, fenv::rounding_mode(uc.fpscr()));
            if value.is_finite() && rounded != value {
                uc.set_fpscr(uc.fpscr() | fenv::FE_INEXACT);
            }
            Ret::F32(rounded)
        }),
        "nearbyintf" => handler!(|uc, args| {
            let value = args.f32();
            Ret::F32(round_float(value, fenv::rounding_mode(uc.fpscr())))
        }),
        "fmaf" => handler!(|uc, args| {
            let (first, second, third) = (args.f32(), args.f32(), args.f32());
            Ret::F32(first.mul_add(second, third))
        }),
        "fmaxf" => handler!(|uc, args| {
            let (first, second) = (args.f32(), args.f32());
            Ret::F32(first.max(second))
        }),
        "fminf" => handler!(|uc, args| {
            let (first, second) = (args.f32(), args.f32());
            Ret::F32(first.min(second))
        }),
        "ldexpf" | "scalbnf" | "scalblnf" => handler!(|uc, args| {
            let (value, exponent) = (args.f32(), args.i32());
            Ret::F32(unsafe { host_float::scalblnf(value, exponent as libc::c_long) })
        }),
        "ilogbf" => handler!(|uc, args| Ret::U32(ilogb(args.f32() as f64) as u32)),
        "modff" => handler!(|uc, args| {
            let (value, integer_out) = (args.f32(), args.u32());
            let mut integer = 0.0f32;
            let fraction = unsafe { host_float::modff(value, &mut integer) };
            if integer_out != 0 {
                mem().write_u32(integer_out, integer.to_bits());
            }
            Ret::F32(fraction)
        }),
        "frexpf" => handler!(|uc, args| {
            let (value, exponent_out) = (args.f32(), args.u32());
            let mut exponent = 0;
            let fraction = unsafe { host_float::frexpf(value, &mut exponent) };
            if exponent_out != 0 {
                mem().write_u32(exponent_out, exponent as u32);
            }
            Ret::F32(fraction)
        }),
        "remquof" => handler!(|uc, args| {
            let (first, second, quotient_out) = (args.f32(), args.f32(), args.u32());
            let mut quotient = 0;
            let result = unsafe { host_float::remquof(first, second, &mut quotient) };
            if quotient_out != 0 {
                mem().write_u32(quotient_out, quotient as u32);
            }
            Ret::F32(result)
        }),
        "sincosf" => handler!(|uc, args| {
            let (value, sine_out, cosine_out) = (args.f32(), args.u32(), args.u32());
            if sine_out != 0 {
                mem().write_u32(sine_out, value.sin().to_bits());
            }
            if cosine_out != 0 {
                mem().write_u32(cosine_out, value.cos().to_bits());
            }
            Ret::Void
        }),
        "nanf" => handler!(|uc, args| {
            let tag = args.u32();
            let pointer = if tag == 0 {
                c"".as_ptr()
            } else {
                mem().host(tag) as *const libc::c_char
            };
            Ret::F32(unsafe { host_float::nanf(pointer) })
        }),
        "lrintf" => handler!(|uc, args| {
            let rounded = round_float(args.f32(), fenv::rounding_mode(uc.fpscr()));
            Ret::U32(double_to_i32_clamped(rounded as f64))
        }),
        "llrintf" => handler!(|uc, args| {
            let rounded = round_float(args.f32(), fenv::rounding_mode(uc.fpscr()));
            Ret::U64(double_to_i64_clamped(rounded as f64))
        }),
        "lroundf" => handler!(|uc, args| Ret::U32(clamp_long(unsafe { host_float::lroundf(args.f32()) }))),
        "llroundf" => handler!(|uc, args| Ret::U64(unsafe { host_float::llroundf(args.f32()) } as u64)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_toward_float_steps_by_one_ulp() {
        let up = next_toward_float(1.0f32, 2.0f64);
        assert!(up > 1.0f32 && up < 1.000_001);
        let zero = next_toward_float(0.0f32, -0.0f64);
        assert!(zero == 0.0 && zero.is_sign_negative());
    }
}
