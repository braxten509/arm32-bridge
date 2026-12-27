//! Neural network kernels that take two images: arithmetic, weighted reductions and concatenation.
//!
//! `MPSCNNBinaryKernel` and what builds on it, and the joining of images for `MPSNNGraph`.
//!
//! Used by `super::register` and `super::graph`. Uses `super::{images, kernel, network_kernels,
//! picture, states}`.
//!
//! Main parts, in order: binary kernel state and registration, arithmetic operations, weighted
//! reductions, encoding, and graph concatenation.

use std::sync::{Arc, Mutex, PoisonError};

use rustc_hash::FxHashMap;

use super::images;
use super::kernel::{clipped, keep_clip, kernel_class, real, set_real, start, whole, Offset};
use super::picture::{Edge, Picture};
use super::states;
use crate::apple::core_data::collections;
use crate::apple::graphics::metal::MetalRegion;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Single, Strong, Whole};
use crate::apple::shared::object::methods;
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `MPSImageFeatureChannelFormatFloat16`.
const HALF: usize = 3;

/// Spatial and channel strides, offsets, and edge modes for a binary CNN layer.
#[derive(Clone, Copy)]
struct BinaryFrame {
    primary_offset: [isize; 2],
    secondary_offset: [isize; 2],
    primary_stride: [usize; 2],
    secondary_stride: [usize; 2],
    primary_channel_stride: usize,
    secondary_channel_stride: usize,
    primary_channel_offset: usize,
    secondary_channel_offset: usize,
    primary_edge: Edge,
    secondary_edge: Edge,
}

type BinaryOperation = Arc<dyn Fn(&Picture, &Picture, &mut Picture, &BinaryFrame) + Send + Sync>;

#[derive(Clone, Copy)]
struct BinaryLayer {
    operation: fn(Id) -> BinaryOperation,
    channels: fn(usize, usize) -> usize,
}

static BINARY_LAYERS: Mutex<Option<FxHashMap<Class, BinaryLayer>>> = Mutex::new(None);
static BINARY_OFFSETS: PerObject<[Offset; 2]> = PerObject::new();

fn set_binary_layer(class: Class, layer: BinaryLayer) {
    BINARY_LAYERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(FxHashMap::default)
        .insert(class, layer);
}

fn binary_layer_of(kernel: Id) -> Option<BinaryLayer> {
    let mut class = runtime::lock().class_of(kernel);
    let layers = BINARY_LAYERS.lock().unwrap_or_else(PoisonError::into_inner);
    let layers = layers.as_ref()?;
    while class != 0 {
        if let Some(&layer) = layers.get(&class) {
            return Some(layer);
        }
        class = runtime::lock()
            .classes
            .get(&class)
            .map_or(0, |record| record.superclass);
    }
    None
}

pub(super) fn register() {
    let base = kernel_class(
        "MPSCNNBinaryKernel",
        "MPSKernel",
        &[
            ("primaryStrideInPixelsX", Whole(1)),
            ("primaryStrideInPixelsY", Whole(1)),
            ("secondaryStrideInPixelsX", Whole(1)),
            ("secondaryStrideInPixelsY", Whole(1)),
            ("primaryDilationRateX", Whole(1)),
            ("primaryDilationRateY", Whole(1)),
            ("secondaryDilationRateX", Whole(1)),
            ("secondaryDilationRateY", Whole(1)),
            ("primaryEdgeMode", Whole(0)),
            ("secondaryEdgeMode", Whole(0)),
            ("primarySourceFeatureChannelOffset", Whole(0)),
            ("secondarySourceFeatureChannelOffset", Whole(0)),
            ("destinationFeatureChannelOffset", Whole(0)),
            ("primarySourceFeatureChannelMaxCount", Whole(usize::MAX as isize)),
            ("secondarySourceFeatureChannelMaxCount", Whole(usize::MAX as isize)),
            ("padding", Strong),
            ("destinationImageAllocator", Strong),
        ],
    );
    methods(
        base,
        &[
            ("primaryOffset", primary_offset as usize),
            ("setPrimaryOffset:", set_primary_offset as usize),
            ("secondaryOffset", secondary_offset as usize),
            ("setSecondaryOffset:", set_secondary_offset as usize),
            ("clipRect", clip as usize),
            ("setClipRect:", set_clip as usize),
            (
                "encodeToCommandBuffer:primaryImage:secondaryImage:destinationImage:",
                encode_into as usize,
            ),
            (
                "encodeToCommandBuffer:primaryImage:secondaryImage:",
                encode_new as usize,
            ),
            (
                "encodeBatchToCommandBuffer:primaryImages:secondaryImages:destinationImages:",
                encode_batch_into as usize,
            ),
            (
                "encodeBatchToCommandBuffer:primaryImages:secondaryImages:",
                encode_batch_new as usize,
            ),
        ],
    );

    let arithmetic = kernel_class(
        "MPSCNNArithmetic",
        "MPSCNNBinaryKernel",
        &[
            ("primaryScale", Single(1.0)),
            ("secondaryScale", Single(1.0)),
            ("bias", Single(0.0)),
            ("primaryStrideInFeatureChannels", Whole(1)),
            ("secondaryStrideInFeatureChannels", Whole(1)),
            ("minimumValue", Single(-f32::MAX)),
            ("maximumValue", Single(f32::MAX)),
        ],
    );
    methods(arithmetic, &[("initWithDevice:", init_arithmetic as usize)]);

    for (name, operation) in [
        ("MPSCNNAdd", add_operation as fn(Id) -> BinaryOperation),
        ("MPSCNNSubtract", subtract_operation),
        ("MPSCNNMultiply", multiply_operation),
        ("MPSCNNDivide", divide_operation),
    ] {
        let class = kernel_class(name, "MPSCNNArithmetic", &[]);
        set_binary_layer(
            class,
            BinaryLayer {
                operation,
                channels: broadcast_channels,
            },
        );
    }

    let reduce = kernel_class("MPSNNReduceBinary", "MPSCNNBinaryKernel", &[]);
    methods(reduce, &[("initWithDevice:", init_plain as usize)]);
    let sum = kernel_class(
        "MPSNNReduceFeatureChannelsAndWeightsSum",
        "MPSNNReduceBinary",
        &[("doWeightedSumByNonZeroWeights", Flag(false))],
    );
    methods(
        sum,
        &[(
            "initWithDevice:doWeightedSumByNonZeroWeights:",
            init_weighted_sum as usize,
        )],
    );
    let mean = kernel_class("MPSNNReduceFeatureChannelsAndWeightsMean", "MPSNNReduceBinary", &[]);
    for (class, operation) in [
        (sum, weighted_sum_operation as fn(Id) -> BinaryOperation),
        (mean, weighted_mean_operation),
    ] {
        set_binary_layer(
            class,
            BinaryLayer {
                operation,
                channels: single_channel,
            },
        );
    }

    runtime::on_object_finished(|dead| {
        BINARY_OFFSETS.forget(dead);
    });
}

fn broadcast_channels(primary: usize, secondary: usize) -> usize {
    primary.max(secondary).max(1)
}

fn single_channel(_primary: usize, _secondary: usize) -> usize {
    1
}

extern "C" fn init_plain(this: Id, _: Sel, device: Id) -> Id {
    start(this, device)
}

extern "C" fn init_weighted_sum(this: Id, _: Sel, device: Id, by_non_zero: u8) -> Id {
    start(this, device);
    property_set(this, "doWeightedSumByNonZeroWeights", u64::from(by_non_zero != 0));
    this
}

extern "C" fn init_arithmetic(this: Id, _: Sel, device: Id) -> Id {
    start(this, device);
    set_real(this, "primaryScale", 1.0);
    set_real(this, "secondaryScale", 1.0);
    set_real(this, "bias", 0.0);
    set_real(this, "minimumValue", -f32::MAX);
    set_real(this, "maximumValue", f32::MAX);
    property_set(this, "primaryStrideInFeatureChannels", 1);
    property_set(this, "secondaryStrideInFeatureChannels", 1);
    this
}

extern "C" fn primary_offset(this: Id, _: Sel) -> Offset {
    BINARY_OFFSETS.read(this, |offsets| offsets[0]).unwrap_or_default()
}

extern "C" fn set_primary_offset(this: Id, _: Sel, value: Offset) {
    BINARY_OFFSETS.with(this, |offsets| offsets[0] = value);
}

extern "C" fn secondary_offset(this: Id, _: Sel) -> Offset {
    BINARY_OFFSETS.read(this, |offsets| offsets[1]).unwrap_or_default()
}

extern "C" fn set_secondary_offset(this: Id, _: Sel, value: Offset) {
    BINARY_OFFSETS.with(this, |offsets| offsets[1] = value);
}

extern "C" fn clip(this: Id, _: Sel) -> MetalRegion {
    super::kernel::clip_of(this)
}

extern "C" fn set_clip(this: Id, _: Sel, region: MetalRegion) {
    keep_clip(this, region);
}

/// Samples one value with spatial and channel broadcasting.
fn broadcast_sample(
    picture: &Picture,
    image: usize,
    x: usize,
    y: usize,
    channel: usize,
    offset: [isize; 2],
    stride: [usize; 2],
    channel_offset: usize,
    channel_stride: usize,
    edge: Edge,
) -> f32 {
    let at_x = if stride[0] == 0 || picture.width == 1 {
        0
    } else {
        offset[0] + (x * stride[0]) as isize
    };
    let at_y = if stride[1] == 0 || picture.height == 1 {
        0
    } else {
        offset[1] + (y * stride[1]) as isize
    };
    let available = picture.channels.saturating_sub(channel_offset).max(1);
    let at_channel = if channel_stride == 0 || available == 1 {
        channel_offset
    } else {
        channel_offset + channel * channel_stride
    };
    picture.sample(image, at_x, at_y, at_channel, edge)
}

fn arithmetic_operation(kernel: Id, combine: fn(f32, f32) -> f32) -> BinaryOperation {
    let primary_scale = real(kernel, "primaryScale", 1.0);
    let secondary_scale = real(kernel, "secondaryScale", 1.0);
    let bias = real(kernel, "bias", 0.0);
    let minimum = real(kernel, "minimumValue", -f32::MAX);
    let maximum = real(kernel, "maximumValue", f32::MAX);
    Arc::new(move |primary, secondary, output, frame| {
        output.fill(|image, x, y, pixel| {
            for (channel, slot) in pixel.iter_mut().enumerate() {
                let first = primary_scale
                    * broadcast_sample(
                        primary,
                        image,
                        x,
                        y,
                        channel,
                        frame.primary_offset,
                        frame.primary_stride,
                        frame.primary_channel_offset,
                        frame.primary_channel_stride,
                        frame.primary_edge,
                    );
                let second = secondary_scale
                    * broadcast_sample(
                        secondary,
                        image,
                        x,
                        y,
                        channel,
                        frame.secondary_offset,
                        frame.secondary_stride,
                        frame.secondary_channel_offset,
                        frame.secondary_channel_stride,
                        frame.secondary_edge,
                    );
                *slot = (combine(first, second) + bias).clamp(minimum, maximum);
            }
        });
    })
}

fn add_operation(kernel: Id) -> BinaryOperation {
    arithmetic_operation(kernel, |first, second| first + second)
}

fn subtract_operation(kernel: Id) -> BinaryOperation {
    arithmetic_operation(kernel, |first, second| first - second)
}

fn multiply_operation(kernel: Id) -> BinaryOperation {
    arithmetic_operation(kernel, |first, second| first * second)
}

fn divide_operation(kernel: Id) -> BinaryOperation {
    arithmetic_operation(kernel, |first, second| first / second)
}

/// What the sum of each pixel's products is divided by.
#[derive(Clone, Copy)]
enum Divide {
    No,
    ByChannels,
    ByNonZeroWeights,
}

fn weighted_reduce(divide: Divide) -> BinaryOperation {
    Arc::new(move |primary, secondary, output, frame| {
        let count = primary.channels.min(secondary.channels).max(1);
        output.fill(|image, x, y, pixel| {
            let (mut sum, mut non_zero) = (0.0f32, 0usize);
            for channel in 0..count {
                let value = broadcast_sample(
                    primary,
                    image,
                    x,
                    y,
                    channel,
                    frame.primary_offset,
                    frame.primary_stride,
                    frame.primary_channel_offset,
                    1,
                    frame.primary_edge,
                );
                let weight = broadcast_sample(
                    secondary,
                    image,
                    x,
                    y,
                    channel,
                    frame.secondary_offset,
                    frame.secondary_stride,
                    frame.secondary_channel_offset,
                    1,
                    frame.secondary_edge,
                );
                sum += value * weight;
                non_zero += usize::from(weight != 0.0);
            }
            if let Some(slot) = pixel.first_mut() {
                *slot = match divide {
                    Divide::No => sum,
                    Divide::ByChannels => sum / count as f32,
                    Divide::ByNonZeroWeights => sum / non_zero.max(1) as f32,
                };
            }
        });
    })
}

fn weighted_sum_operation(kernel: Id) -> BinaryOperation {
    if whole(kernel, "doWeightedSumByNonZeroWeights", 0) != 0 {
        weighted_reduce(Divide::ByNonZeroWeights)
    } else {
        weighted_reduce(Divide::No)
    }
}

fn weighted_mean_operation(_: Id) -> BinaryOperation {
    weighted_reduce(Divide::ByChannels)
}

fn frame_of(kernel: Id) -> BinaryFrame {
    let [first, second] = BINARY_OFFSETS.read(kernel, |offsets| *offsets).unwrap_or_default();
    BinaryFrame {
        primary_offset: [first.x, first.y],
        secondary_offset: [second.x, second.y],
        primary_stride: [
            whole(kernel, "primaryStrideInPixelsX", 1),
            whole(kernel, "primaryStrideInPixelsY", 1),
        ],
        secondary_stride: [
            whole(kernel, "secondaryStrideInPixelsX", 1),
            whole(kernel, "secondaryStrideInPixelsY", 1),
        ],
        primary_channel_stride: whole(kernel, "primaryStrideInFeatureChannels", 1),
        secondary_channel_stride: whole(kernel, "secondaryStrideInFeatureChannels", 1),
        primary_channel_offset: whole(kernel, "primarySourceFeatureChannelOffset", 0),
        secondary_channel_offset: whole(kernel, "secondarySourceFeatureChannelOffset", 0),
        primary_edge: Edge::from_mode(whole(kernel, "primaryEdgeMode", 0)),
        secondary_edge: Edge::from_mode(whole(kernel, "secondaryEdgeMode", 0)),
    }
}

fn record_binary(kernel: Id, command_buffer: Id, primary: Id, secondary: Id, destination: Id) {
    let Some(layer) = binary_layer_of(kernel) else {
        return;
    };
    let (Some(first), Some(second), Some(mut target)) = (
        images::surface(primary),
        images::surface(secondary),
        images::surface(destination),
    ) else {
        return;
    };
    let (left, top, width, height) = clipped(kernel, target.width, target.height);
    if width == 0 || height == 0 {
        return;
    }
    target.images = target.images.min(first.images).min(second.images).max(1);
    let frame = frame_of(kernel);
    let operation = (layer.operation)(kernel);
    let destination_offset = whole(kernel, "destinationFeatureChannelOffset", 0);
    let channels = (layer.channels)(
        first.channels.saturating_sub(frame.primary_channel_offset),
        second.channels.saturating_sub(frame.secondary_channel_offset),
    );
    let held = [first.texture, second.texture, target.texture];
    states::record(command_buffer, &[], &[], &held, move || {
        let first_picture = first.read();
        let second_picture = second.read();
        let mut output = Picture::new(width, height, channels, target.images);
        operation(&first_picture, &second_picture, &mut output, &frame);
        if destination_offset == 0 && channels >= target.channels {
            target.write(&output, left, top);
            return;
        }
        let mut merged = target.read_part(left, top, width, height);
        for image in 0..target.images {
            for y in 0..merged.height {
                for x in 0..merged.width {
                    for channel in 0..channels.min(target.channels.saturating_sub(destination_offset)) {
                        merged.set(
                            image,
                            x,
                            y,
                            destination_offset + channel,
                            output.get(image, x, y, channel),
                        );
                    }
                }
            }
        }
        target.write(&merged, left, top);
    });
    images::note_read(primary);
    images::note_read(secondary);
}

/// Makes a broadcasted destination image and encodes a binary CNN kernel into it.
pub(super) fn encode_binary_to_new(kernel: Id, command_buffer: Id, primary: Id, secondary: Id, temporary: bool) -> Id {
    let (Some(layer), Some(first), Some(second)) = (
        binary_layer_of(kernel),
        images::surface(primary),
        images::surface(secondary),
    ) else {
        return 0;
    };
    let width = first.width.max(second.width).max(1);
    let height = first.height.max(second.height).max(1);
    let channels = (layer.channels)(
        first
            .channels
            .saturating_sub(whole(kernel, "primarySourceFeatureChannelOffset", 0)),
        second
            .channels
            .saturating_sub(whole(kernel, "secondarySourceFeatureChannelOffset", 0)),
    ) + whole(kernel, "destinationFeatureChannelOffset", 0);
    let images_count = first.images.min(second.images).max(1);
    let device = property_get(kernel, "device").unwrap_or(0) as Id;
    let descriptor = runtime::send(
        runtime::class_named("MPSImageDescriptor"),
        "imageDescriptorWithChannelFormat:width:height:featureChannels:numberOfImages:usage:",
        &[HALF, width, height, channels, images_count, 3],
    );
    let destination = images::image_from_descriptor(device, descriptor, temporary);
    record_binary(kernel, command_buffer, primary, secondary, destination);
    destination
}

extern "C" fn encode_into(this: Id, _: Sel, command_buffer: Id, primary: Id, secondary: Id, destination: Id) {
    record_binary(this, command_buffer, primary, secondary, destination);
}

extern "C" fn encode_new(this: Id, _: Sel, command_buffer: Id, primary: Id, secondary: Id) -> Id {
    encode_binary_to_new(this, command_buffer, primary, secondary, false)
}

extern "C" fn encode_batch_into(
    this: Id,
    _: Sel,
    command_buffer: Id,
    primaries: Id,
    secondaries: Id,
    destinations: Id,
) {
    let secondaries = collections::array_items(secondaries);
    let destinations = collections::array_items(destinations);
    for ((primary, secondary), destination) in collections::array_items(primaries)
        .into_iter()
        .zip(secondaries)
        .zip(destinations)
    {
        record_binary(this, command_buffer, primary, secondary, destination);
    }
}

extern "C" fn encode_batch_new(this: Id, _: Sel, command_buffer: Id, primaries: Id, secondaries: Id) -> Id {
    let secondaries = collections::array_items(secondaries);
    let made: Vec<Id> = collections::array_items(primaries)
        .into_iter()
        .zip(secondaries)
        .map(|(primary, secondary)| encode_binary_to_new(this, command_buffer, primary, secondary, false))
        .collect();
    counted::autorelease(collections::array_from(&made))
}

/// Concatenates `sources` along the feature-channel dimension into a new `MPSImage`.
pub(super) fn concatenate_images(device: Id, command_buffer: Id, sources: &[Id], temporary: bool) -> Id {
    let surfaces: Vec<_> = sources.iter().filter_map(|&image| images::surface(image)).collect();
    if surfaces.is_empty() {
        return 0;
    }
    let width = surfaces[0].width.max(1);
    let height = surfaces[0].height.max(1);
    let images_count = surfaces.iter().map(|surface| surface.images).min().unwrap_or(1).max(1);
    let total_channels: usize = surfaces.iter().map(|surface| surface.channels).sum();
    let descriptor = runtime::send(
        runtime::class_named("MPSImageDescriptor"),
        "imageDescriptorWithChannelFormat:width:height:featureChannels:numberOfImages:usage:",
        &[HALF, width, height, total_channels.max(1), images_count, 3],
    );
    let destination = images::image_from_descriptor(device, descriptor, temporary);
    let Some(target) = images::surface(destination) else {
        return destination;
    };
    let mut held: Vec<Id> = surfaces.iter().map(|surface| surface.texture).collect();
    held.push(target.texture);
    states::record(command_buffer, &[], &[], &held, move || {
        let pictures: Vec<Picture> = surfaces.iter().map(super::picture::Surface::read).collect();
        let mut output = Picture::new(width, height, total_channels.max(1), images_count);
        for image in 0..images_count {
            for y in 0..height {
                for x in 0..width {
                    let mut out_channel = 0usize;
                    for picture in &pictures {
                        for channel in 0..picture.channels {
                            if out_channel < output.channels {
                                let value = picture.sample(image, x as isize, y as isize, channel, Edge::Zero);
                                output.set(image, x, y, out_channel, value);
                                out_channel += 1;
                            }
                        }
                    }
                }
            }
        }
        target.write(&output, 0, 0);
    });
    for &source in sources {
        images::note_read(source);
    }
    destination
}
