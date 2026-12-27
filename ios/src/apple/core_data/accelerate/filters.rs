//! vDSP's finite filters: convolution, decimation, the two-pole difference equation and image filters.
//!
//! Used by `super::register`. Uses `super::samples` and `super::vector_reductions`.
//!
//! Main parts, in order: convolution and decimation (real and complex), `deq22`, two-dimensional
//! filters, the Wiener-Levinson solver, and `register`.

use super::samples::{at, gather, put, Complex, Real, Split};
use super::vector_reductions::dot;
use crate::loader::symbols::Registry;

/// Convolution when `filter_stride` runs backward, correlation when it runs forward.
extern "C" fn convolve<T: Real>(
    input: *const T,
    input_stride: isize,
    filter: *const T,
    filter_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
    taps: usize,
) {
    if count == 0 {
        return;
    }
    unsafe {
        let signal = gather(input, input_stride, count + taps.saturating_sub(1));
        let filter = gather(filter, filter_stride, taps);
        for index in 0..count {
            let value = dot(signal.as_ptr().add(index), 1, filter.as_ptr(), 1, taps);
            put(output, output_stride, index, value);
        }
    }
}

/// Every `factor`th value of the correlation with the filter.
extern "C" fn decimate<T: Real>(
    input: *const T,
    factor: isize,
    filter: *const T,
    output: *mut T,
    count: usize,
    taps: usize,
) {
    for index in 0..count {
        unsafe {
            let value = dot(input.offset(index as isize * factor), 1, filter, 1, taps);
            put(output, 1, index, value);
        }
    }
}

extern "C" fn convolve_complex<T: Real>(
    input: *const Split<T>,
    input_stride: isize,
    filter: *const Split<T>,
    filter_stride: isize,
    output: *const Split<T>,
    output_stride: isize,
    count: usize,
    taps: usize,
) {
    if count == 0 {
        return;
    }
    unsafe {
        let (input, filter, output) = (*input, *filter, *output);
        let signal: Vec<Complex<T>> = (0..count + taps.saturating_sub(1))
            .map(|step| input.get(input_stride, step))
            .collect();
        let filter: Vec<Complex<T>> = (0..taps).map(|step| filter.get(filter_stride, step)).collect();
        for index in 0..count {
            let value = signal[index..]
                .iter()
                .zip(&filter)
                .fold(Complex::ZERO, |sum, (&one, &two)| sum + one * two);
            output.set(output_stride, index, value);
        }
    }
}

/// Decimation of a complex signal with a real filter.
extern "C" fn decimate_complex_real<T: Real>(
    input: *const Split<T>,
    factor: isize,
    filter: *const T,
    output: *const Split<T>,
    count: usize,
    taps: usize,
) {
    for index in 0..count {
        unsafe {
            let start = (*input).shifted(index as isize * factor);
            let value = Complex::new(
                dot(start.real, 1, filter, 1, taps),
                dot(start.imaginary, 1, filter, 1, taps),
            );
            (*output).set(1, index, value);
        }
    }
}

/// Decimation of a complex signal with a complex filter.
extern "C" fn decimate_complex<T: Real>(
    input: *const Split<T>,
    factor: isize,
    filter: *const Split<T>,
    output: *const Split<T>,
    count: usize,
    taps: usize,
) {
    for index in 0..count {
        unsafe {
            let (start, filter) = ((*input).shifted(index as isize * factor), *filter);
            let value = (0..taps).fold(Complex::ZERO, |sum, tap| sum + start.get(1, tap) * filter.get(1, tap));
            (*output).set(1, index, value);
        }
    }
}

/// Two poles and two zeros: elements 0 and 1 of input and output are the history.
extern "C" fn difference_equation<T: Real>(
    input: *const T,
    input_stride: isize,
    coefficients: *const T,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    unsafe {
        let [first, second, third, fourth, fifth] = [0, 1, 2, 3, 4].map(|element| at(coefficients, 1, element));
        for index in 2..count + 2 {
            let value = at(input, input_stride, index) * first
                + at(input, input_stride, index - 1) * second
                + at(input, input_stride, index - 2) * third
                - at(output, output_stride, index - 1) * fourth
                - at(output, output_stride, index - 2) * fifth;
            put(output, output_stride, index, value);
        }
    }
}

/// Filters an image with an odd-sized kernel; pixels the kernel cannot cover become zero.
unsafe fn filter_image<T: Real>(
    input: *const T,
    rows: usize,
    columns: usize,
    kernel: *const T,
    output: *mut T,
    kernel_rows: usize,
    kernel_columns: usize,
) {
    let image = gather(input, 1, rows * columns);
    let kernel = gather(kernel, 1, kernel_rows * kernel_columns);
    let (above, left) = (kernel_rows / 2, kernel_columns / 2);
    for row in 0..rows {
        for column in 0..columns {
            let fits = row >= above
                && column >= left
                && row + (kernel_rows - above) <= rows
                && column + (kernel_columns - left) <= columns;
            let value = if fits {
                (0..kernel_rows)
                    .map(|line| {
                        let start = (row - above + line) * columns + column - left;
                        dot(
                            image.as_ptr().add(start),
                            1,
                            kernel.as_ptr().add(line * kernel_columns),
                            1,
                            kernel_columns,
                        )
                    })
                    .sum()
            } else {
                T::ZERO
            };
            put(output, 1, row * columns + column, value);
        }
    }
}

extern "C" fn filter_three<T: Real>(input: *const T, rows: usize, columns: usize, kernel: *const T, output: *mut T) {
    unsafe { filter_image(input, rows, columns, kernel, output, 3, 3) }
}

extern "C" fn filter_five<T: Real>(input: *const T, rows: usize, columns: usize, kernel: *const T, output: *mut T) {
    unsafe { filter_image(input, rows, columns, kernel, output, 5, 5) }
}

extern "C" fn filter_any<T: Real>(
    input: *const T,
    rows: usize,
    columns: usize,
    kernel: *const T,
    output: *mut T,
    kernel_rows: usize,
    kernel_columns: usize,
) {
    if kernel_rows == 0 || kernel_columns == 0 {
        return;
    }
    unsafe { filter_image(input, rows, columns, kernel, output, kernel_rows, kernel_columns) }
}

/// Levinson's recursion for the Toeplitz system given by an autocorrelation.
///
/// `filter` solves it for the cross-correlation and `predictor` is the prediction error filter.
/// `error` is 0 on success, or the order at which the matrix stopped being positive.
extern "C" fn wiener<T: Real>(
    length: usize,
    autocorrelation: *const T,
    crosscorrelation: *const T,
    filter: *mut T,
    predictor: *mut T,
    _flag: i32,
    error: *mut i32,
) {
    if length == 0 {
        return;
    }
    unsafe {
        let auto: Vec<f64> = gather(autocorrelation, 1, length).into_iter().map(T::double).collect();
        let cross: Vec<f64> = gather(crosscorrelation, 1, length).into_iter().map(T::double).collect();
        let mut solution = vec![0.0; length];
        let mut prediction = vec![0.0; length];
        let mut power = auto[0];
        let mut status = 0;
        prediction[0] = 1.0;
        if power > 0.0 {
            solution[0] = cross[0] / power;
        } else {
            status = 1;
        }
        for order in 1..length {
            if status != 0 {
                break;
            }
            let reflection = -(0..order).map(|i| prediction[i] * auto[order - i]).sum::<f64>() / power;
            let before = prediction.clone();
            for i in 1..=order {
                prediction[i] = before[i] + reflection * before[order - i];
            }
            power *= 1.0 - reflection * reflection;
            if power <= 0.0 {
                status = order as i32 + 1;
                break;
            }
            let missing = cross[order] - (0..order).map(|i| solution[i] * auto[order - i]).sum::<f64>();
            let step = missing / power;
            for i in 0..=order {
                solution[i] += step * prediction[order - i];
            }
        }
        for index in 0..length {
            put(filter, 1, index, T::from_double(solution[index]));
            put(predictor, 1, index, T::from_double(prediction[index]));
        }
        if !error.is_null() {
            put(error, 1, 0, status);
        }
    }
}

/// Registers the filters.
pub(super) fn register(registry: &mut Registry) {
    both!(registry,
        "vDSP_conv" => convolve, "vDSP_desamp" => decimate, "vDSP_zconv" => convolve_complex,
        "vDSP_zrdesamp" => decimate_complex_real, "vDSP_zdesamp" => decimate_complex,
        "vDSP_deq22" => difference_equation, "vDSP_f3x3" => filter_three, "vDSP_f5x5" => filter_five,
        "vDSP_imgfir" => filter_any, "vDSP_wiener" => wiener,
    );
}
