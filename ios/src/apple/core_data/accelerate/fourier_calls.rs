//! vDSP's one-dimensional FFTs: setups, complex and real, in place and out of place, single and many.
//!
//! Used by `super::register`; `super::fourier_batches` shares the setup. Uses `super::fourier` and
//! `super::samples`.
//!
//! The `t` variants take a scratch buffer; this code brings its own, so the buffer is left alone.
//!
//! Main parts, in order: `FftSetup`, one transform over strided split vectors, the C entry points,
//! and `register`.

use std::sync::OnceLock;

use super::fourier::{Block, Plan};
use super::samples::{Real, Split};
use crate::loader::symbols::Registry;

/// The longest transform a setup is made for, as a power of two.
const MOST_STAGES: usize = 24;
pub(super) const INVERSE: i32 = -1;

/// `FFTSetup` and `FFTSetupD`; each table is built when a game first uses it.
pub(super) struct FftSetup<T> {
    stages: usize,
    two: OnceLock<Plan<T>>,
    three: OnceLock<Plan<T>>,
    five: OnceLock<Plan<T>>,
}

impl<T: Real> FftSetup<T> {
    /// The table for transforms of `radix * 2^stages`, or `None` beyond what the setup was made for.
    pub(super) fn plan(&self, radix: usize, stages: usize) -> Option<&Plan<T>> {
        if stages > self.stages {
            return None;
        }
        let table = match radix {
            3 => &self.three,
            5 => &self.five,
            _ => &self.two,
        };
        Some(table.get_or_init(|| Plan::new(radix.max(1) << self.stages)))
    }
}

/// What a transform does: the packed real transforms, or plain complex ones.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Complex,
    Real,
}

/// A strided split vector.
#[derive(Clone, Copy)]
pub(super) struct Line<T> {
    pub(super) start: Split<T>,
    pub(super) stride: isize,
}

impl<T: Real> Line<T> {
    pub(super) unsafe fn new(split: *const Split<T>, stride: isize) -> Line<T> {
        Line { start: *split, stride }
    }

    /// The same vector starting `offset` places further on.
    pub(super) unsafe fn shifted(self, offset: isize) -> Line<T> {
        Line {
            start: self.start.shifted(offset),
            stride: self.stride,
        }
    }
}

/// One transform of length `2^stages` (or `radix * 2^stages`) from `source` into `target`.
pub(super) unsafe fn transform<T: Real>(
    setup: *const FftSetup<T>,
    source: Line<T>,
    target: Line<T>,
    radix: usize,
    stages: usize,
    direction: i32,
    kind: Kind,
) {
    let Some(plan) = setup.as_ref().and_then(|setup| setup.plan(radix, stages)) else {
        return;
    };
    let length = radix << stages;
    // A real transform of `length` numbers works on half as many complex pairs.
    let count = match kind {
        Kind::Complex => length,
        Kind::Real => length / 2,
    };
    if count == 0 {
        return;
    }
    let mut block = Block::read(source.start, source.stride, count);
    let inverse = direction == INVERSE;
    match kind {
        Kind::Complex => plan.complex(&mut block.real, &mut block.imaginary, inverse),
        Kind::Real if inverse => plan.real_inverse(&mut block.real, &mut block.imaginary),
        Kind::Real => plan.real_forward(&mut block.real, &mut block.imaginary),
    }
    block.write(target.start, target.stride);
}

extern "C" fn create<T: Real>(stages: usize, _radix: i32) -> *mut FftSetup<T> {
    if stages > MOST_STAGES {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(FftSetup {
        stages,
        two: OnceLock::new(),
        three: OnceLock::new(),
        five: OnceLock::new(),
    }))
}

extern "C" fn destroy<T: Real>(setup: *mut FftSetup<T>) {
    if !setup.is_null() {
        unsafe { drop(Box::from_raw(setup)) };
    }
}

fn kind_of(real: bool) -> Kind {
    if real {
        Kind::Real
    } else {
        Kind::Complex
    }
}

/// `fft_zip` and `fft_zrip`.
extern "C" fn in_place<T: Real, const REAL: bool>(
    setup: *const FftSetup<T>,
    values: *const Split<T>,
    stride: isize,
    stages: usize,
    direction: i32,
) {
    unsafe {
        let line = Line::new(values, stride);
        transform(setup, line, line, 1, stages, direction, kind_of(REAL));
    }
}

extern "C" fn in_place_buffered<T: Real, const REAL: bool>(
    setup: *const FftSetup<T>,
    values: *const Split<T>,
    stride: isize,
    _buffer: *const Split<T>,
    stages: usize,
    direction: i32,
) {
    in_place::<T, REAL>(setup, values, stride, stages, direction);
}

/// `fft_zop` and `fft_zrop`.
extern "C" fn out_of_place<T: Real, const REAL: bool>(
    setup: *const FftSetup<T>,
    input: *const Split<T>,
    input_stride: isize,
    output: *const Split<T>,
    output_stride: isize,
    stages: usize,
    direction: i32,
) {
    unsafe {
        let (source, target) = (Line::new(input, input_stride), Line::new(output, output_stride));
        transform(setup, source, target, 1, stages, direction, kind_of(REAL));
    }
}

extern "C" fn out_of_place_buffered<T: Real, const REAL: bool>(
    setup: *const FftSetup<T>,
    input: *const Split<T>,
    input_stride: isize,
    output: *const Split<T>,
    output_stride: isize,
    _buffer: *const Split<T>,
    stages: usize,
    direction: i32,
) {
    out_of_place::<T, REAL>(setup, input, input_stride, output, output_stride, stages, direction);
}

/// `fft3_zop` and `fft5_zop`: complex transforms of 3 or 5 times a power of two.
extern "C" fn odd_radix<T: Real, const RADIX: usize>(
    setup: *const FftSetup<T>,
    input: *const Split<T>,
    input_stride: isize,
    output: *const Split<T>,
    output_stride: isize,
    stages: usize,
    direction: i32,
) {
    unsafe {
        let (source, target) = (Line::new(input, input_stride), Line::new(output, output_stride));
        transform(setup, source, target, RADIX, stages, direction, Kind::Complex);
    }
}

/// `fftm_zip` and `fftm_zrip`: `signals` transforms, each `distance` places after the one before.
extern "C" fn many_in_place<T: Real, const REAL: bool>(
    setup: *const FftSetup<T>,
    values: *const Split<T>,
    stride: isize,
    distance: isize,
    stages: usize,
    signals: usize,
    direction: i32,
) {
    for signal in 0..signals as isize {
        unsafe {
            let line = Line::new(values, stride).shifted(signal * distance);
            transform(setup, line, line, 1, stages, direction, kind_of(REAL));
        }
    }
}

extern "C" fn many_in_place_buffered<T: Real, const REAL: bool>(
    setup: *const FftSetup<T>,
    values: *const Split<T>,
    stride: isize,
    distance: isize,
    _buffer: *const Split<T>,
    stages: usize,
    signals: usize,
    direction: i32,
) {
    many_in_place::<T, REAL>(setup, values, stride, distance, stages, signals, direction);
}

extern "C" fn many_out_of_place<T: Real, const REAL: bool>(
    setup: *const FftSetup<T>,
    input: *const Split<T>,
    input_stride: isize,
    input_distance: isize,
    output: *const Split<T>,
    output_stride: isize,
    output_distance: isize,
    stages: usize,
    signals: usize,
    direction: i32,
) {
    for signal in 0..signals as isize {
        unsafe {
            let source = Line::new(input, input_stride).shifted(signal * input_distance);
            let target = Line::new(output, output_stride).shifted(signal * output_distance);
            transform(setup, source, target, 1, stages, direction, kind_of(REAL));
        }
    }
}

extern "C" fn many_out_of_place_buffered<T: Real, const REAL: bool>(
    setup: *const FftSetup<T>,
    input: *const Split<T>,
    input_stride: isize,
    input_distance: isize,
    output: *const Split<T>,
    output_stride: isize,
    output_distance: isize,
    _buffer: *const Split<T>,
    stages: usize,
    signals: usize,
    direction: i32,
) {
    many_out_of_place::<T, REAL>(
        setup,
        input,
        input_stride,
        input_distance,
        output,
        output_stride,
        output_distance,
        stages,
        signals,
        direction,
    );
}

/// Registers the one-dimensional transforms in both precisions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! precision {
        ($kind:ty, $ending:literal) => {
            registry.function(concat!("vDSP_create_fftsetup", $ending), create::<$kind> as usize);
            registry.function(
                concat!("vDSP_destroy_fftsetup", $ending),
                destroy::<$kind> as usize,
            );
            registry.function(
                concat!("vDSP_fft_zip", $ending),
                in_place::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_fft_zrip", $ending),
                in_place::<$kind, true> as usize,
            );
            registry.function(
                concat!("vDSP_fft_zipt", $ending),
                in_place_buffered::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_fft_zript", $ending),
                in_place_buffered::<$kind, true> as usize,
            );
            registry.function(
                concat!("vDSP_fft_zop", $ending),
                out_of_place::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_fft_zrop", $ending),
                out_of_place::<$kind, true> as usize,
            );
            registry.function(
                concat!("vDSP_fft_zopt", $ending),
                out_of_place_buffered::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_fft_zropt", $ending),
                out_of_place_buffered::<$kind, true> as usize,
            );
            registry.function(concat!("vDSP_fft3_zop", $ending), odd_radix::<$kind, 3> as usize);
            registry.function(concat!("vDSP_fft5_zop", $ending), odd_radix::<$kind, 5> as usize);
            registry.function(
                concat!("vDSP_fftm_zip", $ending),
                many_in_place::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_fftm_zrip", $ending),
                many_in_place::<$kind, true> as usize,
            );
            registry.function(
                concat!("vDSP_fftm_zipt", $ending),
                many_in_place_buffered::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_fftm_zript", $ending),
                many_in_place_buffered::<$kind, true> as usize,
            );
            registry.function(
                concat!("vDSP_fftm_zop", $ending),
                many_out_of_place::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_fftm_zrop", $ending),
                many_out_of_place::<$kind, true> as usize,
            );
            registry.function(
                concat!("vDSP_fftm_zopt", $ending),
                many_out_of_place_buffered::<$kind, false> as usize,
            );
            registry.function(
                concat!("vDSP_fftm_zropt", $ending),
                many_out_of_place_buffered::<$kind, true> as usize,
            );
        };
    }
    precision!(f32, "");
    precision!(f64, "D");
}
