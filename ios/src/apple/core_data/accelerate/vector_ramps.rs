//! vDSP's volume ramps and fixed-point products, as sound mixers use them.
//!
//! Used by `super::register`. Uses `super::samples` and `super::vector_reductions`.
//!
//! The fixed formats are 1.15 (16 bits) and 8.24 (32 bits); results are held to the format's range.
//!
//! Main parts, in order: `Gain` (the three sample formats), the ramped multiplies, fixed-point dot
//! products, and `register`.

use super::samples::{at, put};
use crate::loader::symbols::Registry;

/// A sample format a ramp can run over.
trait Gain: Copy {
    /// `self * gain` in this format.
    fn times(self, gain: Self) -> Self;
    fn plus(self, other: Self) -> Self;
    /// The gain `steps` steps after `self`.
    fn stepped(self, step: Self, steps: usize) -> Self;
}

impl Gain for f32 {
    fn times(self, gain: f32) -> f32 {
        self * gain
    }
    fn plus(self, other: f32) -> f32 {
        self + other
    }
    fn stepped(self, step: f32, steps: usize) -> f32 {
        self + step * steps as f32
    }
}

impl Gain for f64 {
    fn times(self, gain: f64) -> f64 {
        self * gain
    }
    fn plus(self, other: f64) -> f64 {
        self + other
    }
    fn stepped(self, step: f64, steps: usize) -> f64 {
        self + step * steps as f64
    }
}

macro_rules! fixed_gain {
    ($kind:ty, $shift:literal) => {
        impl Gain for $kind {
            fn times(self, gain: $kind) -> $kind {
                ((self as i64 * gain as i64) >> $shift).clamp(<$kind>::MIN as i64, <$kind>::MAX as i64) as $kind
            }
            fn plus(self, other: $kind) -> $kind {
                self.saturating_add(other)
            }
            fn stepped(self, step: $kind, steps: usize) -> $kind {
                (self as i64 + step as i64 * steps as i64) as $kind
            }
        }
    };
}

fixed_gain!(i16, 15);
fixed_gain!(i32, 24);

/// Multiplies one channel by a ramp; `ADD` mixes into the output instead of replacing it.
unsafe fn ramped<T: Gain, const ADD: bool>(
    input: *const T,
    input_stride: isize,
    start: T,
    step: T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count {
        let value = at(input, input_stride, index).times(start.stepped(step, index));
        let value = if ADD {
            at(output, output_stride, index).plus(value)
        } else {
            value
        };
        put(output, output_stride, index, value);
    }
}

/// Mono: the start gain is left where the ramp ends, ready for the next block.
extern "C" fn ramp_multiply<T: Gain, const ADD: bool>(
    input: *const T,
    input_stride: isize,
    start: *mut T,
    step: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let (first, step) = (at(start, 1, 0), at(step, 1, 0));
        ramped::<T, ADD>(input, input_stride, first, step, output, output_stride, count);
        put(start, 1, 0, first.stepped(step, count));
    }
}

/// Stereo: both channels share one ramp.
extern "C" fn ramp_multiply_pair<T: Gain, const ADD: bool>(
    left: *const T,
    right: *const T,
    input_stride: isize,
    start: *mut T,
    step: *const T,
    left_output: *mut T,
    right_output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let (first, step) = (at(start, 1, 0), at(step, 1, 0));
        ramped::<T, ADD>(left, input_stride, first, step, left_output, output_stride, count);
        ramped::<T, ADD>(right, input_stride, first, step, right_output, output_stride, count);
        put(start, 1, 0, first.stepped(step, count));
    }
}

/// A fixed-point dot product, held to the format's range.
unsafe fn fixed_dot<T: Copy + Into<i64>>(
    first: *const T,
    first_stride: isize,
    second: *const T,
    second_stride: isize,
    count: usize,
    shift: u32,
) -> i64 {
    let total: i128 = (0..count)
        .map(|index| {
            let product: i64 = at(first, first_stride, index).into() * at(second, second_stride, index).into();
            product as i128
        })
        .sum();
    (total >> shift).clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

macro_rules! fixed_dots {
    ($one:ident, $two:ident, $kind:ty, $shift:literal) => {
        extern "C" fn $one(
            first: *const $kind,
            first_stride: isize,
            second: *const $kind,
            second_stride: isize,
            output: *mut $kind,
            count: usize,
        ) {
            unsafe {
                let total = fixed_dot(first, first_stride, second, second_stride, count, $shift);
                put(
                    output,
                    1,
                    0,
                    total.clamp(<$kind>::MIN as i64, <$kind>::MAX as i64) as $kind,
                );
            }
        }

        extern "C" fn $two(
            first: *const $kind,
            first_stride: isize,
            other: *const $kind,
            other_stride: isize,
            shared: *const $kind,
            shared_stride: isize,
            first_output: *mut $kind,
            other_output: *mut $kind,
            count: usize,
        ) {
            $one(first, first_stride, shared, shared_stride, first_output, count);
            $one(other, other_stride, shared, shared_stride, other_output, count);
        }
    };
}

fixed_dots!(dot_short, two_dots_short, i16, 15);
fixed_dots!(dot_long, two_dots_long, i32, 24);

/// Registers the ramps and fixed-point products.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! ramps {
        ($kind:ty, $ending:literal) => {
            registry.function(
                concat!("vDSP_vrampmul", $ending),
                ramp_multiply::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_vrampmuladd", $ending),
                ramp_multiply::<$kind, true> as usize,
            );
            registry.function(
                concat!("vDSP_vrampmul2", $ending),
                ramp_multiply_pair::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_vrampmuladd2", $ending),
                ramp_multiply_pair::<$kind, true> as usize,
            );
        };
    }
    ramps!(f32, "");
    ramps!(f64, "D");
    ramps!(i16, "_s1_15");
    ramps!(i32, "_s8_24");
    registry.function("vDSP_dotpr_s1_15", dot_short as usize);
    registry.function("vDSP_dotpr_s8_24", dot_long as usize);
    registry.function("vDSP_dotpr2_s1_15", two_dots_short as usize);
    registry.function("vDSP_dotpr2_s8_24", two_dots_long as usize);
}
