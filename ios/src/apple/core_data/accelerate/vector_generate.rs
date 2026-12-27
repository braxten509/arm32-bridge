//! vDSP's vector makers and reorderers: fills, ramps, windows, running sums, sorting and picking.
//!
//! Used by `super::register`. Uses `super::samples`.
//!
//! Main parts, in order: fills and ramps, windows, running and sliding sums, integration, sorting and
//! reversing, picking by index, compressing, and `register`.

use std::f64::consts::TAU;

use super::samples::{at, gather, generate, put, scatter, Real};
use crate::loader::symbols::Registry;

/// `vDSP_HALF_WINDOW`: only the first half of the window is wanted.
const HALF_WINDOW: i32 = 1;
/// `vDSP_HANN_NORM`: the Hann window scaled to a mean square of one.
const NORMALIZED_WINDOW: i32 = 2;
/// The weight of the normalized Hann window, `sqrt(2/3)`.
const NORMALIZED_HANN: f64 = 0.816_496_580_927_726;
/// The weight of the plain Hann window.
const PLAIN_HANN: f64 = 0.5;

extern "C" fn clear<T: Real>(output: *mut T, stride: isize, count: usize) {
    unsafe { generate(output, stride, count, |_| T::ZERO) }
}

extern "C" fn fill<T: Real>(value: *const T, output: *mut T, stride: isize, count: usize) {
    unsafe {
        let value = at(value, 1, 0);
        generate(output, stride, count, |_| value)
    }
}

extern "C" fn fill_integers(value: *const i32, output: *mut i32, stride: isize, count: usize) {
    unsafe {
        let value = at(value, 1, 0);
        generate(output, stride, count, |_| value)
    }
}

/// `output[n] = start + n * step`.
extern "C" fn ramp<T: Real>(start: *const T, step: *const T, output: *mut T, stride: isize, count: usize) {
    unsafe {
        let (start, step) = (at(start, 1, 0), at(step, 1, 0));
        generate(output, stride, count, |index| {
            start + T::from_double(index as f64) * step
        })
    }
}

/// Evenly spaced values from `start` to `end`, both included.
extern "C" fn generate_between<T: Real>(start: *const T, end: *const T, output: *mut T, stride: isize, count: usize) {
    unsafe {
        let (start, end) = (at(start, 1, 0).double(), at(end, 1, 0).double());
        let step = (end - start) / count.saturating_sub(1).max(1) as f64;
        generate(output, stride, count, |index| {
            T::from_double(start + index as f64 * step)
        })
    }
}

/// Writes a window of length `count`, or its first half.
unsafe fn window<T: Real>(output: *mut T, count: usize, flags: i32, value: impl Fn(f64) -> f64) {
    let written = if flags & HALF_WINDOW != 0 {
        count.div_ceil(2)
    } else {
        count
    };
    generate(output, 1, written, |index| {
        T::from_double(value(TAU * index as f64 / count as f64))
    });
}

extern "C" fn hann_window<T: Real>(output: *mut T, count: usize, flags: i32) {
    let weight = if flags & NORMALIZED_WINDOW != 0 {
        NORMALIZED_HANN
    } else {
        PLAIN_HANN
    };
    unsafe { window(output, count, flags, |angle| weight * (1.0 - angle.cos())) }
}

extern "C" fn hamming_window<T: Real>(output: *mut T, count: usize, flags: i32) {
    unsafe { window(output, count, flags, |angle| 0.54 - 0.46 * angle.cos()) }
}

extern "C" fn blackman_window<T: Real>(output: *mut T, count: usize, flags: i32) {
    unsafe {
        window(output, count, flags, |angle| {
            0.42 - 0.5 * angle.cos() + 0.08 * (2.0 * angle).cos()
        })
    }
}

/// `output[0] = 0`, then each element adds `weight * input[n]`.
extern "C" fn running_sum<T: Real>(
    input: *const T,
    input_stride: isize,
    weight: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let weight = at(weight, 1, 0);
        let mut total = T::ZERO;
        for index in 0..count {
            if index > 0 {
                total += weight * at(input, input_stride, index);
            }
            put(output, output_stride, index, total);
        }
    }
}

/// Simpson's rule with step `step`, from the first element up to each one.
extern "C" fn simpson<T: Real>(
    input: *const T,
    input_stride: isize,
    step: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let step = at(step, 1, 0).double();
        let values: Vec<f64> = (0..count)
            .map(|index| at(input, input_stride, index).double())
            .collect();
        let mut totals = vec![0.0; count];
        if count > 1 {
            totals[1] = step * (values[0] + values[1]) / 2.0;
        }
        for index in 2..count {
            totals[index] =
                totals[index - 2] + step * (values[index - 2] + 4.0 * values[index - 1] + values[index]) / 3.0;
        }
        generate(output, output_stride, count, |index| T::from_double(totals[index]));
    }
}

extern "C" fn trapezoid<T: Real>(
    input: *const T,
    input_stride: isize,
    step: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let half = at(step, 1, 0) * T::from_double(0.5);
        let mut total = T::ZERO;
        let mut before = T::ZERO;
        for index in 0..count {
            let value = at(input, input_stride, index);
            if index > 0 {
                total += half * (before + value);
            }
            before = value;
            put(output, output_stride, index, total);
        }
    }
}

/// `output[n]` = the sum of the `window` elements starting at `n`.
extern "C" fn sliding_sum<T: Real>(
    input: *const T,
    input_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
    window: usize,
) {
    if count == 0 {
        return;
    }
    unsafe {
        let values = gather(input, input_stride, count + window.max(1) - 1);
        let mut total: f64 = values[..window].iter().map(|value| value.double()).sum();
        for index in 0..count {
            if index > 0 {
                total += values[index + window - 1].double() - values[index - 1].double();
            }
            put(output, output_stride, index, T::from_double(total));
        }
    }
}

/// `output[n]` = the largest of the `window` elements starting at `n`.
extern "C" fn sliding_maximum<T: Real>(
    input: *const T,
    input_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
    window: usize,
) {
    if count == 0 || window == 0 {
        return;
    }
    unsafe {
        let values = gather(input, input_stride, count + window - 1);
        // Element numbers whose values only fall, so the front is always the window's largest.
        let mut candidates = std::collections::VecDeque::new();
        for (index, &value) in values.iter().enumerate() {
            while candidates.back().is_some_and(|&back: &usize| values[back] <= value) {
                candidates.pop_back();
            }
            candidates.push_back(index);
            if index + 1 >= window {
                let first = index + 1 - window;
                while candidates.front().is_some_and(|&front| front < first) {
                    candidates.pop_front();
                }
                put(output, output_stride, first, values[candidates[0]]);
            }
        }
    }
}

/// `order` 1 sorts upward, -1 downward.
extern "C" fn sort<T: Real>(values: *mut T, count: usize, order: i32) {
    unsafe {
        let mut sorted = gather(values, 1, count);
        sorted.sort_by(|first, second| first.partial_cmp(second).unwrap_or(std::cmp::Ordering::Equal));
        if order < 0 {
            sorted.reverse();
        }
        scatter(&sorted, values, 1);
    }
}

/// Sorts an array of element numbers by the values they name.
extern "C" fn sort_indices<T: Real>(values: *const T, indices: *mut usize, _scratch: usize, count: usize, order: i32) {
    unsafe {
        let mut sorted = gather(indices, 1, count);
        sorted.sort_by(|&first, &second| {
            let ordering = at(values, 1, first)
                .partial_cmp(&at(values, 1, second))
                .unwrap_or(std::cmp::Ordering::Equal);
            if order < 0 {
                ordering.reverse()
            } else {
                ordering
            }
        });
        scatter(&sorted, indices, 1);
    }
}

extern "C" fn reverse<T: Real>(values: *mut T, stride: isize, count: usize) {
    unsafe {
        for index in 0..count / 2 {
            let (first, last) = (at(values, stride, index), at(values, stride, count - 1 - index));
            put(values, stride, index, last);
            put(values, stride, count - 1 - index, first);
        }
    }
}

/// `output[n] = table[trunc(places[n])]`.
extern "C" fn pick_by_real<T: Real>(
    table: *const T,
    places: *const T,
    places_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        super::samples::map1(places, places_stride, output, output_stride, count, |place: T| {
            at(table, 1, place.double().max(0.0) as usize)
        })
    }
}

/// `output[n] = table[places[n] - 1]`: the places count from one.
extern "C" fn pick_by_index<T: Real>(
    table: *const T,
    places: *const usize,
    places_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        super::samples::map1(places, places_stride, output, output_stride, count, |place: usize| {
            at(table, 1, place.saturating_sub(1))
        })
    }
}

/// `output[n] = *pointers[n]`.
extern "C" fn pick_by_address<T: Real>(
    pointers: *const *const T,
    pointer_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        super::samples::map1(
            pointers,
            pointer_stride,
            output,
            output_stride,
            count,
            |pointer: *const T| at(pointer, 1, 0),
        )
    }
}

/// Keeps the elements whose gate is not zero, packed together.
extern "C" fn compress<T: Real>(
    input: *const T,
    input_stride: isize,
    gate: *const T,
    gate_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let mut kept = 0;
        for index in 0..count {
            if at(gate, gate_stride, index) != T::ZERO {
                put(output, output_stride, kept, at(input, input_stride, index));
                kept += 1;
            }
        }
    }
}

/// Registers the vector makers and reorderers.
pub(super) fn register(registry: &mut Registry) {
    both!(registry,
        "vDSP_vclr" => clear, "vDSP_vfill" => fill, "vDSP_vramp" => ramp, "vDSP_vgen" => generate_between,
        "vDSP_hann_window" => hann_window, "vDSP_hamm_window" => hamming_window,
        "vDSP_blkman_window" => blackman_window, "vDSP_vrsum" => running_sum, "vDSP_vsimps" => simpson,
        "vDSP_vtrapz" => trapezoid, "vDSP_vswsum" => sliding_sum, "vDSP_vswmax" => sliding_maximum,
        "vDSP_vsort" => sort, "vDSP_vsorti" => sort_indices, "vDSP_vrvrs" => reverse,
        "vDSP_vindex" => pick_by_real, "vDSP_vgathr" => pick_by_index, "vDSP_vgathra" => pick_by_address,
        "vDSP_vcmprs" => compress,
    );
    registry.function("vDSP_vfilli", fill_integers as usize);
}
