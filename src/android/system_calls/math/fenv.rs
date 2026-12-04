//! ARM32 floating-point environment (`<fenv.h>`) handlers for `libm`.
//!
//! Used by `super::handler` to dispatch the 14 `fe*` functions and query the active guest
//! rounding mode. Uses `crate::engine::runtime` (`GuestCpu::fpscr` / `set_fpscr`) to read and
//! update the guest CPU's live `FPSCR` directly.
//!
//! On 32-bit ARM (`bits/fenv_arm.h`), both `fenv_t` and `fexcept_t` are 32-bit `FPSCR` bitmasks
//! and hardware FP exception trapping is unsupported (matching bionic's `feenableexcept`).
//! Condition flags in `FPSCR[31:28]` are preserved across environment writes.
//!
//! Main parts, in order: ARM32 `FPSCR` constants, pure bit-manipulation helpers, `handler`
//! dispatch, and unit tests.

use crate::engine::runtime::{mem, ArgSource, GuestCpu, Handler, Ret};
use crate::handler;

pub(super) const FE_INEXACT: u32 = 0x10;
const EXCEPTIONS_MASK: u32 = 0x0000_009F;
const CONDITION_FLAGS_MASK: u32 = 0xF000_0000;
const ROUNDING_SHIFT: u32 = 22;
const ROUNDING_MASK: u32 = 0x3 << ROUNDING_SHIFT;
const DEFAULT_ENVIRONMENT: u32 = 0;

/// Extracts the ARM32 rounding mode (`0=nearest, 1=+inf, 2=-inf, 3=zero`) from `fpscr`.
pub(super) fn rounding_mode(fpscr: u32) -> u32 {
    (fpscr >> ROUNDING_SHIFT) & 0x3
}

fn with_rounding_mode(fpscr: u32, mode: u32) -> Option<u32> {
    if mode > 3 {
        return None;
    }
    Some((fpscr & !ROUNDING_MASK) | (mode << ROUNDING_SHIFT))
}

fn with_environment(current: u32, saved: u32) -> u32 {
    (current & CONDITION_FLAGS_MASK) | (saved & !CONDITION_FLAGS_MASK)
}

/// Dispatches ARM32 `<fenv.h>` calls against the guest CPU's live `FPSCR`.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "feclearexcept" => handler!(|uc, args| {
            let mask = args.u32() & EXCEPTIONS_MASK;
            uc.set_fpscr(uc.fpscr() & !mask);
            Ret::U32(0)
        }),
        "feraiseexcept" => handler!(|uc, args| {
            let mask = args.u32() & EXCEPTIONS_MASK;
            uc.set_fpscr(uc.fpscr() | mask);
            Ret::U32(0)
        }),
        "fetestexcept" => handler!(|uc, args| {
            let mask = args.u32() & EXCEPTIONS_MASK;
            Ret::U32(uc.fpscr() & mask)
        }),
        "fegetexceptflag" => handler!(|uc, args| {
            let (flags_out, mask) = (args.u32(), args.u32() & EXCEPTIONS_MASK);
            if flags_out != 0 {
                mem().write_u32(flags_out, uc.fpscr() & mask);
            }
            Ret::U32(0)
        }),
        "fesetexceptflag" => handler!(|uc, args| {
            let (flags_in, mask) = (args.u32(), args.u32() & EXCEPTIONS_MASK);
            let saved = if flags_in != 0 { mem().read_u32(flags_in) } else { 0 };
            let updated = (uc.fpscr() & !mask) | (saved & mask);
            uc.set_fpscr(updated);
            Ret::U32(0)
        }),
        "fegetround" => handler!(|uc, args| Ret::U32(rounding_mode(uc.fpscr()))),
        "fesetround" => handler!(|uc, args| {
            let Some(updated) = with_rounding_mode(uc.fpscr(), args.u32()) else {
                return Ret::U32((-1i32) as u32);
            };
            uc.set_fpscr(updated);
            Ret::U32(0)
        }),
        "fegetenv" => handler!(|uc, args| {
            let out = args.u32();
            if out != 0 {
                mem().write_u32(out, uc.fpscr());
            }
            Ret::U32(0)
        }),
        "fesetenv" => handler!(|uc, args| {
            let input = args.u32();
            let saved = if input == 0 {
                DEFAULT_ENVIRONMENT
            } else {
                mem().read_u32(input)
            };
            uc.set_fpscr(with_environment(uc.fpscr(), saved));
            Ret::U32(0)
        }),
        "feholdexcept" => handler!(|uc, args| {
            let out = args.u32();
            let current = uc.fpscr();
            if out != 0 {
                mem().write_u32(out, current);
            }
            uc.set_fpscr(current & !EXCEPTIONS_MASK);
            Ret::U32(0)
        }),
        "feupdateenv" => handler!(|uc, args| {
            let input = args.u32();
            let current = uc.fpscr();
            let raised = current & EXCEPTIONS_MASK;
            let saved = if input == 0 {
                DEFAULT_ENVIRONMENT
            } else {
                mem().read_u32(input)
            };
            uc.set_fpscr(with_environment(current, saved) | raised);
            Ret::U32(0)
        }),
        // ARMv7/bionic has no hardware FP trap enables; enabling any bit reports failure (-1).
        "feenableexcept" => handler!(|uc, args| {
            let requested = args.u32() & EXCEPTIONS_MASK;
            Ret::U32(if requested == 0 { 0 } else { (-1i32) as u32 })
        }),
        "fedisableexcept" | "fegetexcept" => handler!(|uc, args| Ret::U32(0)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fpscr_rounding_and_environment_preserve_condition_flags() {
        let initial = 0xA000_0000;
        let updated = with_rounding_mode(initial, 3).unwrap();
        assert_eq!(rounding_mode(updated), 3);
        assert_eq!(updated & CONDITION_FLAGS_MASK, initial);
        assert!(with_rounding_mode(initial, 4).is_none());

        let restored = with_environment(0x6000_0015, 0x00C0_0002);
        assert_eq!(restored, 0x60C0_0002);
    }
}
