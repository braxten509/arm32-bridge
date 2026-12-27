//! vDSP's arithmetic on split complex vectors, their spectra, and the interleaved conversions.
//!
//! Used by `super::register`; `super::matrix` and `super::filters` share the complex layout.
//! Uses `super::samples`.
//!
//! Main parts, in order: element by element operations, scalar and real operands, dot products,
//! spectra, interleaved and split conversions, and `register`.

use super::samples::{at, generate, put, Complex, Real, Split};
use crate::loader::symbols::Registry;

/// Writes `value(n)` into each element of a split vector.
unsafe fn fill_split<T: Real>(
    output: *const Split<T>,
    stride: isize,
    count: usize,
    value: impl Fn(usize) -> Complex<T>,
) {
    let output = *output;
    for index in 0..count {
        output.set(stride, index, value(index));
    }
}

/// Makes `name(split, stride, split, stride, split, stride, count)`.
macro_rules! complex_pair {
    ($($name:ident: ($first:ident, $second:ident) => $body:expr;)*) => {$(
        extern "C" fn $name<T: Real>(first: *const Split<T>, first_stride: isize, second: *const Split<T>,
            second_stride: isize, output: *const Split<T>, output_stride: isize, count: usize)
        {
            unsafe {
                let (first, second) = (*first, *second);
                fill_split(output, output_stride, count, |index| {
                    let $first = first.get(first_stride, index);
                    let $second = second.get(second_stride, index);
                    $body
                })
            }
        }
    )*};
}

complex_pair! {
    add: (first, second) => first + second;
    subtract: (first, second) => first - second;
    conjugate_multiply: (first, second) => first.conjugate() * second;
}

/// `conjugate` -1 multiplies by the conjugate of the first vector.
extern "C" fn multiply<T: Real>(
    first: *const Split<T>,
    first_stride: isize,
    second: *const Split<T>,
    second_stride: isize,
    output: *const Split<T>,
    output_stride: isize,
    count: usize,
    conjugate: i32,
) {
    unsafe {
        let (first, second) = (*first, *second);
        fill_split(output, output_stride, count, |index| {
            let value = first.get(first_stride, index);
            let value = if conjugate < 0 { value.conjugate() } else { value };
            value * second.get(second_stride, index)
        })
    }
}

extern "C" fn divide<T: Real>(
    divisor: *const Split<T>,
    divisor_stride: isize,
    dividend: *const Split<T>,
    dividend_stride: isize,
    output: *const Split<T>,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let (divisor, dividend) = (*divisor, *dividend);
        fill_split(output, output_stride, count, |index| {
            dividend.get(dividend_stride, index) / divisor.get(divisor_stride, index)
        })
    }
}

/// Makes `name(split, stride, split, stride, count)`.
macro_rules! complex_one {
    ($($name:ident: $value:ident => $body:expr;)*) => {$(
        extern "C" fn $name<T: Real>(input: *const Split<T>, input_stride: isize, output: *const Split<T>,
            output_stride: isize, count: usize)
        {
            unsafe {
                let input = *input;
                fill_split(output, output_stride, count, |index| {
                    let $value = input.get(input_stride, index);
                    $body
                })
            }
        }
    )*};
}

complex_one! {
    conjugate: value => value.conjugate();
    negate: value => -value;
    move_over: value => value;
}

/// Makes `name(split, stride, real output, stride, count)`.
macro_rules! complex_to_real {
    ($($name:ident: $value:ident => $body:expr;)*) => {$(
        extern "C" fn $name<T: Real>(input: *const Split<T>, input_stride: isize, output: *mut T,
            output_stride: isize, count: usize)
        {
            unsafe {
                let input = *input;
                generate(output, output_stride, count, |index| {
                    let $value = input.get(input_stride, index);
                    $body
                })
            }
        }
    )*};
}

complex_to_real! {
    magnitudes: value => value.magnitude();
    powers: value => value.power();
    phases: value => value.imaginary.atan2(value.real);
}

extern "C" fn powers_added<T: Real>(
    input: *const Split<T>,
    input_stride: isize,
    added: *const T,
    added_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let input = *input;
        generate(output, output_stride, count, |index| {
            input.get(input_stride, index).power() + at(added, added_stride, index)
        })
    }
}

/// Makes `name(split, stride, real vector, stride, split output, stride, count)`.
macro_rules! complex_real {
    ($($name:ident: ($value:ident, $real:ident) => $body:expr;)*) => {$(
        extern "C" fn $name<T: Real>(input: *const Split<T>, input_stride: isize, other: *const T,
            other_stride: isize, output: *const Split<T>, output_stride: isize, count: usize)
        {
            unsafe {
                let input = *input;
                fill_split(output, output_stride, count, |index| {
                    let $value = input.get(input_stride, index);
                    let $real = at(other, other_stride, index);
                    $body
                })
            }
        }
    )*};
}

complex_real! {
    add_real: (value, real) => Complex::new(value.real + real, value.imaginary);
    subtract_real: (value, real) => Complex::new(value.real - real, value.imaginary);
    multiply_real: (value, real) => value.scaled(real);
    divide_real: (value, real) => Complex::new(value.real / real, value.imaginary / real);
}

extern "C" fn fill<T: Real>(value: *const Split<T>, output: *const Split<T>, output_stride: isize, count: usize) {
    unsafe {
        let value = (*value).get(1, 0);
        fill_split(output, output_stride, count, |_| value)
    }
}

extern "C" fn scalar_multiply<T: Real>(
    input: *const Split<T>,
    input_stride: isize,
    scalar: *const Split<T>,
    output: *const Split<T>,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let (input, scalar) = (*input, (*scalar).get(1, 0));
        fill_split(output, output_stride, count, |index| {
            input.get(input_stride, index) * scalar
        })
    }
}

extern "C" fn scalar_multiply_add<T: Real>(
    input: *const Split<T>,
    input_stride: isize,
    scalar: *const Split<T>,
    added: *const Split<T>,
    added_stride: isize,
    output: *const Split<T>,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let (input, scalar, added) = (*input, (*scalar).get(1, 0), *added);
        fill_split(output, output_stride, count, |index| {
            input.get(input_stride, index) * scalar + added.get(added_stride, index)
        })
    }
}

/// `first * second + added`, conjugating `first` when `CONJUGATE`.
extern "C" fn multiply_add<T: Real, const CONJUGATE: bool>(
    first: *const Split<T>,
    first_stride: isize,
    second: *const Split<T>,
    second_stride: isize,
    added: *const Split<T>,
    added_stride: isize,
    output: *const Split<T>,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let (first, second, added) = (*first, *second, *added);
        fill_split(output, output_stride, count, |index| {
            let value = first.get(first_stride, index);
            let value = if CONJUGATE { value.conjugate() } else { value };
            value * second.get(second_stride, index) + added.get(added_stride, index)
        })
    }
}

extern "C" fn multiply_multiply_add<T: Real>(
    first: *const Split<T>,
    first_stride: isize,
    second: *const Split<T>,
    second_stride: isize,
    third: *const Split<T>,
    third_stride: isize,
    fourth: *const Split<T>,
    fourth_stride: isize,
    added: *const Split<T>,
    added_stride: isize,
    output: *const Split<T>,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let (first, second, third, fourth, added) = (*first, *second, *third, *fourth, *added);
        fill_split(output, output_stride, count, |index| {
            first.get(first_stride, index) * second.get(second_stride, index)
                + third.get(third_stride, index) * fourth.get(fourth_stride, index)
                + added.get(added_stride, index)
        })
    }
}

/// The complex dot product, conjugating the first vector when `CONJUGATE`.
extern "C" fn dot<T: Real, const CONJUGATE: bool>(
    first: *const Split<T>,
    first_stride: isize,
    second: *const Split<T>,
    second_stride: isize,
    output: *const Split<T>,
    count: usize,
) {
    unsafe {
        let (first, second) = (*first, *second);
        let total = (0..count).fold(Complex::ZERO, |sum, index| {
            let value = first.get(first_stride, index);
            let value = if CONJUGATE { value.conjugate() } else { value };
            sum + value * second.get(second_stride, index)
        });
        (*output).set(1, 0, total);
    }
}

extern "C" fn dot_with_real<T: Real>(
    first: *const Split<T>,
    first_stride: isize,
    second: *const T,
    second_stride: isize,
    output: *const Split<T>,
    count: usize,
) {
    unsafe {
        let first = *first;
        let total = (0..count).fold(Complex::ZERO, |sum, index| {
            sum + first.get(first_stride, index).scaled(at(second, second_stride, index))
        });
        (*output).set(1, 0, total);
    }
}

/// Adds the power spectrum of `input` onto `sum`.
extern "C" fn auto_spectrum<T: Real>(input: *const Split<T>, sum: *mut T, count: usize) {
    unsafe {
        let input = *input;
        generate(sum, 1, count, |index| at(sum, 1, index) + input.get(1, index).power())
    }
}

extern "C" fn cross_spectrum<T: Real>(
    first: *const Split<T>,
    second: *const Split<T>,
    sum: *const Split<T>,
    count: usize,
) {
    unsafe {
        let (first, second, total) = (*first, *second, *sum);
        fill_split(sum, 1, count, |index| {
            total.get(1, index) + first.get(1, index).conjugate() * second.get(1, index)
        })
    }
}

/// The coherence of two signals from their power spectra and cross spectrum.
extern "C" fn coherence<T: Real>(
    first_power: *const T,
    second_power: *const T,
    cross: *const Split<T>,
    output: *mut T,
    count: usize,
) {
    unsafe {
        let cross = *cross;
        generate(output, 1, count, |index| {
            cross.get(1, index).power() / (at(first_power, 1, index) * at(second_power, 1, index))
        })
    }
}

/// The transfer function: the cross spectrum over the input's power.
extern "C" fn transfer<T: Real>(power: *const T, cross: *const Split<T>, output: *const Split<T>, count: usize) {
    unsafe {
        let cross = *cross;
        fill_split(output, 1, count, |index| {
            cross.get(1, index).scaled(T::ONE / at(power, 1, index))
        })
    }
}

/// Interleaved pairs to split; the interleaved stride counts single numbers, two per pair.
extern "C" fn to_split<T: Real>(
    interleaved: *const T,
    interleaved_stride: isize,
    split: *const Split<T>,
    split_stride: isize,
    count: usize,
) {
    if interleaved.is_null() || split.is_null() {
        return;
    }
    unsafe {
        let split = *split;
        for index in 0..count {
            let pair = interleaved.offset(index as isize * interleaved_stride);
            split.set(split_stride, index, Complex::new(at(pair, 1, 0), at(pair, 1, 1)));
        }
    }
}

extern "C" fn to_interleaved<T: Real>(
    split: *const Split<T>,
    split_stride: isize,
    interleaved: *mut T,
    interleaved_stride: isize,
    count: usize,
) {
    if interleaved.is_null() || split.is_null() {
        return;
    }
    unsafe {
        let split = *split;
        for index in 0..count {
            let value = split.get(split_stride, index);
            let pair = interleaved.offset(index as isize * interleaved_stride);
            put(pair, 1, 0, value.real);
            put(pair, 1, 1, value.imaginary);
        }
    }
}

/// Registers the complex vector functions.
pub(super) fn register(registry: &mut Registry) {
    both!(registry,
        "vDSP_zvadd" => add, "vDSP_zvsub" => subtract, "vDSP_zvcmul" => conjugate_multiply,
        "vDSP_zvmul" => multiply, "vDSP_zvdiv" => divide, "vDSP_zvconj" => conjugate, "vDSP_zvneg" => negate,
        "vDSP_zvmov" => move_over, "vDSP_zvabs" => magnitudes, "vDSP_zvmags" => powers, "vDSP_zvphas" => phases,
        "vDSP_zvmgsa" => powers_added, "vDSP_zrvadd" => add_real, "vDSP_zrvsub" => subtract_real,
        "vDSP_zrvmul" => multiply_real, "vDSP_zrvdiv" => divide_real, "vDSP_zvfill" => fill,
        "vDSP_zvzsml" => scalar_multiply, "vDSP_zvsma" => scalar_multiply_add,
        "vDSP_zvmmaa" => multiply_multiply_add, "vDSP_zrdotpr" => dot_with_real, "vDSP_zaspec" => auto_spectrum,
        "vDSP_zcspec" => cross_spectrum, "vDSP_zcoher" => coherence, "vDSP_ztrans" => transfer,
        "vDSP_ctoz" => to_split, "vDSP_ztoc" => to_interleaved,
    );
    registry.function("vDSP_zvma", multiply_add::<f32, false> as usize);
    registry.function("vDSP_zvmaD", multiply_add::<f64, false> as usize);
    registry.function("vDSP_zvcma", multiply_add::<f32, true> as usize);
    registry.function("vDSP_zvcmaD", multiply_add::<f64, true> as usize);
    registry.function("vDSP_zdotpr", dot::<f32, false> as usize);
    registry.function("vDSP_zdotprD", dot::<f64, false> as usize);
    registry.function("vDSP_zidotpr", dot::<f32, true> as usize);
    registry.function("vDSP_zidotprD", dot::<f64, true> as usize);
}
