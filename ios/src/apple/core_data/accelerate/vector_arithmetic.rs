//! vDSP's element by element arithmetic on real vectors, in float, double and whole numbers.
//!
//! Used by `super::register`. Uses `super::samples`.
//!
//! Apple's order for subtraction and division is the subtracted or dividing vector first.
//!
//! Main parts, in order: one and two vector operations, operations with a single number, three and
//! four vector sums of products, mixing and polynomials, whole-number vectors, and `register`.

use super::samples::{at, generate, map1, map2, map3, put, Real};
use crate::loader::symbols::Registry;

/// Makes `name(input, stride, output, stride, count)` from the work on one element.
macro_rules! each_one {
    ($($name:ident: $value:ident => $body:expr;)*) => {$(
        extern "C" fn $name<T: Real>(input: *const T, input_stride: isize, output: *mut T, output_stride: isize,
            count: usize)
        {
            unsafe { map1(input, input_stride, output, output_stride, count, |$value: T| $body) }
        }
    )*};
}

/// Makes `name(first, stride, second, stride, output, stride, count)`.
macro_rules! each_pair {
    ($($name:ident: ($first:ident, $second:ident) => $body:expr;)*) => {$(
        extern "C" fn $name<T: Real>(first: *const T, first_stride: isize, second: *const T, second_stride: isize,
            output: *mut T, output_stride: isize, count: usize)
        {
            unsafe {
                map2(first, first_stride, second, second_stride, output, output_stride, count,
                    |$first: T, $second: T| $body)
            }
        }
    )*};
}

/// Makes `name(input, stride, scalar, output, stride, count)` with a number passed by address.
macro_rules! with_scalar {
    ($($name:ident: ($value:ident, $scalar:ident) => $body:expr;)*) => {$(
        extern "C" fn $name<T: Real>(input: *const T, input_stride: isize, scalar: *const T, output: *mut T,
            output_stride: isize, count: usize)
        {
            unsafe {
                let $scalar = at(scalar, 1, 0);
                map1(input, input_stride, output, output_stride, count, |$value: T| $body)
            }
        }
    )*};
}

/// Makes `name(three vectors and their strides, output, stride, count)`.
macro_rules! each_triple {
    ($($name:ident: ($first:ident, $second:ident, $third:ident) => $body:expr;)*) => {$(
        extern "C" fn $name<T: Real>(first: *const T, first_stride: isize, second: *const T, second_stride: isize,
            third: *const T, third_stride: isize, output: *mut T, output_stride: isize, count: usize)
        {
            unsafe {
                map3((first, first_stride), (second, second_stride), (third, third_stride), (output, output_stride),
                    count, |$first: T, $second: T, $third: T| $body)
            }
        }
    )*};
}

/// Makes `name(four vectors and their strides, output, stride, count)`.
macro_rules! each_four {
    ($($name:ident: ($first:ident, $second:ident, $third:ident, $fourth:ident) => $body:expr;)*) => {$(
        extern "C" fn $name<T: Real>(first: *const T, first_stride: isize, second: *const T, second_stride: isize,
            third: *const T, third_stride: isize, fourth: *const T, fourth_stride: isize, output: *mut T,
            output_stride: isize, count: usize)
        {
            unsafe {
                generate(output, output_stride, count, |index| {
                    let $first = at(first, first_stride, index);
                    let $second = at(second, second_stride, index);
                    let $third = at(third, third_stride, index);
                    let $fourth = at(fourth, fourth_stride, index);
                    $body
                })
            }
        }
    )*};
}

each_one! {
    absolute: value => value.abs();
    negative_absolute: value => -value.abs();
    negate: value => -value;
    square: value => value * value;
    signed_square: value => value * value.abs();
    fraction: value => value - value.trunc();
}

each_pair! {
    add: (first, second) => first + second;
    subtract: (subtracted, from) => from - subtracted;
    multiply: (first, second) => first * second;
    divide: (divisor, dividend) => dividend / divisor;
    maximum: (first, second) => first.larger(second);
    minimum: (first, second) => first.smaller(second);
    maximum_magnitude: (first, second) => first.abs().larger(second.abs());
    minimum_magnitude: (first, second) => first.abs().smaller(second.abs());
    distance: (first, second) => first.hypot(second);
}

with_scalar! {
    scalar_add: (value, scalar) => value + scalar;
    scalar_divide: (value, scalar) => value / scalar;
    scalar_multiply: (value, scalar) => value * scalar;
}

each_triple! {
    add_multiply: (first, second, factor) => (first + second) * factor;
    subtract_multiply: (first, second, factor) => (first - second) * factor;
    multiply_add: (first, second, added) => first * second + added;
    multiply_subtract: (first, second, subtracted) => first * second - subtracted;
}

each_four! {
    add_add_multiply: (first, second, third, fourth) => (first + second) * (third + fourth);
    subtract_subtract_multiply: (first, second, third, fourth) => (first - second) * (third - fourth);
    add_subtract_multiply: (first, second, third, fourth) => (first + second) * (third - fourth);
    multiply_multiply_add: (first, second, third, fourth) => first * second + third * fourth;
    multiply_multiply_subtract: (first, second, third, fourth) => first * second - third * fourth;
    pythagoras: (first, second, third, fourth) => (first - third).hypot(second - fourth);
}

/// `output = scalar / input`.
extern "C" fn scalar_over<T: Real>(
    scalar: *const T,
    input: *const T,
    input_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let scalar = at(scalar, 1, 0);
        map1(input, input_stride, output, output_stride, count, |value: T| {
            scalar / value
        })
    }
}

/// `output = (first + second) * scalar`, or with `-` when `SIGN` is negative.
extern "C" fn add_scale<T: Real, const SIGN: i8>(
    first: *const T,
    first_stride: isize,
    second: *const T,
    second_stride: isize,
    scalar: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let scalar = at(scalar, 1, 0);
        map2(
            first,
            first_stride,
            second,
            second_stride,
            output,
            output_stride,
            count,
            |first: T, second: T| {
                let second = if SIGN < 0 { -second } else { second };
                (first + second) * scalar
            },
        )
    }
}

/// `output = input * factor + added`, both numbers passed by address.
extern "C" fn scale_offset<T: Real>(
    input: *const T,
    input_stride: isize,
    factor: *const T,
    added: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let (factor, added) = (at(factor, 1, 0), at(added, 1, 0));
        map1(input, input_stride, output, output_stride, count, |value: T| {
            value * factor + added
        })
    }
}

/// `output = input * factor + added` with a vector added.
extern "C" fn scale_add<T: Real, const SIGN: i8>(
    input: *const T,
    input_stride: isize,
    factor: *const T,
    added: *const T,
    added_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let factor = at(factor, 1, 0);
        map2(
            input,
            input_stride,
            added,
            added_stride,
            output,
            output_stride,
            count,
            |value: T, added: T| {
                let added = if SIGN < 0 { -added } else { added };
                value * factor + added
            },
        )
    }
}

/// `output = first * first_factor + second * second_factor`.
extern "C" fn scale_scale_add<T: Real>(
    first: *const T,
    first_stride: isize,
    first_factor: *const T,
    second: *const T,
    second_stride: isize,
    second_factor: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let (first_factor, second_factor) = (at(first_factor, 1, 0), at(second_factor, 1, 0));
        map2(
            first,
            first_stride,
            second,
            second_stride,
            output,
            output_stride,
            count,
            |first: T, second: T| first * first_factor + second * second_factor,
        )
    }
}

/// `output = first * second + scalar`.
extern "C" fn multiply_add_scalar<T: Real>(
    first: *const T,
    first_stride: isize,
    second: *const T,
    second_stride: isize,
    scalar: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let scalar = at(scalar, 1, 0);
        map2(
            first,
            first_stride,
            second,
            second_stride,
            output,
            output_stride,
            count,
            |first: T, second: T| first * second + scalar,
        )
    }
}

/// `output = first + scalar * (second - first)`.
extern "C" fn interpolate<T: Real>(
    first: *const T,
    first_stride: isize,
    second: *const T,
    second_stride: isize,
    scalar: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let scalar = at(scalar, 1, 0);
        map2(
            first,
            first_stride,
            second,
            second_stride,
            output,
            output_stride,
            count,
            |first: T, second: T| first + scalar * (second - first),
        )
    }
}

/// A cross-fade from the first vector to the second over the whole length.
extern "C" fn taper_merge<T: Real>(
    first: *const T,
    first_stride: isize,
    second: *const T,
    second_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    let span = T::from_double(count.saturating_sub(1).max(1) as f64);
    unsafe {
        generate(output, output_stride, count, |index| {
            let start = at(first, first_stride, index);
            let end = at(second, second_stride, index);
            start + T::from_double(index as f64) / span * (end - start)
        })
    }
}

/// A polynomial of the given degree at every input; the first coefficient is the highest power.
extern "C" fn polynomial<T: Real>(
    coefficients: *const T,
    coefficient_stride: isize,
    input: *const T,
    input_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
    degree: usize,
) {
    unsafe {
        let coefficients = super::samples::gather(coefficients, coefficient_stride, degree + 1);
        map1(input, input_stride, output, output_stride, count, |value: T| {
            coefficients[1..]
                .iter()
                .fold(coefficients[0], |sum, &next| sum * value + next)
        })
    }
}

extern "C" fn swap<T: Real>(first: *mut T, first_stride: isize, second: *mut T, second_stride: isize, count: usize) {
    for index in 0..count {
        unsafe {
            let (one, other) = (at(first, first_stride, index), at(second, second_stride, index));
            put(first, first_stride, index, other);
            put(second, second_stride, index, one);
        }
    }
}

/// The running average of vectors: `output = (output * seen + input) / (seen + 1)`.
extern "C" fn average_in<T: Real>(
    input: *const T,
    input_stride: isize,
    seen: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let seen = at(seen, 1, 0);
        let whole = seen + T::ONE;
        generate(output, output_stride, count, |index| {
            (at(output, output_stride, index) * seen + at(input, input_stride, index)) / whole
        })
    }
}

extern "C" fn add_integers(
    first: *const i32,
    first_stride: isize,
    second: *const i32,
    second_stride: isize,
    output: *mut i32,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        map2(
            first,
            first_stride,
            second,
            second_stride,
            output,
            output_stride,
            count,
            i32::wrapping_add,
        )
    }
}

extern "C" fn divide_integers(
    divisor: *const i32,
    divisor_stride: isize,
    dividend: *const i32,
    dividend_stride: isize,
    output: *mut i32,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        map2(
            divisor,
            divisor_stride,
            dividend,
            dividend_stride,
            output,
            output_stride,
            count,
            |divisor: i32, dividend: i32| dividend.checked_div(divisor).unwrap_or(0),
        )
    }
}

extern "C" fn add_integer(
    input: *const i32,
    input_stride: isize,
    scalar: *const i32,
    output: *mut i32,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let scalar = at(scalar, 1, 0);
        map1(input, input_stride, output, output_stride, count, |value: i32| {
            value.wrapping_add(scalar)
        })
    }
}

extern "C" fn divide_by_integer(
    input: *const i32,
    input_stride: isize,
    scalar: *const i32,
    output: *mut i32,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let scalar = at(scalar, 1, 0);
        map1(input, input_stride, output, output_stride, count, |value: i32| {
            value.checked_div(scalar).unwrap_or(0)
        })
    }
}

extern "C" fn absolute_integers(
    input: *const i32,
    input_stride: isize,
    output: *mut i32,
    output_stride: isize,
    count: usize,
) {
    unsafe { map1(input, input_stride, output, output_stride, count, i32::wrapping_abs) }
}

/// Registers the arithmetic functions.
pub(super) fn register(registry: &mut Registry) {
    both!(registry,
        "vDSP_vabs" => absolute, "vDSP_vnabs" => negative_absolute, "vDSP_vneg" => negate, "vDSP_vsq" => square,
        "vDSP_vssq" => signed_square, "vDSP_vfrac" => fraction, "vDSP_vadd" => add, "vDSP_vsub" => subtract,
        "vDSP_vmul" => multiply, "vDSP_vdiv" => divide, "vDSP_vmax" => maximum, "vDSP_vmin" => minimum,
        "vDSP_vmaxmg" => maximum_magnitude, "vDSP_vminmg" => minimum_magnitude, "vDSP_vdist" => distance,
        "vDSP_vsadd" => scalar_add, "vDSP_vsdiv" => scalar_divide, "vDSP_vsmul" => scalar_multiply,
        "vDSP_svdiv" => scalar_over, "vDSP_vam" => add_multiply, "vDSP_vsbm" => subtract_multiply,
        "vDSP_vma" => multiply_add, "vDSP_vmsb" => multiply_subtract, "vDSP_vaam" => add_add_multiply,
        "vDSP_vsbsbm" => subtract_subtract_multiply, "vDSP_vasbm" => add_subtract_multiply,
        "vDSP_vmma" => multiply_multiply_add, "vDSP_vmmsb" => multiply_multiply_subtract,
        "vDSP_vpythg" => pythagoras, "vDSP_vsmsa" => scale_offset, "vDSP_vsmsma" => scale_scale_add,
        "vDSP_vmsa" => multiply_add_scalar, "vDSP_vintb" => interpolate, "vDSP_vtmerg" => taper_merge,
        "vDSP_vpoly" => polynomial, "vDSP_vswap" => swap, "vDSP_vavlin" => average_in,
    );
    registry.function("vDSP_vasm", add_scale::<f32, 1> as usize);
    registry.function("vDSP_vasmD", add_scale::<f64, 1> as usize);
    registry.function("vDSP_vsbsm", add_scale::<f32, -1> as usize);
    registry.function("vDSP_vsbsmD", add_scale::<f64, -1> as usize);
    registry.function("vDSP_vsma", scale_add::<f32, 1> as usize);
    registry.function("vDSP_vsmaD", scale_add::<f64, 1> as usize);
    registry.function("vDSP_vsmsb", scale_add::<f32, -1> as usize);
    registry.function("vDSP_vsmsbD", scale_add::<f64, -1> as usize);
    registry.function("vDSP_vaddi", add_integers as usize);
    registry.function("vDSP_vdivi", divide_integers as usize);
    registry.function("vDSP_vsaddi", add_integer as usize);
    registry.function("vDSP_vsdivi", divide_by_integer as usize);
    registry.function("vDSP_vabsi", absolute_integers as usize);
}
