//! vImage convolution: general and separable kernels, box and tent blurs, and Richardson-Lucy.
//!
//! Used by `super::register`. Uses `super::convolution_job` and `loader::symbols`.
//!
//! Main parts, in order: how backgrounds are passed, integer and float kernels, several kernels,
//! separable and blur filters, deconvolution, and `register`.

use super::convolution_job::{correlate, separable, Job, Kernel, Line, Request};
use super::{
    status, Buffer, Half, Plane, Sample, GET_TEMP_BUFFER_SIZE, INVALID_PARAMETER, KNOWN_FLAGS, NULL_POINTER_ARGUMENT,
};
use crate::loader::symbols::Registry;

/// A background color as an entry point receives it: by value for one channel, by address for four.
trait Background: Copy {
    fn values(self) -> Vec<f32>;
}

impl<S: Sample> Background for S {
    fn values(self) -> Vec<f32> {
        vec![self.value()]
    }
}

impl<S: Sample> Background for *const [S; 4] {
    fn values(self) -> Vec<f32> {
        if self.is_null() {
            Vec::new()
        } else {
            unsafe { self.read_unaligned() }.map(Sample::value).to_vec()
        }
    }
}

/// Answers the temporary size question; this code brings its own memory, so any size serves.
unsafe fn temporary_size(target: *const Buffer, kernel_width: u32, flags: u32) -> Option<isize> {
    let asked = flags & !KNOWN_FLAGS == 0 && flags & GET_TEMP_BUFFER_SIZE != 0;
    asked.then(|| {
        if target.is_null() {
            NULL_POINTER_ARGUMENT
        } else {
            (((*target).width + kernel_width as usize) * 16) as isize
        }
    })
}

unsafe fn weights_of<T: Copy + Into<f32>>(kernel: *const T, size: (u32, u32)) -> Result<Vec<f32>, isize> {
    if kernel.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    let count = size.0 as usize * size.1 as usize;
    Ok((0..count)
        .map(|index| kernel.add(index).read_unaligned().into())
        .collect())
}

/// Checks the request, applies the kernels and writes.
unsafe fn filter<S: Sample, const CHANNELS: usize>(
    request: Request<'_>,
    work: impl FnOnce(&Job) -> Result<Plane, isize>,
) -> isize {
    status(request.flags, || {
        let job = Job::new::<S>(request, CHANNELS)?;
        let result = work(&job)?;
        job.finish::<S>(result);
        Ok(())
    })
}

/// Builds the request and runs `kernels`.
unsafe fn apply<S: Sample, const CHANNELS: usize>(
    (source, target): (*const Buffer, *const Buffer),
    offset: (usize, usize),
    size: (u32, u32),
    background: Vec<f32>,
    flags: u32,
    kernels: impl FnOnce() -> Result<Vec<Kernel>, isize>,
) -> isize {
    if let Some(answer) = temporary_size(target, size.1, flags) {
        return answer;
    }
    let request = Request {
        source,
        target,
        offset,
        kernel: size,
        background: &background,
        flags,
    };
    filter::<S, CHANNELS>(request, |job| Ok(correlate(job, &kernels()?)))
}

unsafe fn integer_kernel(kernel: *const i16, size: (u32, u32), divisor: i32, bias: i32) -> Result<Kernel, isize> {
    if divisor == 0 {
        return Err(INVALID_PARAMETER);
    }
    Ok(Kernel {
        weights: weights_of(kernel, size)?,
        divisor: divisor as f32,
        bias: bias as f32 / divisor as f32,
    })
}

unsafe fn float_kernel(kernel: *const f32, size: (u32, u32), bias: f32) -> Result<Kernel, isize> {
    Ok(Kernel {
        weights: weights_of(kernel, size)?,
        divisor: 1.0,
        bias,
    })
}

unsafe extern "C" fn integer<S: Sample, B: Background, const CHANNELS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    offset_x: usize,
    offset_y: usize,
    kernel: *const i16,
    height: u32,
    width: u32,
    divisor: i32,
    background: B,
    flags: u32,
) -> isize {
    apply::<S, CHANNELS>(
        (source, target),
        (offset_x, offset_y),
        (height, width),
        background.values(),
        flags,
        || Ok(vec![integer_kernel(kernel, (height, width), divisor, 0)?]),
    )
}

unsafe extern "C" fn integer_with_bias<S: Sample, B: Background, const CHANNELS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    offset_x: usize,
    offset_y: usize,
    kernel: *const i16,
    height: u32,
    width: u32,
    divisor: i32,
    bias: i32,
    background: B,
    flags: u32,
) -> isize {
    apply::<S, CHANNELS>(
        (source, target),
        (offset_x, offset_y),
        (height, width),
        background.values(),
        flags,
        || Ok(vec![integer_kernel(kernel, (height, width), divisor, bias)?]),
    )
}

unsafe extern "C" fn floating<S: Sample, B: Background, const CHANNELS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    offset_x: usize,
    offset_y: usize,
    kernel: *const f32,
    height: u32,
    width: u32,
    background: B,
    flags: u32,
) -> isize {
    apply::<S, CHANNELS>(
        (source, target),
        (offset_x, offset_y),
        (height, width),
        background.values(),
        flags,
        || Ok(vec![float_kernel(kernel, (height, width), 0.0)?]),
    )
}

unsafe extern "C" fn floating_with_bias<S: Sample, B: Background, const CHANNELS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    offset_x: usize,
    offset_y: usize,
    kernel: *const f32,
    height: u32,
    width: u32,
    bias: f32,
    background: B,
    flags: u32,
) -> isize {
    apply::<S, CHANNELS>(
        (source, target),
        (offset_x, offset_y),
        (height, width),
        background.values(),
        flags,
        || Ok(vec![float_kernel(kernel, (height, width), bias)?]),
    )
}

/// One integer kernel, divisor and bias for each of four channels.
unsafe extern "C" fn several_integer(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    offset_x: usize,
    offset_y: usize,
    kernels: *const [*const i16; 4],
    height: u32,
    width: u32,
    divisors: *const [i32; 4],
    biases: *const [i32; 4],
    background: *const [u8; 4],
    flags: u32,
) -> isize {
    apply::<u8, 4>(
        (source, target),
        (offset_x, offset_y),
        (height, width),
        background.values(),
        flags,
        || {
            if kernels.is_null() || divisors.is_null() || biases.is_null() {
                return Err(NULL_POINTER_ARGUMENT);
            }
            let (kernels, divisors) = (kernels.read_unaligned(), divisors.read_unaligned());
            let biases = biases.read_unaligned();
            (0..4)
                .map(|channel| integer_kernel(kernels[channel], (height, width), divisors[channel], biases[channel]))
                .collect()
        },
    )
}

unsafe extern "C" fn several_floating(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    offset_x: usize,
    offset_y: usize,
    kernels: *const [*const f32; 4],
    height: u32,
    width: u32,
    biases: *const [f32; 4],
    background: *const [f32; 4],
    flags: u32,
) -> isize {
    apply::<f32, 4>(
        (source, target),
        (offset_x, offset_y),
        (height, width),
        background.values(),
        flags,
        || {
            if kernels.is_null() || biases.is_null() {
                return Err(NULL_POINTER_ARGUMENT);
            }
            let (kernels, biases) = (kernels.read_unaligned(), biases.read_unaligned());
            (0..4)
                .map(|channel| float_kernel(kernels[channel], (height, width), biases[channel]))
                .collect()
        },
    )
}

unsafe extern "C" fn separate<S: Sample, B: Background, const CHANNELS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    offset_x: usize,
    offset_y: usize,
    across: *const f32,
    across_length: u32,
    down: *const f32,
    down_length: u32,
    bias: f32,
    background: B,
    flags: u32,
) -> isize {
    if let Some(answer) = temporary_size(target, across_length, flags) {
        return answer;
    }
    let background = background.values();
    let request = Request {
        source,
        target,
        offset: (offset_x, offset_y),
        kernel: (down_length, across_length),
        background: &background,
        flags,
    };
    filter::<S, CHANNELS>(request, |job| {
        let across = Line::Weights(weights_of(across, (1, across_length))?);
        let down = Line::Weights(weights_of(down, (1, down_length))?);
        Ok(separable(job, &across, &down, false, bias))
    })
}

/// A box (`TENT` false) or tent blur.
unsafe extern "C" fn blur<S: Sample, B: Background, const CHANNELS: usize, const TENT: bool>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    offset_x: usize,
    offset_y: usize,
    height: u32,
    width: u32,
    background: B,
    flags: u32,
) -> isize {
    if let Some(answer) = temporary_size(target, width, flags) {
        return answer;
    }
    let background = background.values();
    let request = Request {
        source,
        target,
        offset: (offset_x, offset_y),
        kernel: (height, width),
        background: &background,
        flags,
    };
    let line = |length: u32| {
        if TENT {
            Line::Tent(length as usize)
        } else {
            Line::Box(length as usize)
        }
    };
    filter::<S, CHANNELS>(request, |job| {
        Ok(separable(job, &line(width), &line(height), true, 0.0))
    })
}

/// A kernel's weights scaled by its divisor.
struct Spread {
    weights: Vec<f32>,
    width: usize,
    height: usize,
}

impl Spread {
    fn turned(&self) -> Spread {
        Spread {
            weights: self.weights.iter().rev().copied().collect(),
            ..*self
        }
    }

    fn apply(&self, image: &Plane) -> Plane {
        let mut made = Plane::zero(image.width, image.height, image.channels);
        for y in 0..image.height {
            for x in 0..image.width {
                for down in 0..self.height {
                    for across in 0..self.width {
                        let from_x = (x + across).saturating_sub(self.width / 2).min(image.width - 1);
                        let from_y = (y + down).saturating_sub(self.height / 2).min(image.height - 1);
                        let weight = self.weights[down * self.width + across];
                        for (out, &value) in made.pixel_mut(x, y).iter_mut().zip(image.pixel(from_x, from_y)) {
                            *out += value * weight;
                        }
                    }
                }
            }
        }
        made
    }
}

/// Richardson-Lucy: each round multiplies the estimate by how far its blur is from the source.
fn deconvolve(job: &Job, spread: &Spread, reverse: &Spread, rounds: u32) -> Plane {
    let mut observed = job.blank();
    for y in 0..observed.height {
        for x in 0..observed.width {
            let (column, row) = job.center(x, y);
            if let Some(pixel) = job.at(column, row) {
                observed.pixel_mut(x, y).copy_from_slice(pixel);
            }
        }
    }
    let mut estimate = job.blank();
    estimate.values.copy_from_slice(&observed.values);
    if estimate.values.is_empty() {
        return estimate;
    }
    for _ in 0..rounds {
        let mut ratio = spread.apply(&estimate);
        for (value, &seen) in ratio.values.iter_mut().zip(&observed.values) {
            *value = if *value > 1.0e-6 { seen / *value } else { 0.0 };
        }
        let correction = reverse.apply(&ratio);
        for (value, &factor) in estimate.values.iter_mut().zip(&correction.values) {
            *value *= factor;
        }
    }
    estimate
}

unsafe fn restore<S: Sample, const CHANNELS: usize>(
    request: Request<'_>,
    spread: Result<Spread, isize>,
    reverse: Option<Result<Spread, isize>>,
    rounds: u32,
) -> isize {
    filter::<S, CHANNELS>(request, |job| {
        let spread = spread?;
        let reverse = match reverse {
            Some(reverse) => reverse?,
            None => spread.turned(),
        };
        Ok(deconvolve(job, &spread, &reverse, rounds))
    })
}

unsafe fn spread_of<T: Copy + Into<f32>>(
    kernel: *const T,
    (height, width): (u32, u32),
    divisor: f32,
) -> Result<Spread, isize> {
    if divisor == 0.0 || width % 2 == 0 || height % 2 == 0 {
        return Err(INVALID_PARAMETER);
    }
    let weights = weights_of(kernel, (height, width))?
        .into_iter()
        .map(|weight| weight / divisor)
        .collect();
    Ok(Spread {
        weights,
        width: width as usize,
        height: height as usize,
    })
}

unsafe extern "C" fn restore_integer<B: Background, const CHANNELS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    offset_x: usize,
    offset_y: usize,
    kernel: *const i16,
    reverse: *const i16,
    height: u32,
    width: u32,
    reverse_height: u32,
    reverse_width: u32,
    divisor: i32,
    reverse_divisor: i32,
    background: B,
    rounds: u32,
    flags: u32,
) -> isize {
    let background = background.values();
    let request = Request {
        source,
        target,
        offset: (offset_x, offset_y),
        kernel: (height, width),
        background: &background,
        flags,
    };
    let spread = spread_of(kernel, (height, width), divisor as f32);
    let reverse =
        (!reverse.is_null()).then(|| spread_of(reverse, (reverse_height, reverse_width), reverse_divisor as f32));
    restore::<u8, CHANNELS>(request, spread, reverse, rounds)
}

unsafe extern "C" fn restore_floating<B: Background, const CHANNELS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    offset_x: usize,
    offset_y: usize,
    kernel: *const f32,
    reverse: *const f32,
    height: u32,
    width: u32,
    reverse_height: u32,
    reverse_width: u32,
    background: B,
    rounds: u32,
    flags: u32,
) -> isize {
    let background = background.values();
    let request = Request {
        source,
        target,
        offset: (offset_x, offset_y),
        kernel: (height, width),
        background: &background,
        flags,
    };
    let spread = spread_of(kernel, (height, width), 1.0);
    let reverse = (!reverse.is_null()).then(|| spread_of(reverse, (reverse_height, reverse_width), 1.0));
    restore::<f32, CHANNELS>(request, spread, reverse, rounds)
}

/// Registers the convolutions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! named {
        ($($name:expr => $function:expr),* $(,)?) => {$(
            registry.function(concat!("vImage", $name), $function as usize);
        )*};
    }
    macro_rules! integer_formats {
        ($($ending:literal => $sample:ty, $back:ty, $channels:literal);*) => {$(
            named!(
                concat!("Convolve_", $ending) => integer::<$sample, $back, $channels>,
                concat!("ConvolveWithBias_", $ending) => integer_with_bias::<$sample, $back, $channels>,
            );
        )*};
    }
    macro_rules! float_formats {
        ($($ending:literal => $sample:ty, $back:ty, $channels:literal);*) => {$(
            named!(
                concat!("Convolve_", $ending) => floating::<$sample, $back, $channels>,
                concat!("ConvolveWithBias_", $ending) => floating_with_bias::<$sample, $back, $channels>,
            );
        )*};
    }
    integer_formats!(
        "Planar8" => u8, u8, 1; "Planar16U" => u16, u16, 1; "Planar16S" => i16, i16, 1;
        "ARGB8888" => u8, *const [u8; 4], 4; "ARGB16U" => u16, *const [u16; 4], 4;
        "ARGB16S" => i16, *const [i16; 4], 4
    );
    float_formats!(
        "PlanarF" => f32, f32, 1; "Planar16F" => Half, Half, 1;
        "ARGBFFFF" => f32, *const [f32; 4], 4; "ARGB16F" => Half, *const [Half; 4], 4
    );
    macro_rules! separable_formats {
        ($($ending:literal => $sample:ty, $back:ty, $channels:literal);*) => {$(
            named!(concat!("SepConvolve_", $ending) => separate::<$sample, $back, $channels>);
        )*};
    }
    separable_formats!(
        "Planar8" => u8, u8, 1; "PlanarF" => f32, f32, 1; "Planar16F" => Half, Half, 1;
        "Planar16U" => u16, u16, 1; "ARGB8888" => u8, *const [u8; 4], 4;
        "ARGB16F" => Half, *const [Half; 4], 4; "ARGBFFFF" => f32, *const [f32; 4], 4
    );
    named!(
        "ConvolveFloatKernel_ARGB8888" => floating::<u8, *const [u8; 4], 4>,
        "ConvolveMultiKernel_ARGB8888" => several_integer,
        "ConvolveMultiKernel_ARGBFFFF" => several_floating,
        "BoxConvolve_Planar8" => blur::<u8, u8, 1, false>,
        "BoxConvolve_ARGB8888" => blur::<u8, *const [u8; 4], 4, false>,
        "TentConvolve_Planar8" => blur::<u8, u8, 1, true>,
        "TentConvolve_ARGB8888" => blur::<u8, *const [u8; 4], 4, true>,
        "RichardsonLucyDeConvolve_Planar8" => restore_integer::<u8, 1>,
        "RichardsonLucyDeConvolve_ARGB8888" => restore_integer::<*const [u8; 4], 4>,
        "RichardsonLucyDeConvolve_PlanarF" => restore_floating::<f32, 1>,
        "RichardsonLucyDeConvolve_ARGBFFFF" => restore_floating::<*const [f32; 4], 4>,
    );
    // Names our Swift side also calls, taken to have the same arguments as the plain calls.
    named!(
        "Convolve_PlanarF_wrapper" => floating::<f32, f32, 1>,
        "ConvolveWithBias_PlanarF_wrapper" => floating_with_bias::<f32, f32, 1>,
        "Convolve_ARGBFFFF_wrapper" => floating::<f32, *const [f32; 4], 4>,
        "ConvolveWithBias_ARGBFFFF_wrapper" => floating_with_bias::<f32, *const [f32; 4], 4>,
    );
}
