//! `libm` floating-point math and classification handlers for ARM32 softfp callers.
//!
//! Used by `super::handler_for` and `ios/src/guest32/`. Uses `crate::engine::runtime`, `fenv`,
//! `single_precision`, and host `libm` C functions alongside Rust standard library math methods.
//!
//! Under ARM32 Android softfp, `long double` is 64-bit IEEE `double`, a `double` arrives in a
//! register pair (or 8-aligned stack slot) and returns in `r0:r1`, and a `float` arrives and
//! returns in `r0`. Complex 16-byte returns (`cprojl`, `csqrtl`) use the hidden `r0` pointer.
//!
//! Main parts, in order: submodules (`fenv`, `single_precision`), host `libm` double imports,
//! helper macros, shared helpers (`ilogb`, rounding, `cproj_double`, `csqrt_double`,
//! `write_signgam`), `handler` dispatch, and unit tests.

mod fenv;
mod single_precision;

use crate::engine::runtime::{mem, ArgSource, GuestCpu, Handler, Ret};
use crate::handler;

#[allow(non_upper_case_globals)]
mod host_math {
    use libc::{c_char, c_long};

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
        pub fn erf(x: f64) -> f64;
        pub fn erfc(x: f64) -> f64;
        pub fn lgamma_r(x: f64, sign: *mut i32) -> f64;
        pub fn tgamma(x: f64) -> f64;
        pub fn j0(x: f64) -> f64;
        pub fn j1(x: f64) -> f64;
        pub fn jn(order: i32, x: f64) -> f64;
        pub fn y0(x: f64) -> f64;
        pub fn y1(x: f64) -> f64;
        pub fn yn(order: i32, x: f64) -> f64;
        pub fn significand(x: f64) -> f64;
        pub fn atan2(y: f64, x: f64) -> f64;
        pub fn pow(x: f64, y: f64) -> f64;
        pub fn fmod(x: f64, y: f64) -> f64;
        pub fn fdim(x: f64, y: f64) -> f64;
        pub fn hypot(x: f64, y: f64) -> f64;
        pub fn remainder(x: f64, y: f64) -> f64;
        pub fn nextafter(x: f64, y: f64) -> f64;
        pub fn scalb(x: f64, exponent: f64) -> f64;
        pub fn remquo(x: f64, y: f64, quotient: *mut i32) -> f64;
        pub fn modf(x: f64, integer: *mut f64) -> f64;
        pub fn frexp(x: f64, exponent: *mut i32) -> f64;
        pub fn scalbn(x: f64, exponent: i32) -> f64;
        pub fn lround(x: f64) -> c_long;
        pub fn llround(x: f64) -> i64;
        pub fn nan(tag: *const c_char) -> f64;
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
            let first = args.f64();
            let second = args.f64();
            Ret::F64(unsafe { $function(first, second) })
        })
    };
}

/// Binary exponent matching bionic's `FP_ILOGB0` (`-INT_MAX`) and `FP_ILOGBNAN` (`INT_MAX`).
pub(super) fn ilogb(value: f64) -> i32 {
    if value == 0.0 {
        return -i32::MAX;
    }
    if value.is_nan() || value.is_infinite() {
        return i32::MAX;
    }
    let bits = value.abs().to_bits();
    let biased = ((bits >> 52) & 0x7FF) as i32;
    if biased != 0 {
        biased - 1023
    } else {
        let shift = bits.leading_zeros() as i32 - 11;
        -1022 - shift
    }
}

/// Rounds `value` according to an ARM32 `FPSCR` rounding mode (`0..=3`).
fn round_double(value: f64, mode: u32) -> f64 {
    match mode {
        1 => value.ceil(),
        2 => value.floor(),
        3 => value.trunc(),
        _ => value.round_ties_even(),
    }
}

pub(super) fn double_to_i32_clamped(value: f64) -> u32 {
    if value.is_nan() {
        return 0;
    }
    value.clamp(i32::MIN as f64, i32::MAX as f64) as i32 as u32
}

pub(super) fn double_to_i64_clamped(value: f64) -> u64 {
    if value.is_nan() {
        return 0;
    }
    if value >= i64::MAX as f64 {
        return i64::MAX as u64;
    }
    if value <= i64::MIN as f64 {
        return i64::MIN as u64;
    }
    (value as i64) as u64
}

/// Bionic `FP_*` category codes: INFINITE=1, NAN=2, NORMAL=4, SUBNORMAL=8, ZERO=16.
fn classify_category(category: std::num::FpCategory) -> u32 {
    use std::num::FpCategory::*;
    match category {
        Infinite => 1,
        Nan => 2,
        Normal => 4,
        Subnormal => 8,
        Zero => 16,
    }
}

pub(super) fn clamp_long(value: libc::c_long) -> u32 {
    value.clamp(i32::MIN as libc::c_long, i32::MAX as libc::c_long) as i32 as u32
}

pub(super) fn write_signgam(sign: i32) {
    let address = super::data_import("signgam");
    mem().write_u32(address, sign as u32);
}

/// C99 `cproj` on 64-bit `long double complex`.
fn cproj_double(real: f64, imaginary: f64) -> (f64, f64) {
    if real.is_infinite() || imaginary.is_infinite() {
        (f64::INFINITY, 0.0f64.copysign(imaginary))
    } else {
        (real, imaginary)
    }
}

/// C99 Annex G.6.4.2 principal square root on 64-bit `long double complex`.
fn csqrt_double(real: f64, imaginary: f64) -> (f64, f64) {
    if imaginary.is_infinite() {
        return (f64::INFINITY, imaginary);
    }
    if real.is_nan() {
        return (f64::NAN, f64::NAN);
    }
    if imaginary.is_nan() {
        if real.is_infinite() {
            return if real > 0.0 {
                (f64::INFINITY, f64::NAN)
            } else {
                (f64::NAN, f64::INFINITY)
            };
        }
        return (f64::NAN, f64::NAN);
    }
    if real.is_infinite() {
        return if real > 0.0 {
            (f64::INFINITY, 0.0f64.copysign(imaginary))
        } else {
            (0.0, f64::INFINITY.copysign(imaginary))
        };
    }
    if real == 0.0 && imaginary == 0.0 {
        return (0.0, 0.0f64.copysign(imaginary));
    }
    let abs_real = real.abs();
    let abs_imaginary = imaginary.abs();
    let max_part = abs_real.max(abs_imaginary);
    let (scale_in, scale_out) = if max_part >= 1e150 {
        (0.25, 2.0)
    } else if max_part < 1e-150 {
        (18_014_398_509_481_984.0, 1.0 / 134_217_728.0)
    } else {
        (1.0, 1.0)
    };
    let scaled_real = abs_real * scale_in;
    let scaled_imaginary = abs_imaginary * scale_in;
    let half_radius = (scaled_real * 0.5).hypot(scaled_imaginary * 0.5);
    let large = (scaled_real * 0.5 + half_radius).sqrt();
    let small = if large == 0.0 {
        0.0
    } else {
        (scaled_imaginary * 0.5) / large
    };
    let (out_large, out_small) = (large * scale_out, small * scale_out);
    if real >= 0.0 {
        (out_large, out_small.copysign(imaginary))
    } else {
        (out_small, out_large.copysign(imaginary))
    }
}

/// Dispatches `libm` math, complex, `<fenv.h>`, and FP-classification calls from guest code.
pub fn handler(name: &str) -> Option<Handler> {
    if let Some(found) = fenv::handler(name).or_else(|| single_precision::handler(name)) {
        return Some(found);
    }
    match name {
        "sin" | "sinl" => unary_double!(host_math::sin),
        "cos" | "cosl" => unary_double!(host_math::cos),
        "tan" | "tanl" => unary_double!(host_math::tan),
        "asin" | "asinl" => unary_double!(host_math::asin),
        "acos" | "acosl" => unary_double!(host_math::acos),
        "atan" | "atanl" => unary_double!(host_math::atan),
        "sinh" | "sinhl" => unary_double!(host_math::sinh),
        "cosh" | "coshl" => unary_double!(host_math::cosh),
        "tanh" | "tanhl" => unary_double!(host_math::tanh),
        "asinh" | "asinhl" => unary_double!(host_math::asinh),
        "acosh" | "acoshl" => unary_double!(host_math::acosh),
        "atanh" | "atanhl" => unary_double!(host_math::atanh),
        "exp" | "expl" => unary_double!(host_math::exp),
        "exp2" | "exp2l" => unary_double!(host_math::exp2),
        "expm1" | "expm1l" => unary_double!(host_math::expm1),
        "log" | "logl" => unary_double!(host_math::log),
        "log10" | "log10l" => unary_double!(host_math::log10),
        "log1p" | "log1pl" => unary_double!(host_math::log1p),
        "logb" | "logbl" => unary_double!(host_math::logb),
        "cbrt" | "cbrtl" => unary_double!(host_math::cbrt),
        "ceil" | "ceill" => unary_double!(host_math::ceil),
        "floor" | "floorl" => unary_double!(host_math::floor),
        "sqrt" | "sqrtl" => unary_double!(host_math::sqrt),
        "rint" | "rintl" => handler!(|uc, args| {
            let value = args.f64();
            let rounded = round_double(value, fenv::rounding_mode(uc.fpscr()));
            if value.is_finite() && rounded != value {
                uc.set_fpscr(uc.fpscr() | fenv::FE_INEXACT);
            }
            Ret::F64(rounded)
        }),
        "nearbyint" | "nearbyintl" => handler!(|uc, args| {
            let value = args.f64();
            Ret::F64(round_double(value, fenv::rounding_mode(uc.fpscr())))
        }),
        "erf" | "erfl" => unary_double!(host_math::erf),
        "erfc" | "erfcl" => unary_double!(host_math::erfc),
        "tgamma" | "tgammal" => unary_double!(host_math::tgamma),
        "j0" => unary_double!(host_math::j0),
        "j1" => unary_double!(host_math::j1),
        "y0" => unary_double!(host_math::y0),
        "y1" => unary_double!(host_math::y1),
        "significand" | "significandl" => unary_double!(host_math::significand),
        "atan2" | "atan2l" => binary_double!(host_math::atan2),
        "pow" | "powl" => binary_double!(host_math::pow),
        "fmod" | "fmodl" => binary_double!(host_math::fmod),
        "fdim" | "fdiml" => binary_double!(host_math::fdim),
        "hypot" | "hypotl" | "cabsl" => binary_double!(host_math::hypot),
        "remainder" | "remainderl" | "drem" => binary_double!(host_math::remainder),
        "nextafter" | "nextafterl" | "nexttoward" | "nexttowardl" => binary_double!(host_math::nextafter),
        "scalb" => binary_double!(host_math::scalb),
        "jn" => handler!(|uc, args| {
            let (order, value) = (args.i32(), args.f64());
            Ret::F64(unsafe { host_math::jn(order, value) })
        }),
        "yn" => handler!(|uc, args| {
            let (order, value) = (args.i32(), args.f64());
            Ret::F64(unsafe { host_math::yn(order, value) })
        }),
        "lgamma" | "lgammal" | "gamma" => handler!(|uc, args| {
            let mut sign = 0;
            let result = unsafe { host_math::lgamma_r(args.f64(), &mut sign) };
            write_signgam(sign);
            Ret::F64(result)
        }),
        "lgamma_r" | "gamma_r" => handler!(|uc, args| {
            let (value, sign_out) = (args.f64(), args.u32());
            let mut sign = 0;
            let result = unsafe { host_math::lgamma_r(value, &mut sign) };
            if sign_out != 0 {
                mem().write_u32(sign_out, sign as u32);
            }
            Ret::F64(result)
        }),
        "log2" | "log2l" => handler!(|uc, args| Ret::F64(args.f64().log2())),
        "round" | "roundl" => handler!(|uc, args| Ret::F64(args.f64().round())),
        "trunc" | "truncl" => handler!(|uc, args| Ret::F64(args.f64().trunc())),
        "fabs" | "fabsl" => handler!(|uc, args| Ret::F64(args.f64().abs())),
        "copysign" | "copysignl" => handler!(|uc, args| {
            let (magnitude, sign) = (args.f64(), args.f64());
            Ret::F64(magnitude.copysign(sign))
        }),
        "fma" | "fmal" => handler!(|uc, args| {
            let (first, second, third) = (args.f64(), args.f64(), args.f64());
            Ret::F64(first.mul_add(second, third))
        }),
        "fmax" | "fmaxl" => handler!(|uc, args| {
            let (first, second) = (args.f64(), args.f64());
            Ret::F64(first.max(second))
        }),
        "fmin" | "fminl" => handler!(|uc, args| {
            let (first, second) = (args.f64(), args.f64());
            Ret::F64(first.min(second))
        }),
        "ldexp" | "ldexpl" | "scalbn" | "scalbnl" | "scalbln" | "scalblnl" => handler!(|uc, args| {
            let (value, exponent) = (args.f64(), args.i32());
            Ret::F64(unsafe { host_math::scalbn(value, exponent) })
        }),
        "ilogb" | "ilogbl" => handler!(|uc, args| Ret::U32(ilogb(args.f64()) as u32)),
        "modf" | "modfl" => handler!(|uc, args| {
            let (value, integer_out) = (args.f64(), args.u32());
            let mut integer = 0.0;
            let fraction = unsafe { host_math::modf(value, &mut integer) };
            if integer_out != 0 {
                mem().write_u64(integer_out, integer.to_bits());
            }
            Ret::F64(fraction)
        }),
        "frexp" | "frexpl" => handler!(|uc, args| {
            let (value, exponent_out) = (args.f64(), args.u32());
            let mut exponent = 0;
            let fraction = unsafe { host_math::frexp(value, &mut exponent) };
            if exponent_out != 0 {
                mem().write_u32(exponent_out, exponent as u32);
            }
            Ret::F64(fraction)
        }),
        "remquo" | "remquol" => handler!(|uc, args| {
            let (first, second, quotient_out) = (args.f64(), args.f64(), args.u32());
            let mut quotient = 0;
            let result = unsafe { host_math::remquo(first, second, &mut quotient) };
            if quotient_out != 0 {
                mem().write_u32(quotient_out, quotient as u32);
            }
            Ret::F64(result)
        }),
        "sincos" | "sincosl" => handler!(|uc, args| {
            let (value, sine_out, cosine_out) = (args.f64(), args.u32(), args.u32());
            if sine_out != 0 {
                mem().write_u64(sine_out, value.sin().to_bits());
            }
            if cosine_out != 0 {
                mem().write_u64(cosine_out, value.cos().to_bits());
            }
            Ret::Void
        }),
        "nan" | "nanl" => handler!(|uc, args| {
            let tag = args.u32();
            let pointer = if tag == 0 {
                c"".as_ptr()
            } else {
                mem().host(tag) as *const libc::c_char
            };
            Ret::F64(unsafe { host_math::nan(pointer) })
        }),
        // Complex `long double` returns use ARM32's hidden `r0` result pointer (`sret`).
        "cprojl" => handler!(|uc, args| {
            let (out, real, imaginary) = (args.u32(), args.f64(), args.f64());
            let (out_real, out_imaginary) = cproj_double(real, imaginary);
            mem().write_u64(out, out_real.to_bits());
            mem().write_u64(out + 8, out_imaginary.to_bits());
            Ret::U32(out)
        }),
        "csqrtl" => handler!(|uc, args| {
            let (out, real, imaginary) = (args.u32(), args.f64(), args.f64());
            let (out_real, out_imaginary) = csqrt_double(real, imaginary);
            mem().write_u64(out, out_real.to_bits());
            mem().write_u64(out + 8, out_imaginary.to_bits());
            Ret::U32(out)
        }),
        // `long` is 32 bits on ARM32; `lrint*`/`llrint*` honor the guest's `FPSCR` rounding mode.
        "lrint" | "lrintl" => handler!(|uc, args| {
            let rounded = round_double(args.f64(), fenv::rounding_mode(uc.fpscr()));
            Ret::U32(double_to_i32_clamped(rounded))
        }),
        "llrint" | "llrintl" => handler!(|uc, args| {
            let rounded = round_double(args.f64(), fenv::rounding_mode(uc.fpscr()));
            Ret::U64(double_to_i64_clamped(rounded))
        }),
        "lround" | "lroundl" => handler!(|uc, args| Ret::U32(clamp_long(unsafe { host_math::lround(args.f64()) }))),
        "llround" | "llroundl" => handler!(|uc, args| Ret::U64(unsafe { host_math::llround(args.f64()) } as u64)),
        // Floating-point classification helpers (shared by `libm` and `libc`).
        "isnan" | "__isnan" | "isnanl" | "__isnanl" => handler!(|uc, args| Ret::U32(args.f64().is_nan() as u32)),
        "isnanf" | "__isnanf" => handler!(|uc, args| Ret::U32(args.f32().is_nan() as u32)),
        "isfinite" | "__isfinite" | "isfinitel" | "__isfinitel" | "finite" => {
            handler!(|uc, args| Ret::U32(args.f64().is_finite() as u32))
        }
        "isfinitef" | "__isfinitef" | "finitef" => handler!(|uc, args| Ret::U32(args.f32().is_finite() as u32)),
        "isinf" | "__isinf" | "isinfl" | "__isinfl" => handler!(|uc, args| Ret::U32(args.f64().is_infinite() as u32)),
        "isinff" | "__isinff" => handler!(|uc, args| Ret::U32(args.f32().is_infinite() as u32)),
        "isnormal" | "__isnormal" | "isnormall" | "__isnormall" => {
            handler!(|uc, args| Ret::U32(args.f64().is_normal() as u32))
        }
        "isnormalf" | "__isnormalf" => handler!(|uc, args| Ret::U32(args.f32().is_normal() as u32)),
        "__signbit" | "__signbitl" => handler!(|uc, args| Ret::U32(args.f64().is_sign_negative() as u32)),
        "__signbitf" => handler!(|uc, args| Ret::U32(args.f32().is_sign_negative() as u32)),
        "__fpclassifyd" | "__fpclassify" | "__fpclassifyl" => {
            handler!(|uc, args| Ret::U32(classify_category(args.f64().classify())))
        }
        "__fpclassifyf" => handler!(|uc, args| Ret::U32(classify_category(args.f32().classify()))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complex_projection_and_square_root_match_standard() {
        assert_eq!(cproj_double(3.0, -4.0), (3.0, -4.0));
        let (real, imaginary) = cproj_double(f64::NEG_INFINITY, -0.0);
        assert_eq!(real, f64::INFINITY);
        assert!(imaginary == 0.0 && imaginary.is_sign_negative());

        let (root_real, root_imaginary) = csqrt_double(3.0, 4.0);
        assert!((root_real - 2.0).abs() < 1e-12);
        assert!((root_imaginary - 1.0).abs() < 1e-12);

        let (neg_real, neg_imaginary) = csqrt_double(-1.0, -0.0);
        assert_eq!(neg_real, 0.0);
        assert_eq!(neg_imaginary, -1.0);

        let (huge_real, huge_imaginary) = csqrt_double(1e308, 1e308);
        assert!(huge_real.is_finite() && huge_imaginary.is_finite() && huge_real > 1e153);

        let (tiny_real, tiny_imaginary) = csqrt_double(f64::from_bits(1), 0.0);
        assert!(tiny_real > 0.0 && tiny_real.is_finite() && tiny_imaginary == 0.0);
    }

    #[test]
    fn ilogb_matches_bionic_and_exact_ieee_boundaries() {
        assert_eq!(ilogb(0.0), -i32::MAX);
        assert_eq!(ilogb(f64::NAN), i32::MAX);
        assert_eq!(ilogb(f64::INFINITY), i32::MAX);
        assert_eq!(ilogb(f64::from_bits(16.0f64.to_bits() - 1)), 3);
        assert_eq!(ilogb(16.0), 4);
        assert_eq!(ilogb(f64::from_bits(1u64 << 51)), -1023);
        assert_eq!(ilogb(f64::from_bits(1)), -1074);
    }

    #[test]
    fn round_double_honors_all_arm32_rounding_modes() {
        assert_eq!(round_double(2.5, 0), 2.0);
        assert_eq!(round_double(2.1, 1), 3.0);
        assert_eq!(round_double(-2.1, 2), -3.0);
        assert_eq!(round_double(-2.9, 3), -2.0);
    }
}
