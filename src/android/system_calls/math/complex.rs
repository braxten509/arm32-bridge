//! C99 complex floating-point math handlers for 32-bit ARM Android (`libm.so`).
//!
//! Used by `super::handler` (and `super::tests`) for all `float _Complex`, `double _Complex`,
//! and `long double _Complex` functions through Android API 28. Uses `crate::engine::runtime`
//! for ARM32 softfp argument extraction, hidden-pointer (`sret`) returns, and `FPSCR` updates.
//!
//! Under ARM32 Android softfp, `long double` is 64-bit IEEE `double`. Scalar-returning complex
//! functions receive `(real, imaginary)` directly and return a scalar. Complex-returning
//! functions receive a hidden `sret` destination pointer in `r0` followed by the operand(s).
//!
//! Each call forwards to the host C99 `libm` implementation using `#[repr(C)]` two-lane structs,
//! which match the C `_Complex` register ABI on both x86-64 System V and AArch64 AAPCS64. The
//! host floating-point environment is saved and restored around each call while newly raised
//! IEEE exception flags are mirrored into the guest `FPSCR`.
//!
//! Main parts, in order: floating-point exception constants, C-ABI types and host `libm` imports,
//! ARM32 ABI macros, `handler` dispatch, exception-mirroring helper, and private write/test helpers.

use crate::engine::runtime::{mem, ArgSource, GuestCpu, Handler, Ret};
use crate::handler;

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
compile_error!("complex.rs assumes x86-64 SysV or AArch64 AAPCS64 _Complex struct ABI");

const GUEST_INVALID: u32 = 0x01;
const GUEST_DIVIDE_BY_ZERO: u32 = 0x02;
const GUEST_OVERFLOW: u32 = 0x04;
const GUEST_UNDERFLOW: u32 = 0x08;
const GUEST_INEXACT: u32 = 0x10;
#[cfg(target_arch = "aarch64")]
const GUEST_STANDARD_EXCEPTIONS: u32 =
    GUEST_INVALID | GUEST_DIVIDE_BY_ZERO | GUEST_OVERFLOW | GUEST_UNDERFLOW | GUEST_INEXACT;

#[cfg(target_arch = "x86_64")]
const HOST_INVALID: libc::c_int = 0x01;
#[cfg(target_arch = "x86_64")]
const HOST_DIVIDE_BY_ZERO: libc::c_int = 0x04;
#[cfg(target_arch = "x86_64")]
const HOST_OVERFLOW: libc::c_int = 0x08;
#[cfg(target_arch = "x86_64")]
const HOST_UNDERFLOW: libc::c_int = 0x10;
#[cfg(target_arch = "x86_64")]
const HOST_INEXACT: libc::c_int = 0x20;
#[cfg(target_arch = "x86_64")]
const HOST_STANDARD_EXCEPTIONS: libc::c_int =
    HOST_INVALID | HOST_DIVIDE_BY_ZERO | HOST_OVERFLOW | HOST_UNDERFLOW | HOST_INEXACT;

#[cfg(target_arch = "aarch64")]
const HOST_STANDARD_EXCEPTIONS: libc::c_int = GUEST_STANDARD_EXCEPTIONS as libc::c_int;

#[repr(C)]
#[derive(Copy, Clone)]
struct ComplexDouble {
    real: f64,
    imaginary: f64,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct ComplexFloat {
    real: f32,
    imaginary: f32,
}

#[repr(C, align(16))]
struct HostEnvironmentBuffer([u64; 8]);

mod host_complex {
    use super::{ComplexDouble, ComplexFloat, HostEnvironmentBuffer};
    use libc::c_int;

    extern "C" {
        pub fn fegetenv(environment: *mut HostEnvironmentBuffer) -> c_int;
        pub fn fesetenv(environment: *const HostEnvironmentBuffer) -> c_int;
        pub fn feclearexcept(excepts: c_int) -> c_int;
        pub fn fetestexcept(excepts: c_int) -> c_int;

        pub fn cabs(value: ComplexDouble) -> f64;
        pub fn cabsf(value: ComplexFloat) -> f32;
        pub fn carg(value: ComplexDouble) -> f64;
        pub fn cargf(value: ComplexFloat) -> f32;
        pub fn creal(value: ComplexDouble) -> f64;
        pub fn crealf(value: ComplexFloat) -> f32;
        pub fn cimag(value: ComplexDouble) -> f64;
        pub fn cimagf(value: ComplexFloat) -> f32;

        pub fn conj(value: ComplexDouble) -> ComplexDouble;
        pub fn conjf(value: ComplexFloat) -> ComplexFloat;
        pub fn cproj(value: ComplexDouble) -> ComplexDouble;
        pub fn cprojf(value: ComplexFloat) -> ComplexFloat;
        pub fn csqrt(value: ComplexDouble) -> ComplexDouble;
        pub fn csqrtf(value: ComplexFloat) -> ComplexFloat;

        pub fn cexp(value: ComplexDouble) -> ComplexDouble;
        pub fn cexpf(value: ComplexFloat) -> ComplexFloat;
        pub fn clog(value: ComplexDouble) -> ComplexDouble;
        pub fn clogf(value: ComplexFloat) -> ComplexFloat;
        pub fn cpow(base: ComplexDouble, exponent: ComplexDouble) -> ComplexDouble;
        pub fn cpowf(base: ComplexFloat, exponent: ComplexFloat) -> ComplexFloat;

        pub fn csinh(value: ComplexDouble) -> ComplexDouble;
        pub fn csinhf(value: ComplexFloat) -> ComplexFloat;
        pub fn ccosh(value: ComplexDouble) -> ComplexDouble;
        pub fn ccoshf(value: ComplexFloat) -> ComplexFloat;
        pub fn ctanh(value: ComplexDouble) -> ComplexDouble;
        pub fn ctanhf(value: ComplexFloat) -> ComplexFloat;

        pub fn csin(value: ComplexDouble) -> ComplexDouble;
        pub fn csinf(value: ComplexFloat) -> ComplexFloat;
        pub fn ccos(value: ComplexDouble) -> ComplexDouble;
        pub fn ccosf(value: ComplexFloat) -> ComplexFloat;
        pub fn ctan(value: ComplexDouble) -> ComplexDouble;
        pub fn ctanf(value: ComplexFloat) -> ComplexFloat;

        pub fn casinh(value: ComplexDouble) -> ComplexDouble;
        pub fn casinhf(value: ComplexFloat) -> ComplexFloat;
        pub fn cacosh(value: ComplexDouble) -> ComplexDouble;
        pub fn cacoshf(value: ComplexFloat) -> ComplexFloat;
        pub fn catanh(value: ComplexDouble) -> ComplexDouble;
        pub fn catanhf(value: ComplexFloat) -> ComplexFloat;

        pub fn casin(value: ComplexDouble) -> ComplexDouble;
        pub fn casinf(value: ComplexFloat) -> ComplexFloat;
        pub fn cacos(value: ComplexDouble) -> ComplexDouble;
        pub fn cacosf(value: ComplexFloat) -> ComplexFloat;
        pub fn catan(value: ComplexDouble) -> ComplexDouble;
        pub fn catanf(value: ComplexFloat) -> ComplexFloat;
    }
}

macro_rules! scalar_complex_double {
    ($function:path) => {
        handler!(|uc, args| {
            let value = ComplexDouble {
                real: args.f64(),
                imaginary: args.f64(),
            };
            Ret::F64(call_with_guest_exceptions(uc, || unsafe { $function(value) }))
        })
    };
}

macro_rules! scalar_complex_float {
    ($function:path) => {
        handler!(|uc, args| {
            let value = ComplexFloat {
                real: args.f32(),
                imaginary: args.f32(),
            };
            Ret::F32(call_with_guest_exceptions(uc, || unsafe { $function(value) }))
        })
    };
}

macro_rules! unary_complex_double {
    ($function:path) => {
        handler!(|uc, args| {
            let output = args.u32();
            let value = ComplexDouble {
                real: args.f64(),
                imaginary: args.f64(),
            };
            let result = call_with_guest_exceptions(uc, || unsafe { $function(value) });
            write_complex_double(output, result)
        })
    };
}

macro_rules! unary_complex_float {
    ($function:path) => {
        handler!(|uc, args| {
            let output = args.u32();
            let value = ComplexFloat {
                real: args.f32(),
                imaginary: args.f32(),
            };
            let result = call_with_guest_exceptions(uc, || unsafe { $function(value) });
            write_complex_float(output, result)
        })
    };
}

/// Dispatches all C99 complex `libm` calls (`float`, `double`, and `long double` variants).
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- scalar projections ----
        "cabs" | "cabsl" => scalar_complex_double!(host_complex::cabs),
        "cabsf" => scalar_complex_float!(host_complex::cabsf),
        "carg" | "cargl" => scalar_complex_double!(host_complex::carg),
        "cargf" => scalar_complex_float!(host_complex::cargf),
        "creal" | "creall" => scalar_complex_double!(host_complex::creal),
        "crealf" => scalar_complex_float!(host_complex::crealf),
        "cimag" | "cimagl" => scalar_complex_double!(host_complex::cimag),
        "cimagf" => scalar_complex_float!(host_complex::cimagf),

        // ---- basic complex maps ----
        "conj" | "conjl" => unary_complex_double!(host_complex::conj),
        "conjf" => unary_complex_float!(host_complex::conjf),
        "cproj" | "cprojl" => unary_complex_double!(host_complex::cproj),
        "cprojf" => unary_complex_float!(host_complex::cprojf),
        "csqrt" | "csqrtl" => unary_complex_double!(host_complex::csqrt),
        "csqrtf" => unary_complex_float!(host_complex::csqrtf),

        // ---- exponential, logarithm, and power ----
        "cexp" | "cexpl" => unary_complex_double!(host_complex::cexp),
        "cexpf" => unary_complex_float!(host_complex::cexpf),
        "clog" | "clogl" => unary_complex_double!(host_complex::clog),
        "clogf" => unary_complex_float!(host_complex::clogf),
        "cpow" | "cpowl" => handler!(|uc, args| {
            let output = args.u32();
            let base = ComplexDouble {
                real: args.f64(),
                imaginary: args.f64(),
            };
            let exponent = ComplexDouble {
                real: args.f64(),
                imaginary: args.f64(),
            };
            let result = call_with_guest_exceptions(uc, || unsafe { host_complex::cpow(base, exponent) });
            write_complex_double(output, result)
        }),
        "cpowf" => handler!(|uc, args| {
            let output = args.u32();
            let base = ComplexFloat {
                real: args.f32(),
                imaginary: args.f32(),
            };
            let exponent = ComplexFloat {
                real: args.f32(),
                imaginary: args.f32(),
            };
            let result = call_with_guest_exceptions(uc, || unsafe { host_complex::cpowf(base, exponent) });
            write_complex_float(output, result)
        }),

        // ---- hyperbolic and circular functions ----
        "csinh" | "csinhl" => unary_complex_double!(host_complex::csinh),
        "csinhf" => unary_complex_float!(host_complex::csinhf),
        "ccosh" | "ccoshl" => unary_complex_double!(host_complex::ccosh),
        "ccoshf" => unary_complex_float!(host_complex::ccoshf),
        "ctanh" | "ctanhl" => unary_complex_double!(host_complex::ctanh),
        "ctanhf" => unary_complex_float!(host_complex::ctanhf),
        "csin" | "csinl" => unary_complex_double!(host_complex::csin),
        "csinf" => unary_complex_float!(host_complex::csinf),
        "ccos" | "ccosl" => unary_complex_double!(host_complex::ccos),
        "ccosf" => unary_complex_float!(host_complex::ccosf),
        "ctan" | "ctanl" => unary_complex_double!(host_complex::ctan),
        "ctanf" => unary_complex_float!(host_complex::ctanf),

        // ---- inverse hyperbolic and circular functions ----
        "casinh" | "casinhl" => unary_complex_double!(host_complex::casinh),
        "casinhf" => unary_complex_float!(host_complex::casinhf),
        "cacosh" | "cacoshl" => unary_complex_double!(host_complex::cacosh),
        "cacoshf" => unary_complex_float!(host_complex::cacoshf),
        "catanh" | "catanhl" => unary_complex_double!(host_complex::catanh),
        "catanhf" => unary_complex_float!(host_complex::catanhf),
        "casin" | "casinl" => unary_complex_double!(host_complex::casin),
        "casinf" => unary_complex_float!(host_complex::casinf),
        "cacos" | "cacosl" => unary_complex_double!(host_complex::cacos),
        "cacosf" => unary_complex_float!(host_complex::cacosf),
        "catan" | "catanl" => unary_complex_double!(host_complex::catan),
        "catanf" => unary_complex_float!(host_complex::catanf),
        _ => None,
    }
}

/// Runs a host `libm` call while preserving the host thread's FP environment and mirroring newly
/// raised IEEE exception flags into the guest CPU's `FPSCR`.
pub(super) fn call_with_guest_exceptions<Output>(uc: &mut dyn GuestCpu, invoke: impl FnOnce() -> Output) -> Output {
    let mut saved_environment = HostEnvironmentBuffer([0; 8]);
    unsafe {
        host_complex::fegetenv(&mut saved_environment);
        host_complex::feclearexcept(HOST_STANDARD_EXCEPTIONS);
    }
    let result = invoke();
    let raised = unsafe { host_complex::fetestexcept(HOST_STANDARD_EXCEPTIONS) };
    unsafe {
        host_complex::fesetenv(&saved_environment);
    }
    let guest_bits = host_exceptions_to_arm32(raised);
    if guest_bits != 0 {
        uc.set_fpscr(uc.fpscr() | guest_bits);
    }
    result
}

#[cfg(target_arch = "x86_64")]
fn host_exceptions_to_arm32(host_flags: libc::c_int) -> u32 {
    let mut guest_flags = 0u32;
    if host_flags & HOST_INVALID != 0 {
        guest_flags |= GUEST_INVALID;
    }
    if host_flags & HOST_DIVIDE_BY_ZERO != 0 {
        guest_flags |= GUEST_DIVIDE_BY_ZERO;
    }
    if host_flags & HOST_OVERFLOW != 0 {
        guest_flags |= GUEST_OVERFLOW;
    }
    if host_flags & HOST_UNDERFLOW != 0 {
        guest_flags |= GUEST_UNDERFLOW;
    }
    if host_flags & HOST_INEXACT != 0 {
        guest_flags |= GUEST_INEXACT;
    }
    guest_flags
}

#[cfg(target_arch = "aarch64")]
fn host_exceptions_to_arm32(host_flags: libc::c_int) -> u32 {
    (host_flags as u32) & GUEST_STANDARD_EXCEPTIONS
}

fn write_complex_double(output: u32, value: ComplexDouble) -> Ret {
    if output != 0 {
        let memory = mem();
        memory.write_u64(output, value.real.to_bits());
        memory.write_u64(output + 8, value.imaginary.to_bits());
    }
    Ret::U32(output)
}

fn write_complex_float(output: u32, value: ComplexFloat) -> Ret {
    if output != 0 {
        let memory = mem();
        memory.write_u32(output, value.real.to_bits());
        memory.write_u32(output + 4, value.imaginary.to_bits());
    }
    Ret::U32(output)
}

#[cfg(test)]
pub(super) fn cproj_double(real: f64, imaginary: f64) -> (f64, f64) {
    let result = unsafe { host_complex::cproj(ComplexDouble { real, imaginary }) };
    (result.real, result.imaginary)
}

#[cfg(test)]
pub(super) fn csqrt_double(real: f64, imaginary: f64) -> (f64, f64) {
    let result = unsafe { host_complex::csqrt(ComplexDouble { real, imaginary }) };
    (result.real, result.imaginary)
}
