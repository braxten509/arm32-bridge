//! Darwin math helpers, compiler-rt arithmetic, PRNGs, one-shot digests, and `__maskrune`.
//!
//! Used by `super::register` and tested by `crate::iphone_32bit::darwin_abi_tests`. Uses
//! `arm32_bridge::engine::runtime`, `crate::apple::core_data::crypto`, and `super::data::rune_type`.
//!
//! Main parts, in order: Park-Miller PRNG constants and state, `register` (trig/rounding,
//! compiler-rt division/float conversions, random generators, `CC_MD5`/`CC_SHA1`, `__maskrune`),
//! and the Park-Miller step helper.

use std::sync::Mutex;

use arm32_bridge::engine::runtime::{mem, ArgSource, Ret};
use arm32_bridge::handler;

use super::super::function;
use super::data::rune_type;
use crate::apple::core_data::crypto;
use crate::apple_system::libc::random_numbers;

const PARK_MILLER_ZERO_SEED: i64 = 123_459_876;
const PARK_MILLER_QUOTIENT: i64 = 127_773;
const PARK_MILLER_MULTIPLIER: i64 = 16_807;
const PARK_MILLER_REMAINDER: i64 = 2_836;
const PARK_MILLER_MODULUS: i64 = 0x7FFF_FFFF;
const RAND_MODULUS: u32 = 0x8000_0000;

/// Darwin's `rand()` state (Park-Miller minimal standard generator from Libc `rand.c`, seed 1).
static RAND_STATE: Mutex<u32> = Mutex::new(1);

/// Registers Darwin trig/rounding helpers, compiler-rt ops, PRNGs, `CC_MD5`/`CC_SHA1`, and `__maskrune`.
pub(super) fn register() {
    function("__fpclassify", |_engine, arguments| {
        use std::num::FpCategory;
        let category = match arguments.f64().classify() {
            FpCategory::Nan => 1,
            FpCategory::Infinite => 2,
            FpCategory::Zero => 3,
            FpCategory::Normal => 4,
            FpCategory::Subnormal => 5,
        };
        Ret::U32(category)
    });
    // struct { double sin, cos } __sincos_stret(double): returned through r0.
    function(
        "__sincos_stret",
        handler!(|uc, args| {
            let (out, value) = (args.u32(), args.f64());
            mem().write_u64(out, value.sin().to_bits());
            mem().write_u64(out + 8, value.cos().to_bits());
            Ret::Void
        })
        .unwrap(),
    );
    function(
        "__sincosf_stret",
        handler!(|uc, args| {
            let (out, value) = (args.u32(), args.f32());
            mem().write_u32(out, value.sin().to_bits());
            mem().write_u32(out + 4, value.cos().to_bits());
            Ret::Void
        })
        .unwrap(),
    );
    function(
        "__tanpi",
        handler!(|uc, args| Ret::F64((args.f64() * std::f64::consts::PI).tan())).unwrap(),
    );
    // Apple's 10 to the power x (math.h `__exp10`, `__exp10f`).
    function(
        "__exp10",
        handler!(|uc, args| Ret::F64(10f64.powf(args.f64()))).unwrap(),
    );
    function(
        "__exp10f",
        handler!(|uc, args| Ret::F32(10f32.powf(args.f32()))).unwrap(),
    );
    // Halfway cases away from zero, matching Rust's round.
    function(
        "lround",
        handler!(|uc, args| Ret::U32(args.f64().round() as i32 as u32)).unwrap(),
    );
    function(
        "lroundf",
        handler!(|uc, args| Ret::U32(args.f32().round() as i32 as u32)).unwrap(),
    );
    // Compiler helpers (compiler-rt names; division by zero yields 0).
    function(
        "__divsi3",
        handler!(|uc, args| {
            let (numerator, denominator) = (args.i32(), args.i32());
            let quotient = numerator.checked_div(denominator).unwrap_or(if denominator == 0 {
                0
            } else {
                numerator.wrapping_div(denominator)
            });
            Ret::U32(quotient as u32)
        })
        .unwrap(),
    );
    function(
        "__udivsi3",
        handler!(|uc, args| {
            let (numerator, denominator) = (args.u32(), args.u32());
            Ret::U32(numerator.checked_div(denominator).unwrap_or(0))
        })
        .unwrap(),
    );
    function(
        "__modsi3",
        handler!(|uc, args| {
            let (numerator, denominator) = (args.i32(), args.i32());
            Ret::U32(if denominator == 0 {
                0
            } else {
                numerator.wrapping_rem(denominator)
            } as u32)
        })
        .unwrap(),
    );
    function(
        "__umodsi3",
        handler!(|uc, args| {
            let (numerator, denominator) = (args.u32(), args.u32());
            Ret::U32(numerator.checked_rem(denominator).unwrap_or(0))
        })
        .unwrap(),
    );
    function(
        "__divmodsi4",
        handler!(|uc, args| {
            let (numerator, denominator, remainder_out) = (args.i32(), args.i32(), args.u32());
            let (quotient, remainder) = if denominator == 0 {
                (0, 0)
            } else {
                (numerator.wrapping_div(denominator), numerator.wrapping_rem(denominator))
            };
            mem().write_u32(remainder_out, remainder as u32);
            Ret::U32(quotient as u32)
        })
        .unwrap(),
    );
    function(
        "__udivmodsi4",
        handler!(|uc, args| {
            let (numerator, denominator, remainder_out) = (args.u32(), args.u32(), args.u32());
            let (quotient, remainder) = if denominator == 0 {
                (0, 0)
            } else {
                (numerator / denominator, numerator % denominator)
            };
            mem().write_u32(remainder_out, remainder);
            Ret::U32(quotient)
        })
        .unwrap(),
    );
    function(
        "__divdi3",
        handler!(|uc, args| {
            let (numerator, denominator) = (args.i64(), args.i64());
            Ret::U64(if denominator == 0 {
                0
            } else {
                numerator.wrapping_div(denominator)
            } as u64)
        })
        .unwrap(),
    );
    function(
        "__udivdi3",
        handler!(|uc, args| {
            let (numerator, denominator) = (args.u64(), args.u64());
            Ret::U64(numerator.checked_div(denominator).unwrap_or(0))
        })
        .unwrap(),
    );
    function(
        "__moddi3",
        handler!(|uc, args| {
            let (numerator, denominator) = (args.i64(), args.i64());
            Ret::U64(if denominator == 0 {
                0
            } else {
                numerator.wrapping_rem(denominator)
            } as u64)
        })
        .unwrap(),
    );
    function(
        "__umoddi3",
        handler!(|uc, args| {
            let (numerator, denominator) = (args.u64(), args.u64());
            Ret::U64(numerator.checked_rem(denominator).unwrap_or(0))
        })
        .unwrap(),
    );
    function(
        "__fixdfdi",
        handler!(|uc, args| Ret::U64(args.f64() as i64 as u64)).unwrap(),
    );
    function(
        "__fixsfdi",
        handler!(|uc, args| Ret::U64(args.f32() as i64 as u64)).unwrap(),
    );
    function(
        "__fixunsdfdi",
        handler!(|uc, args| Ret::U64(args.f64() as u64)).unwrap(),
    );
    function(
        "__fixunssfdi",
        handler!(|uc, args| Ret::U64(args.f32() as u64)).unwrap(),
    );
    function("__floatdidf", handler!(|uc, args| Ret::F64(args.i64() as f64)).unwrap());
    function("__floatdisf", handler!(|uc, args| Ret::F32(args.i64() as f32)).unwrap());
    function(
        "__floatundidf",
        handler!(|uc, args| Ret::F64(args.u64() as f64)).unwrap(),
    );
    function(
        "__floatundisf",
        handler!(|uc, args| Ret::F32(args.u64() as f32)).unwrap(),
    );
    // Random numbers.
    function(
        "rand",
        handler!(|uc, args| {
            let mut state = RAND_STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            Ret::U32(darwin_rand(&mut state))
        })
        .unwrap(),
    );
    function(
        "srand",
        handler!(|uc, args| {
            *RAND_STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = args.u32();
            Ret::Void
        })
        .unwrap(),
    );
    function(
        "random",
        handler!(|uc, args| Ret::U32(random_numbers::additive_next() as u32)).unwrap(),
    );
    function(
        "srandom",
        handler!(|uc, args| {
            random_numbers::additive_seed(args.u32());
            Ret::Void
        })
        .unwrap(),
    );
    function("srandomdev", |_engine, _arguments| {
        let mut seed = 0u32;
        unsafe {
            libc::getrandom((&mut seed as *mut u32).cast(), std::mem::size_of::<u32>(), 0);
        }
        random_numbers::additive_seed(seed);
        Ret::Void
    });
    function(
        "arc4random",
        handler!(|uc, args| {
            let mut value = [0u8; 4];
            unsafe { libc::getrandom(value.as_mut_ptr().cast(), 4, 0) };
            Ret::U32(u32::from_le_bytes(value))
        })
        .unwrap(),
    );
    function(
        "arc4random_uniform",
        handler!(|uc, args| {
            let bound = args.u32();
            if bound < 2 {
                return Ret::U32(0);
            }
            // Rejection sampling, matching libc so every value is equally likely.
            let floor = bound.wrapping_neg() % bound;
            loop {
                let mut value = [0u8; 4];
                unsafe { libc::getrandom(value.as_mut_ptr().cast(), 4, 0) };
                let value = u32::from_le_bytes(value);
                if value >= floor {
                    return Ret::U32(value % bound);
                }
            }
        })
        .unwrap(),
    );
    // CommonCrypto one-shot hashes: CC_MD5(data, length, out) -> out.
    function(
        "CC_MD5",
        handler!(|uc, args| {
            let (data, length, out) = (args.u32(), args.u32(), args.u32());
            mem().write_bytes(out, &crypto::md5(mem().bytes(data, length as usize)));
            Ret::U32(out)
        })
        .unwrap(),
    );
    function(
        "CC_SHA1",
        handler!(|uc, args| {
            let (data, length, out) = (args.u32(), args.u32(), args.u32());
            mem().write_bytes(out, &crypto::sha1(mem().bytes(data, length as usize)));
            Ret::U32(out)
        })
        .unwrap(),
    );
    // Character classes outside the cached 0-255 range of _DefaultRuneLocale.
    function(
        "__maskrune",
        handler!(|uc, args| {
            let (code, mask) = (args.i32(), args.u32());
            Ret::U32(rune_type(code) & mask)
        })
        .unwrap(),
    );
}

fn darwin_rand(state: &mut u32) -> u32 {
    let mut seed = i64::from(*state);
    if seed == 0 {
        seed = PARK_MILLER_ZERO_SEED;
    }
    let (high, low) = (seed / PARK_MILLER_QUOTIENT, seed % PARK_MILLER_QUOTIENT);
    let mut next = PARK_MILLER_MULTIPLIER * low - PARK_MILLER_REMAINDER * high;
    if next < 0 {
        next += PARK_MILLER_MODULUS;
    }
    *state = next as u32;
    *state % RAND_MODULUS
}
