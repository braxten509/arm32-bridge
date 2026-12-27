//! vDSP's interpolation: linear, quadratic, between breakpoints and by table lookup.
//!
//! Used by `super::register`. Uses `super::samples`.
//!
//! Main parts, in order: `vlint` and `vqint`, `vgenp`, `vtabi`, and `register`.

use super::samples::{at, gather, generate, Real};
use crate::loader::symbols::Registry;

/// Linear interpolation in `table` (of `length` elements) at each fractional place.
extern "C" fn linear<T: Real>(
    table: *const T,
    places: *const T,
    places_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
    length: usize,
) {
    if length == 0 {
        return;
    }
    unsafe {
        generate(output, output_stride, count, |index| {
            let place = at(places, places_stride, index);
            let whole = (place.double().max(0.0) as usize).min(length - 1);
            let start = at(table, 1, whole);
            let end = at(table, 1, (whole + 1).min(length - 1));
            start + (place - T::from_double(whole as f64)) * (end - start)
        })
    }
}

/// A parabola through the three table elements around each place.
extern "C" fn quadratic<T: Real>(
    table: *const T,
    places: *const T,
    places_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
    length: usize,
) {
    if length < 3 {
        return;
    }
    unsafe {
        generate(output, output_stride, count, |index| {
            let place = at(places, places_stride, index).double();
            let middle = (place.max(0.0) as usize).clamp(1, length - 2);
            let offset = place - middle as f64;
            let [before, here, after] = [middle - 1, middle, middle + 1].map(|element| at(table, 1, element).double());
            T::from_double(
                (before * (offset * offset - offset)
                    + here * (2.0 - 2.0 * offset * offset)
                    + after * (offset * offset + offset))
                    / 2.0,
            )
        })
    }
}

/// Draws straight lines between the points (`places[m]`, `values[m]`) into an output of `count` elements.
extern "C" fn breakpoints<T: Real>(
    values: *const T,
    value_stride: isize,
    places: *const T,
    place_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
    points: usize,
) {
    if points == 0 {
        return;
    }
    unsafe {
        let values = gather(values, value_stride, points);
        let places: Vec<f64> = gather(places, place_stride, points)
            .into_iter()
            .map(T::double)
            .collect();
        let mut after = 0;
        generate_in_order(output, output_stride, count, |index| {
            let here = index as f64;
            while after < points && places[after] <= here {
                after += 1;
            }
            if after == 0 {
                return values[0];
            }
            if after == points {
                return values[points - 1];
            }
            let (start, end) = (places[after - 1], places[after]);
            let share = T::from_double((here - start) / (end - start));
            values[after - 1] + share * (values[after] - values[after - 1])
        })
    }
}

/// Like `generate`, for work that keeps a place from one element to the next.
unsafe fn generate_in_order<T: Copy>(output: *mut T, stride: isize, count: usize, mut value: impl FnMut(usize) -> T) {
    for index in 0..count {
        super::samples::put(output, stride, index, value(index));
    }
}

/// Looks each input up in a table after scaling and offsetting it, interpolating between entries.
extern "C" fn table_lookup<T: Real>(
    input: *const T,
    input_stride: isize,
    scale: *const T,
    offset: *const T,
    table: *const T,
    length: usize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    if length == 0 {
        return;
    }
    unsafe {
        let (scale, offset) = (at(scale, 1, 0), at(offset, 1, 0));
        generate(output, output_stride, count, |index| {
            let place = at(input, input_stride, index) * scale + offset;
            if place.double() <= 0.0 {
                return at(table, 1, 0);
            }
            let whole = place.double() as usize;
            if whole >= length - 1 {
                return at(table, 1, length - 1);
            }
            let start = at(table, 1, whole);
            start + (place - T::from_double(whole as f64)) * (at(table, 1, whole + 1) - start)
        })
    }
}

/// Registers the interpolators.
pub(super) fn register(registry: &mut Registry) {
    both!(registry,
        "vDSP_vlint" => linear, "vDSP_vqint" => quadratic, "vDSP_vgenp" => breakpoints,
        "vDSP_vtabi" => table_lookup,
    );
}
