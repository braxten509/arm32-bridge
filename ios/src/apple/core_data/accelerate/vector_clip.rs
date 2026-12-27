//! vDSP's clipping, thresholds, envelopes, decibels and polar coordinates.
//!
//! Used by `super::register`. Uses `super::samples`.
//!
//! Main parts, in order: clipping, thresholds and limits, the envelope test, decibels, polar and
//! rectangular pairs, and `register`.

use super::samples::{at, generate, map1, put, Real};
use crate::loader::symbols::Registry;

/// `vDSP_vdbcon`'s flag for amplitudes; 0 means powers.
const AMPLITUDE: u32 = 1;

extern "C" fn clip<T: Real>(
    input: *const T,
    input_stride: isize,
    low: *const T,
    high: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let (low, high) = (at(low, 1, 0), at(high, 1, 0));
        map1(input, input_stride, output, output_stride, count, |value: T| {
            value.larger(low).smaller(high)
        })
    }
}

/// Clipping that also counts how many elements were raised and lowered.
extern "C" fn clip_counting<T: Real>(
    input: *const T,
    input_stride: isize,
    low: *const T,
    high: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
    raised: *mut usize,
    lowered: *mut usize,
) {
    let (mut below, mut above) = (0, 0);
    unsafe {
        let (low, high) = (at(low, 1, 0), at(high, 1, 0));
        for index in 0..count {
            let mut value = at(input, input_stride, index);
            if value < low {
                value = low;
                below += 1;
            } else if value > high {
                value = high;
                above += 1;
            }
            put(output, output_stride, index, value);
        }
        put(raised, 1, 0, below);
        put(lowered, 1, 0, above);
    }
}

/// Keeps elements outside (`low`, `high`) and pushes those inside to the nearer side of zero.
extern "C" fn clip_inverted<T: Real>(
    input: *const T,
    input_stride: isize,
    low: *const T,
    high: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let (low, high) = (at(low, 1, 0), at(high, 1, 0));
        map1(input, input_stride, output, output_stride, count, |value: T| {
            if value <= low || high <= value {
                value
            } else if value < T::ZERO {
                low
            } else {
                high
            }
        })
    }
}

/// `max(input, threshold)`.
extern "C" fn threshold_raise<T: Real>(
    input: *const T,
    input_stride: isize,
    threshold: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let threshold = at(threshold, 1, 0);
        map1(input, input_stride, output, output_stride, count, |value: T| {
            value.larger(threshold)
        })
    }
}

/// Zero below the threshold.
extern "C" fn threshold_zero<T: Real>(
    input: *const T,
    input_stride: isize,
    threshold: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let threshold = at(threshold, 1, 0);
        map1(input, input_stride, output, output_stride, count, |value: T| {
            if value >= threshold {
                value
            } else {
                T::ZERO
            }
        })
    }
}

/// `constant` at or above the threshold, `-constant` below it.
extern "C" fn threshold_sign<T: Real>(
    input: *const T,
    input_stride: isize,
    threshold: *const T,
    constant: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let (threshold, constant) = (at(threshold, 1, 0), at(constant, 1, 0));
        map1(input, input_stride, output, output_stride, count, |value: T| {
            if value >= threshold {
                constant
            } else {
                -constant
            }
        })
    }
}

/// Keeps the signal where it leaves the band between the two envelopes, zero inside it.
extern "C" fn envelope<T: Real>(
    high: *const T,
    high_stride: isize,
    low: *const T,
    low_stride: isize,
    input: *const T,
    input_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        generate(output, output_stride, count, |index| {
            let value = at(input, input_stride, index);
            if at(high, high_stride, index) < value || value < at(low, low_stride, index) {
                value
            } else {
                T::ZERO
            }
        })
    }
}

/// `10 log10(input / reference)` for powers, `20 log10` for amplitudes.
extern "C" fn decibels<T: Real>(
    input: *const T,
    input_stride: isize,
    reference: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
    kind: u32,
) {
    unsafe {
        let reference = at(reference, 1, 0);
        let factor = T::from_double(if kind == AMPLITUDE { 20.0 } else { 10.0 });
        map1(input, input_stride, output, output_stride, count, |value: T| {
            factor * (value / reference).log10()
        })
    }
}

/// (x, y) pairs to (radius, angle) pairs.
extern "C" fn to_polar<T: Real>(
    input: *const T,
    input_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count as isize {
        unsafe {
            let pair = input.offset(index * input_stride);
            let (x, y) = (at(pair, 1, 0), at(pair, 1, 1));
            let target = output.offset(index * output_stride);
            put(target, 1, 0, x.hypot(y));
            put(target, 1, 1, y.atan2(x));
        }
    }
}

/// (radius, angle) pairs to (x, y) pairs.
extern "C" fn to_rectangular<T: Real>(
    input: *const T,
    input_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count as isize {
        unsafe {
            let pair = input.offset(index * input_stride);
            let (radius, angle) = (at(pair, 1, 0), at(pair, 1, 1));
            let (sine, cosine) = angle.sin_cos();
            let target = output.offset(index * output_stride);
            put(target, 1, 0, radius * cosine);
            put(target, 1, 1, radius * sine);
        }
    }
}

/// Registers the clipping and conversion functions.
pub(super) fn register(registry: &mut Registry) {
    both!(registry,
        "vDSP_vclip" => clip, "vDSP_vclipc" => clip_counting, "vDSP_viclip" => clip_inverted,
        "vDSP_vthr" => threshold_raise, "vDSP_vthres" => threshold_zero, "vDSP_vthrsc" => threshold_sign,
        "vDSP_vlim" => limit, "vDSP_venvlp" => envelope, "vDSP_vdbcon" => decibels, "vDSP_polar" => to_polar,
        "vDSP_rect" => to_rectangular,
    );
}

/// `constant` where `bound <= input`, `-constant` elsewhere.
extern "C" fn limit<T: Real>(
    input: *const T,
    input_stride: isize,
    bound: *const T,
    constant: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    threshold_sign(input, input_stride, bound, constant, output, output_stride, count)
}
