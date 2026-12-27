//! The `MPSImage` kernels that look at one pixel at a time: thresholds, alpha conversion and arithmetic.
//!
//! Used by `super::register`. Uses `super::{image_filters, kernel, picture}`.
//!
//! A threshold compares the gray value of the source under the kernel's transform. Arithmetic scales
//! each source, combines them, adds the bias and keeps the result within the kernel's limits.
//!
//! Main parts, in order: the classes, thresholds, conversion, and arithmetic.

use std::sync::Arc;

use super::image_filters::{gray_at, put_gray, GRAY};
use super::kernel::{
    also_carry, floats_at, keep_numbers, kernel_class, numbers, real, set_maker, set_real, start, whole, Filter, Maker,
};
use crate::apple::graphics::drawing::pixel_conversion;
use crate::apple::graphics::metal::MetalSize;
use crate::apple::shared::described::Kind::Single;
use crate::apple::shared::object::methods;
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MPSAlphaType`; 0 is color not yet multiplied by alpha.
const ALPHA_IS_ONE: usize = 1;
const PREMULTIPLIED: usize = 2;

/// How far apart in a source the pixels for neighboring destination pixels lie; 0 reads one for all.
#[derive(Clone, Copy)]
struct Strides([[usize; 3]; 2]);

impl Default for Strides {
    fn default() -> Self {
        Strides([[1; 3]; 2])
    }
}

static STRIDES: PerObject<Strides> = PerObject::new();

/// What a `CGColorConversionInfo` does to a pixel's color numbers.
type ColorChange = Arc<dyn Fn([f32; 4]) -> [f32; 4] + Send + Sync>;

/// The color change of each conversion kernel that was given one.
static CONVERSIONS: PerObject<Option<ColorChange>> = PerObject::new();

pub(super) fn register() {
    let unary = "MPSUnaryImageKernel";
    for (name, maker, with_most) in [
        ("MPSImageThresholdBinary", binary as Maker, true),
        ("MPSImageThresholdBinaryInverse", binary_inverse, true),
        ("MPSImageThresholdTruncate", truncate, false),
        ("MPSImageThresholdToZero", to_zero, false),
        ("MPSImageThresholdToZeroInverse", to_zero_inverse, false),
    ] {
        let class = kernel_class(
            name,
            unary,
            &[("thresholdValue", Single(0.0)), ("maximumValue", Single(1.0))],
        );
        let initializer = if with_most {
            (
                "initWithDevice:thresholdValue:maximumValue:linearGrayColorTransform:",
                init_with_most as usize,
            )
        } else {
            (
                "initWithDevice:thresholdValue:linearGrayColorTransform:",
                init_threshold as usize,
            )
        };
        methods(class, &[initializer, ("transform", transform as usize)]);
        set_maker(class, maker);
    }

    let conversion = kernel_class("MPSImageConversion", unary, &[]);
    methods(
        conversion,
        &[
            (
                "initWithDevice:srcAlpha:destAlpha:backgroundColor:conversionInfo:",
                init_conversion as usize,
            ),
            ("sourceAlpha", source_alpha as usize),
            ("destinationAlpha", destination_alpha as usize),
        ],
    );
    set_maker(conversion, convert);
    also_carry(|from, to| CONVERSIONS.carry(from, to));
    runtime::on_object_finished(|object| {
        CONVERSIONS.forget(object);
    });

    let arithmetic = kernel_class(
        "MPSImageArithmetic",
        "MPSBinaryImageKernel",
        &[
            ("primaryScale", Single(1.0)),
            ("secondaryScale", Single(1.0)),
            ("bias", Single(0.0)),
            ("minimumValue", Single(f32::MIN)),
            ("maximumValue", Single(f32::MAX)),
        ],
    );
    methods(
        arithmetic,
        &[
            ("initWithDevice:", init_arithmetic as usize),
            ("primaryStrideInPixels", first_stride as usize),
            ("setPrimaryStrideInPixels:", set_first_stride as usize),
            ("secondaryStrideInPixels", second_stride as usize),
            ("setSecondaryStrideInPixels:", set_second_stride as usize),
        ],
    );
    set_maker(arithmetic, add);
    for (name, maker) in [
        ("MPSImageAdd", add as Maker),
        ("MPSImageSubtract", subtract),
        ("MPSImageMultiply", multiply),
        ("MPSImageDivide", divide),
    ] {
        set_maker(kernel_class(name, "MPSImageArithmetic", &[]), maker);
    }
    also_carry(|from, to| STRIDES.carry(from, to));
    runtime::on_object_finished(|object| {
        STRIDES.forget(object);
    });
}

fn keep_transform(this: Id, transform: *const f32) {
    let weights = if transform.is_null() {
        GRAY.to_vec()
    } else {
        floats_at(transform, 3)
    };
    keep_numbers(this, "transform", weights);
}

extern "C" fn transform(this: Id, _: Sel) -> *const f32 {
    // The list stays as long as the kernel keeps it.
    numbers(this, "transform").as_ptr()
}

extern "C" fn init_with_most(this: Id, _: Sel, device: Id, threshold: f32, most: f32, transform: *const f32) -> Id {
    start(this, device);
    set_real(this, "thresholdValue", threshold);
    set_real(this, "maximumValue", most);
    keep_transform(this, transform);
    this
}

extern "C" fn init_threshold(this: Id, _: Sel, device: Id, threshold: f32, transform: *const f32) -> Id {
    start(this, device);
    set_real(this, "thresholdValue", threshold);
    keep_transform(this, transform);
    this
}

/// Gives each pixel `choose(gray, threshold, maximum)`.
fn threshold_filter(kernel: Id, choose: fn(f32, f32, f32) -> f32) -> Filter {
    let transform = numbers(kernel, "transform");
    let threshold = real(kernel, "thresholdValue", 0.0);
    let most = real(kernel, "maximumValue", 1.0);
    Box::new(move |sources, output, frame| {
        let (source, offset, edge) = (&sources[0], frame.offset[0], frame.edge[0]);
        output.fill(|image, x, y, pixel| {
            let at_x = x as isize + offset[0];
            let at_y = y as isize + offset[1];
            let gray = gray_at(source, image, at_x, at_y, edge, &transform);
            put_gray(pixel, choose(gray, threshold, most));
        });
    })
}

fn binary(kernel: Id) -> Filter {
    threshold_filter(
        kernel,
        |gray, threshold, most| if gray > threshold { most } else { 0.0 },
    )
}

fn binary_inverse(kernel: Id) -> Filter {
    threshold_filter(
        kernel,
        |gray, threshold, most| if gray > threshold { 0.0 } else { most },
    )
}

fn truncate(kernel: Id) -> Filter {
    threshold_filter(kernel, |gray, threshold, _| gray.min(threshold))
}

fn to_zero(kernel: Id) -> Filter {
    threshold_filter(kernel, |gray, threshold, _| if gray > threshold { gray } else { 0.0 })
}

fn to_zero_inverse(kernel: Id) -> Filter {
    threshold_filter(kernel, |gray, threshold, _| if gray > threshold { 0.0 } else { gray })
}

extern "C" fn init_conversion(
    this: Id,
    _: Sel,
    device: Id,
    source: usize,
    destination: usize,
    background: *const f64,
    conversion: Id,
) -> Id {
    start(this, device);
    property_set(this, "sourceAlpha", source as u64);
    property_set(this, "destinationAlpha", destination as u64);
    let change = pixel_conversion(conversion);
    // The background is in the source's color space: one number for each of its color channels.
    let channels = change.as_ref().map_or(3, |&(_, channels)| channels);
    CONVERSIONS.set(this, change.map(|(change, _)| Arc::new(change) as ColorChange));
    let color = if background.is_null() {
        vec![0.0; 4]
    } else {
        // SAFETY: the caller gives a number for each color channel of the source.
        (0..channels)
            .map(|index| unsafe { *background.add(index) } as f32)
            .collect()
    };
    keep_numbers(this, "values", color);
    this
}

extern "C" fn source_alpha(this: Id, _: Sel) -> usize {
    whole(this, "sourceAlpha", ALPHA_IS_ONE)
}

extern "C" fn destination_alpha(this: Id, _: Sel) -> usize {
    whole(this, "destinationAlpha", ALPHA_IS_ONE)
}

/// Changes the color space, then how color and alpha go together.
///
/// An opaque destination is laid over the background. Color spaces are changed with color and alpha
/// apart, and the background, given in the source's space, goes through the same change.
fn convert(kernel: Id) -> Filter {
    let from = whole(kernel, "sourceAlpha", ALPHA_IS_ONE);
    let to = whole(kernel, "destinationAlpha", ALPHA_IS_ONE);
    let change = CONVERSIONS.read(kernel, Clone::clone).flatten();
    let background = numbers(kernel, "values");
    let under: [f32; 4] = std::array::from_fn(|channel| background.get(channel).copied().unwrap_or(0.0));
    let under = change.as_ref().map_or(under, |change| change(under));
    Box::new(move |sources, output, frame| {
        let (source, offset, edge) = (&sources[0], frame.offset[0], frame.edge[0]);
        output.fill(|image, x, y, pixel| {
            let read = |channel| {
                let (x, y) = (x as isize + offset[0], y as isize + offset[1]);
                source.sample(image, x, y, channel, edge)
            };
            let alpha = if from == ALPHA_IS_ONE { 1.0 } else { read(3) };
            let mut color = [read(0), read(1), read(2), 0.0];
            if from == PREMULTIPLIED {
                color = color.map(|value| if alpha > 0.0 { value / alpha } else { 0.0 });
            }
            if let Some(change) = &change {
                color = change(color);
            }
            // `color` is now apart from `alpha`.
            let (color, alpha) = match to {
                PREMULTIPLIED => (color.map(|value| value * alpha), alpha),
                ALPHA_IS_ONE => (
                    std::array::from_fn(|channel| color[channel] * alpha + under[channel] * (1.0 - alpha)),
                    1.0,
                ),
                _ => (color, alpha),
            };
            for (channel, value) in pixel.iter_mut().enumerate() {
                *value = if channel < 3 { color[channel] } else { alpha };
            }
        });
    })
}

extern "C" fn init_arithmetic(this: Id, _: Sel, device: Id) -> Id {
    start(this, device)
}

fn strides(kernel: Id) -> Strides {
    STRIDES.read(kernel, |strides| *strides).unwrap_or_default()
}

fn stride_size(kernel: Id, source: usize) -> MetalSize {
    let [width, height, depth] = strides(kernel).0[source];
    MetalSize { width, height, depth }
}

fn keep_stride(kernel: Id, source: usize, size: MetalSize) {
    STRIDES.with(kernel, |strides| {
        strides.0[source] = [size.width, size.height, size.depth];
    });
}

extern "C" fn first_stride(this: Id, _: Sel) -> MetalSize {
    stride_size(this, 0)
}

extern "C" fn set_first_stride(this: Id, _: Sel, size: MetalSize) {
    keep_stride(this, 0, size);
}

extern "C" fn second_stride(this: Id, _: Sel) -> MetalSize {
    stride_size(this, 1)
}

extern "C" fn set_second_stride(this: Id, _: Sel, size: MetalSize) {
    keep_stride(this, 1, size);
}

fn arithmetic(kernel: Id, combine: fn(f32, f32) -> f32) -> Filter {
    let scales = [real(kernel, "primaryScale", 1.0), real(kernel, "secondaryScale", 1.0)];
    let bias = real(kernel, "bias", 0.0);
    let least = real(kernel, "minimumValue", f32::MIN);
    let most = real(kernel, "maximumValue", f32::MAX).max(least);
    let Strides(strides) = strides(kernel);
    Box::new(move |sources, output, frame| {
        output.fill(|image, x, y, pixel| {
            for (channel, value) in pixel.iter_mut().enumerate() {
                let read = |index: usize| {
                    let [across, down, deep] = strides[index];
                    let at_x = (x * across) as isize + frame.offset[index][0];
                    let at_y = (y * down) as isize + frame.offset[index][1];
                    // A stride of 0 channels reads the first channel for all.
                    let from = channel * deep.min(1);
                    scales[index] * sources[index].sample(image, at_x, at_y, from, frame.edge[index])
                };
                *value = (combine(read(0), read(1)) + bias).clamp(least, most);
            }
        });
    })
}

fn add(kernel: Id) -> Filter {
    arithmetic(kernel, |first, second| first + second)
}

fn subtract(kernel: Id) -> Filter {
    arithmetic(kernel, |first, second| first - second)
}

fn multiply(kernel: Id) -> Filter {
    arithmetic(kernel, |first, second| first * second)
}

fn divide(kernel: Id) -> Filter {
    arithmetic(kernel, |first, second| first / second)
}
