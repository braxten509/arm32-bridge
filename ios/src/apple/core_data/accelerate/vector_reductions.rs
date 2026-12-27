//! vDSP's whole-vector results: sums, extremes, means, dot products and zero crossings.
//!
//! Used by `super::register`. Uses `super::samples`.
//!
//! Index results count in strided places, as Apple's do.
//!
//! Main parts, in order: sums and means, extremes with and without places, normalizing, dot products,
//! zero crossings, and `register`.

use super::samples::{at, put, sum_of, sum_strided, Real};
use crate::loader::symbols::Registry;

/// Makes `name(input, stride, output, count)` from the term added for each element.
macro_rules! sums {
    ($($name:ident: $value:ident => $body:expr, $mean:literal;)*) => {$(
        extern "C" fn $name<T: Real>(input: *const T, stride: isize, output: *mut T, count: usize) {
            unsafe {
                let total = sum_strided(input, stride, count, |$value: T| $body);
                let total = if $mean { total / T::from_double(count as f64) } else { total };
                put(output, 1, 0, total);
            }
        }
    )*};
}

sums! {
    sum: value => value, false;
    sum_of_magnitudes: value => value.abs(), false;
    sum_of_squares: value => value * value, false;
    sum_of_signed_squares: value => value * value.abs(), false;
    mean: value => value, true;
    mean_magnitude: value => value.abs(), true;
    mean_square: value => value * value, true;
    mean_signed_square: value => value * value.abs(), true;
}

extern "C" fn root_mean_square<T: Real>(input: *const T, stride: isize, output: *mut T, count: usize) {
    unsafe {
        let total = sum_strided(input, stride, count, |value: T| value * value);
        put(output, 1, 0, (total / T::from_double(count as f64)).sqrt());
    }
}

extern "C" fn sum_and_squares<T: Real>(input: *const T, stride: isize, sum: *mut T, squares: *mut T, count: usize) {
    unsafe {
        let total = sum_strided(input, stride, count, |value: T| value);
        let square = sum_strided(input, stride, count, |value: T| value * value);
        put(sum, 1, 0, total);
        put(squares, 1, 0, square);
    }
}

/// The best element and its number; `better` says when a later one replaces it.
unsafe fn extreme<T: Real>(
    input: *const T,
    stride: isize,
    count: usize,
    start: T,
    measure: impl Fn(T) -> T,
    better: impl Fn(T, T) -> bool,
) -> (T, usize) {
    let mut best = (start, 0);
    for index in 0..count {
        let value = measure(at(input, stride, index));
        if better(value, best.0) {
            best = (value, index);
        }
    }
    best
}

/// `SIGN` 1 finds the largest, -1 the smallest; `MAGNITUDE` compares sizes without signs.
unsafe fn found<T: Real, const SIGN: i8, const MAGNITUDE: bool>(
    input: *const T,
    stride: isize,
    count: usize,
) -> (T, usize) {
    let measure = |value: T| if MAGNITUDE { value.abs() } else { value };
    if SIGN > 0 {
        extreme(input, stride, count, -T::INFINITY, measure, |value, best| value > best)
    } else {
        extreme(input, stride, count, T::INFINITY, measure, |value, best| value < best)
    }
}

extern "C" fn extreme_value<T: Real, const SIGN: i8, const MAGNITUDE: bool>(
    input: *const T,
    stride: isize,
    output: *mut T,
    count: usize,
) {
    unsafe { put(output, 1, 0, found::<T, SIGN, MAGNITUDE>(input, stride, count).0) }
}

extern "C" fn extreme_place<T: Real, const SIGN: i8, const MAGNITUDE: bool>(
    input: *const T,
    stride: isize,
    output: *mut T,
    place: *mut usize,
    count: usize,
) {
    unsafe {
        let (value, index) = found::<T, SIGN, MAGNITUDE>(input, stride, count);
        put(output, 1, 0, value);
        put(place, 1, 0, (index as isize * stride) as usize);
    }
}

/// Mean and standard deviation, and the vector moved to mean 0 and deviation 1 when there is room.
extern "C" fn normalize<T: Real>(
    input: *const T,
    input_stride: isize,
    output: *mut T,
    output_stride: isize,
    mean: *mut T,
    deviation: *mut T,
    count: usize,
) {
    unsafe {
        let total = T::from_double(count as f64);
        let average = sum_strided(input, input_stride, count, |value: T| value) / total;
        let spread = (sum_strided(input, input_stride, count, |value: T| {
            (value - average) * (value - average)
        }) / total)
            .sqrt();
        put(mean, 1, 0, average);
        put(deviation, 1, 0, spread);
        if !output.is_null() {
            super::samples::map1(input, input_stride, output, output_stride, count, |value: T| {
                (value - average) / spread
            });
        }
    }
}

/// The dot product of two strided vectors.
pub(super) unsafe fn dot<T: Real>(
    first: *const T,
    first_stride: isize,
    second: *const T,
    second_stride: isize,
    count: usize,
) -> T {
    if first_stride == 1 && second_stride == 1 {
        sum_of(count, |index| at(first, 1, index) * at(second, 1, index))
    } else {
        sum_of(count, |index| {
            at(first, first_stride, index) * at(second, second_stride, index)
        })
    }
}

extern "C" fn dot_product<T: Real>(
    first: *const T,
    first_stride: isize,
    second: *const T,
    second_stride: isize,
    output: *mut T,
    count: usize,
) {
    unsafe { put(output, 1, 0, dot(first, first_stride, second, second_stride, count)) }
}

/// Two dot products against one shared vector.
extern "C" fn two_dot_products<T: Real>(
    first: *const T,
    first_stride: isize,
    other: *const T,
    other_stride: isize,
    shared: *const T,
    shared_stride: isize,
    first_output: *mut T,
    other_output: *mut T,
    count: usize,
) {
    unsafe {
        let one = dot(first, first_stride, shared, shared_stride, count);
        let two = dot(other, other_stride, shared, shared_stride, count);
        put(first_output, 1, 0, one);
        put(other_output, 1, 0, two);
    }
}

extern "C" fn distance_squared<T: Real>(
    first: *const T,
    first_stride: isize,
    second: *const T,
    second_stride: isize,
    output: *mut T,
    count: usize,
) {
    unsafe {
        let total = sum_of(count, |index| {
            let difference = at(first, first_stride, index) - at(second, second_stride, index);
            difference * difference
        });
        put(output, 1, 0, total);
    }
}

/// Counts sign changes until `wanted` are found; answers the place after the last one and how many.
extern "C" fn zero_crossings<T: Real>(
    input: *const T,
    stride: isize,
    wanted: usize,
    place: *mut usize,
    crossings: *mut usize,
    count: usize,
) {
    let (mut found, mut last) = (0, 0);
    unsafe {
        let mut positive = count > 0 && at(input, stride, 0) >= T::ZERO;
        for index in 1..count {
            if found == wanted {
                break;
            }
            let value = at(input, stride, index);
            if (value >= T::ZERO) != positive {
                positive = !positive;
                found += 1;
                last = (index as isize * stride) as usize;
            }
        }
        put(place, 1, 0, last);
        put(crossings, 1, 0, found);
    }
}

/// Registers the reductions.
pub(super) fn register(registry: &mut Registry) {
    both!(registry,
        "vDSP_sve" => sum, "vDSP_svemg" => sum_of_magnitudes, "vDSP_svesq" => sum_of_squares,
        "vDSP_svs" => sum_of_signed_squares, "vDSP_meanv" => mean, "vDSP_meamgv" => mean_magnitude,
        "vDSP_measqv" => mean_square, "vDSP_mvessq" => mean_signed_square, "vDSP_rmsqv" => root_mean_square,
        "vDSP_sve_svesq" => sum_and_squares, "vDSP_normalize" => normalize, "vDSP_dotpr" => dot_product,
        "vDSP_dotpr2" => two_dot_products, "vDSP_distancesq" => distance_squared, "vDSP_nzcros" => zero_crossings,
    );
    macro_rules! extremes {
        ($($name:literal, $place_name:literal => $sign:literal, $magnitude:literal;)*) => {$(
            registry.function(concat!("vDSP_", $name), extreme_value::<f32, $sign, $magnitude> as usize);
            registry.function(concat!("vDSP_", $name, "D"), extreme_value::<f64, $sign, $magnitude> as usize);
            registry.function(concat!("vDSP_", $place_name), extreme_place::<f32, $sign, $magnitude> as usize);
            registry.function(concat!("vDSP_", $place_name, "D"), extreme_place::<f64, $sign, $magnitude> as usize);
        )*};
    }
    extremes! {
        "maxv", "maxvi" => 1, false;
        "maxmgv", "maxmgvi" => 1, true;
        "minv", "minvi" => -1, false;
        "minmgv", "minmgvi" => -1, true;
    }
}
