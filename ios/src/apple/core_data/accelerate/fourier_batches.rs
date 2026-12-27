//! vDSP's two-dimensional FFTs, and the small fixed-size transforms of 16 and 32 points.
//!
//! Used by `super::register`. Uses `super::fourier`, `super::fourier_calls` and `super::samples`.
//!
//! The real 2D transform keeps vDSP's packing: the first packed column holds the column of zero
//! frequency in its real parts and the half-rate column in its imaginary parts, each packed like a
//! one-dimensional real transform, read down the rows.
//!
//! Main parts, in order: the complex and real two-dimensional transforms, their C entry points, the
//! fixed-size transforms, and `register`.

use super::fourier::{Block, Plan};
use super::fourier_calls::{transform, FftSetup, Kind, Line, INVERSE};
use super::samples::{at, put, Real, Split};
use crate::loader::symbols::Registry;

/// The shape of a two-dimensional block: `width` numbers per row, `height` rows.
#[derive(Clone, Copy)]
struct Shape {
    width_stages: usize,
    height_stages: usize,
}

impl Shape {
    /// Complex pairs per packed row.
    fn pairs(self, kind: Kind) -> usize {
        match kind {
            Kind::Complex => 1 << self.width_stages,
            Kind::Real => (1 << self.width_stages) / 2,
        }
    }

    fn rows(self) -> usize {
        1 << self.height_stages
    }
}

/// The two strides of a block: between elements of a row, and between rows.
#[derive(Clone, Copy)]
struct Strides {
    element: isize,
    row: isize,
}

impl Strides {
    /// A row stride of 0 means the rows follow each other.
    fn new(element: isize, row: isize, pairs: usize) -> Strides {
        let row = if row == 0 { element * pairs as isize } else { row };
        Strides { element, row }
    }
}

/// Transforms one packed real column whose values are real numbers, or unpacks it again.
fn real_column<T: Real>(plan: &Plan<T>, values: &mut [T], inverse: bool) {
    let height = values.len();
    if height < 2 {
        return;
    }
    let half = height / 2;
    let mut real = vec![T::ZERO; height];
    let mut imaginary = vec![T::ZERO; height];
    if inverse {
        real[0] = values[0];
        real[half] = values[1];
        for bin in 1..half {
            (real[bin], imaginary[bin]) = (values[2 * bin], values[2 * bin + 1]);
            (real[height - bin], imaginary[height - bin]) = (values[2 * bin], -values[2 * bin + 1]);
        }
        plan.complex(&mut real, &mut imaginary, true);
        values.copy_from_slice(&real);
    } else {
        real.copy_from_slice(values);
        plan.complex(&mut real, &mut imaginary, false);
        values[0] = real[0];
        values[1] = real[half];
        for bin in 1..half {
            (values[2 * bin], values[2 * bin + 1]) = (real[bin], imaginary[bin]);
        }
    }
}

/// The column passes of a two-dimensional transform.
unsafe fn columns<T: Real>(
    plan: &Plan<T>,
    values: Split<T>,
    strides: Strides,
    shape: Shape,
    kind: Kind,
    inverse: bool,
) {
    let (pairs, rows) = (shape.pairs(kind), shape.rows());
    for column in 0..pairs {
        let start = values.shifted(column as isize * strides.element);
        let mut block = Block::read(start, strides.row, rows);
        if kind == Kind::Real && column == 0 {
            real_column(plan, &mut block.real, inverse);
            real_column(plan, &mut block.imaginary, inverse);
        } else {
            plan.complex(&mut block.real, &mut block.imaginary, inverse);
        }
        block.write(start, strides.row);
    }
}

unsafe fn two_dimensions<T: Real>(
    setup: *const FftSetup<T>,
    source: (Split<T>, Strides),
    target: (Split<T>, Strides),
    shape: Shape,
    direction: i32,
    kind: Kind,
) {
    let largest = shape.width_stages.max(shape.height_stages);
    let Some(plan) = setup.as_ref().and_then(|setup| setup.plan(1, largest)) else {
        return;
    };
    let (pairs, rows) = (shape.pairs(kind), shape.rows());
    if pairs == 0 {
        return;
    }
    let inverse = direction == INVERSE;
    // The rows go from the source to the target first, whichever pass comes first.
    if source.0.real != target.0.real || source.0.imaginary != target.0.imaginary {
        for row in 0..rows as isize {
            let block = Block::read(source.0.shifted(row * source.1.row), source.1.element, pairs);
            block.write(target.0.shifted(row * target.1.row), target.1.element);
        }
    }
    let (values, strides) = target;
    if inverse {
        columns(plan, values, strides, shape, kind, true);
    }
    for row in 0..rows as isize {
        let line = Line {
            start: values.shifted(row * strides.row),
            stride: strides.element,
        };
        transform(setup, line, line, 1, shape.width_stages, direction, kind);
    }
    if !inverse {
        columns(plan, values, strides, shape, kind, false);
    }
}

fn kind_of(real: bool) -> Kind {
    if real {
        Kind::Real
    } else {
        Kind::Complex
    }
}

/// `fft2d_zip` and `fft2d_zrip`.
extern "C" fn in_place<T: Real, const REAL: bool>(
    setup: *const FftSetup<T>,
    values: *const Split<T>,
    element_stride: isize,
    row_stride: isize,
    width_stages: usize,
    height_stages: usize,
    direction: i32,
) {
    let shape = Shape {
        width_stages,
        height_stages,
    };
    let kind = kind_of(REAL);
    let strides = Strides::new(element_stride, row_stride, shape.pairs(kind));
    unsafe { two_dimensions(setup, (*values, strides), (*values, strides), shape, direction, kind) }
}

extern "C" fn in_place_buffered<T: Real, const REAL: bool>(
    setup: *const FftSetup<T>,
    values: *const Split<T>,
    element_stride: isize,
    row_stride: isize,
    _buffer: *const Split<T>,
    width_stages: usize,
    height_stages: usize,
    direction: i32,
) {
    in_place::<T, REAL>(
        setup,
        values,
        element_stride,
        row_stride,
        width_stages,
        height_stages,
        direction,
    );
}

/// `fft2d_zop` and `fft2d_zrop`.
extern "C" fn out_of_place<T: Real, const REAL: bool>(
    setup: *const FftSetup<T>,
    input: *const Split<T>,
    input_element_stride: isize,
    input_row_stride: isize,
    output: *const Split<T>,
    output_element_stride: isize,
    output_row_stride: isize,
    width_stages: usize,
    height_stages: usize,
    direction: i32,
) {
    let shape = Shape {
        width_stages,
        height_stages,
    };
    let kind = kind_of(REAL);
    let from = Strides::new(input_element_stride, input_row_stride, shape.pairs(kind));
    let to = Strides::new(output_element_stride, output_row_stride, shape.pairs(kind));
    unsafe { two_dimensions(setup, (*input, from), (*output, to), shape, direction, kind) }
}

extern "C" fn out_of_place_buffered<T: Real, const REAL: bool>(
    setup: *const FftSetup<T>,
    input: *const Split<T>,
    input_element_stride: isize,
    input_row_stride: isize,
    output: *const Split<T>,
    output_element_stride: isize,
    output_row_stride: isize,
    _buffer: *const Split<T>,
    width_stages: usize,
    height_stages: usize,
    direction: i32,
) {
    out_of_place::<T, REAL>(
        setup,
        input,
        input_element_stride,
        input_row_stride,
        output,
        output_element_stride,
        output_row_stride,
        width_stages,
        height_stages,
        direction,
    );
}

fn small_transform(real: &mut [f32], imaginary: &mut [f32], direction: i32) {
    Plan::new(real.len()).complex(real, imaginary, direction == INVERSE);
}

/// `FFT16_copv` and `FFT32_copv`: interleaved complex numbers in and out.
extern "C" fn small_interleaved<const POINTS: usize>(output: *mut f32, input: *const f32, direction: i32) {
    unsafe {
        let mut real: Vec<f32> = (0..POINTS).map(|bin| at(input, 2, bin)).collect();
        let mut imaginary: Vec<f32> = (0..POINTS).map(|bin| at(input.add(1), 2, bin)).collect();
        small_transform(&mut real, &mut imaginary, direction);
        for bin in 0..POINTS {
            put(output, 2, bin, real[bin]);
            put(output.add(1), 2, bin, imaginary[bin]);
        }
    }
}

/// `FFT16_zopv` and `FFT32_zopv`: split complex numbers in and out.
extern "C" fn small_split<const POINTS: usize>(
    output_real: *mut f32,
    output_imaginary: *mut f32,
    input_real: *const f32,
    input_imaginary: *const f32,
    direction: i32,
) {
    unsafe {
        let mut real = super::samples::gather(input_real, 1, POINTS);
        let mut imaginary = super::samples::gather(input_imaginary, 1, POINTS);
        small_transform(&mut real, &mut imaginary, direction);
        super::samples::scatter(&real, output_real, 1);
        super::samples::scatter(&imaginary, output_imaginary, 1);
    }
}

/// Registers the two-dimensional and fixed-size transforms.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! precision {
        ($kind:ty, $ending:literal) => {
            registry.function(
                concat!("vDSP_fft2d_zip", $ending),
                in_place::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_fft2d_zrip", $ending),
                in_place::<$kind, true> as usize,
            );
            registry.function(
                concat!("vDSP_fft2d_zipt", $ending),
                in_place_buffered::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_fft2d_zript", $ending),
                in_place_buffered::<$kind, true> as usize,
            );
            registry.function(
                concat!("vDSP_fft2d_zop", $ending),
                out_of_place::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_fft2d_zrop", $ending),
                out_of_place::<$kind, true> as usize,
            );
            registry.function(
                concat!("vDSP_fft2d_zopt", $ending),
                out_of_place_buffered::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_fft2d_zropt", $ending),
                out_of_place_buffered::<$kind, true> as usize,
            );
        };
    }
    precision!(f32, "");
    precision!(f64, "D");
    registry.function("vDSP_FFT16_copv", small_interleaved::<16> as usize);
    registry.function("vDSP_FFT32_copv", small_interleaved::<32> as usize);
    registry.function("vDSP_FFT16_zopv", small_split::<16> as usize);
    registry.function("vDSP_FFT32_zopv", small_split::<32> as usize);
}
