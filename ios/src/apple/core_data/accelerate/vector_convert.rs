//! vDSP's conversions between float, double and whole numbers of 8, 16, 24 and 32 bits.
//!
//! Used by `super::register`. Uses `super::samples`.
//!
//! `fix` cuts toward zero, `fixr` rounds to the nearest (halves to even), and both hold to the range.
//!
//! Main parts, in order: `Whole` and the 24-bit types, the four converters, and `register`.

use super::samples::{at, map1, Real};
use crate::loader::symbols::Registry;

/// The range of a 24-bit two's complement number.
const LARGEST_24: f64 = 8_388_607.0;
const SMALLEST_24: f64 = -8_388_608.0;
const LARGEST_UNSIGNED_24: f64 = 16_777_215.0;

/// A whole-number sample.
trait Whole: Copy {
    /// Held to the type's range; anything that is not a number becomes 0.
    fn held(value: f64) -> Self;
    fn double(self) -> f64;
}

macro_rules! whole {
    ($($kind:ty),*) => {$(
        impl Whole for $kind {
            #[inline(always)]
            fn held(value: f64) -> $kind {
                value as $kind
            }
            #[inline(always)]
            fn double(self) -> f64 {
                self as f64
            }
        }
    )*};
}

whole!(i8, u8, i16, u16, i32, u32);

/// Apple's `vDSP_int24`: three bytes, the lowest first.
#[derive(Clone, Copy)]
#[repr(C)]
struct Int24([u8; 3]);

/// Apple's `vDSP_uint24`.
#[derive(Clone, Copy)]
#[repr(C)]
struct UnsignedInt24([u8; 3]);

impl Whole for Int24 {
    fn held(value: f64) -> Int24 {
        let value = value.clamp(SMALLEST_24, LARGEST_24) as i32;
        let [first, second, third, _] = value.to_le_bytes();
        Int24([first, second, third])
    }
    fn double(self) -> f64 {
        let [first, second, third] = self.0;
        f64::from(i32::from_le_bytes([0, first, second, third]) >> 8)
    }
}

impl Whole for UnsignedInt24 {
    fn held(value: f64) -> UnsignedInt24 {
        let [first, second, third, _] = (value.clamp(0.0, LARGEST_UNSIGNED_24) as u32).to_le_bytes();
        UnsignedInt24([first, second, third])
    }
    fn double(self) -> f64 {
        let [first, second, third] = self.0;
        f64::from(u32::from_le_bytes([first, second, third, 0]))
    }
}

/// Real to whole numbers; `ROUND` picks the nearest instead of cutting.
extern "C" fn fix<T: Real, W: Whole, const ROUND: bool>(
    input: *const T,
    input_stride: isize,
    output: *mut W,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        map1(input, input_stride, output, output_stride, count, |value: T| {
            let value = if ROUND { value.round_even() } else { value };
            W::held(value.double())
        })
    }
}

/// Whole to real numbers.
extern "C" fn float<W: Whole, T: Real>(
    input: *const W,
    input_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        map1(input, input_stride, output, output_stride, count, |value: W| {
            T::from_double(value.double())
        })
    }
}

/// Scaled then cut to 24 bits.
extern "C" fn scale_to_whole<W: Whole>(
    input: *const f32,
    input_stride: isize,
    scale: *const f32,
    output: *mut W,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let scale = at(scale, 1, 0);
        map1(input, input_stride, output, output_stride, count, |value: f32| {
            W::held(f64::from(value * scale))
        })
    }
}

/// 24-bit numbers to float, scaled.
extern "C" fn scale_from_whole<W: Whole>(
    input: *const W,
    input_stride: isize,
    scale: *const f32,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let scale = at(scale, 1, 0);
        map1(input, input_stride, output, output_stride, count, |value: W| {
            value.double() as f32 * scale
        })
    }
}

extern "C" fn to_double(input: *const f32, input_stride: isize, output: *mut f64, output_stride: isize, count: usize) {
    unsafe { map1(input, input_stride, output, output_stride, count, f64::from) }
}

extern "C" fn to_float(input: *const f64, input_stride: isize, output: *mut f32, output_stride: isize, count: usize) {
    unsafe {
        map1(input, input_stride, output, output_stride, count, |value: f64| {
            value as f32
        })
    }
}

/// Registers the conversions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! sizes {
        ($($bits:literal => $signed:ty, $unsigned:ty;)*) => {$(
            registry.function(concat!("vDSP_vfix", $bits), fix::<f32, $signed, false> as usize);
            registry.function(concat!("vDSP_vfix", $bits, "D"), fix::<f64, $signed, false> as usize);
            registry.function(concat!("vDSP_vfixr", $bits), fix::<f32, $signed, true> as usize);
            registry.function(concat!("vDSP_vfixr", $bits, "D"), fix::<f64, $signed, true> as usize);
            registry.function(concat!("vDSP_vfixu", $bits), fix::<f32, $unsigned, false> as usize);
            registry.function(concat!("vDSP_vfixu", $bits, "D"), fix::<f64, $unsigned, false> as usize);
            registry.function(concat!("vDSP_vfixru", $bits), fix::<f32, $unsigned, true> as usize);
            registry.function(concat!("vDSP_vfixru", $bits, "D"), fix::<f64, $unsigned, true> as usize);
            registry.function(concat!("vDSP_vflt", $bits), float::<$signed, f32> as usize);
            registry.function(concat!("vDSP_vflt", $bits, "D"), float::<$signed, f64> as usize);
            registry.function(concat!("vDSP_vfltu", $bits), float::<$unsigned, f32> as usize);
            registry.function(concat!("vDSP_vfltu", $bits, "D"), float::<$unsigned, f64> as usize);
        )*};
    }
    sizes! {
        "8" => i8, u8;
        "16" => i16, u16;
        "32" => i32, u32;
    }
    registry.function("vDSP_vfix24", fix::<f32, Int24, false> as usize);
    registry.function("vDSP_vfixu24", fix::<f32, UnsignedInt24, false> as usize);
    registry.function("vDSP_vfixr24", fix::<f32, Int24, true> as usize);
    registry.function("vDSP_vfixru24", fix::<f32, UnsignedInt24, true> as usize);
    registry.function("vDSP_vflt24", float::<Int24, f32> as usize);
    registry.function("vDSP_vfltu24", float::<UnsignedInt24, f32> as usize);
    registry.function("vDSP_vsmfix24", scale_to_whole::<Int24> as usize);
    registry.function("vDSP_vsmfixu24", scale_to_whole::<UnsignedInt24> as usize);
    registry.function("vDSP_vfltsm24", scale_from_whole::<Int24> as usize);
    registry.function("vDSP_vfltsmu24", scale_from_whole::<UnsignedInt24> as usize);
    registry.function("vDSP_vspdp", to_double as usize);
    registry.function("vDSP_vdpsp", to_float as usize);
}
