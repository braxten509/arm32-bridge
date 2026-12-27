//! `MPSCNNKernel` and `MPSNNDefaultPadding`: what every network layer shares.
//!
//! Used by the layer kernels and the graph here. Uses `super::{images, kernel, picture, states}`.
//!
//! A layer gives an `Operation`: from a source image it computes the pixels of the destination, whose
//! pixel `(i, j)` looks at the source around `offset + (i · stride x, j · stride y)`.
//!
//! When a layer makes its own destination, its padding policy decides the size and the offset.
//!
//! Main parts, in order: `Window` and `Shape`, registering a layer, padding, making destinations,
//! encoding, and the base class's methods.

use std::sync::{Arc, Mutex, PoisonError};

use rustc_hash::FxHashMap;

use super::images;
use super::kernel::{clipped, kernel_class, offsets, whole, Offset};
use super::picture::{Edge, Picture};
use super::states;
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Strong, Whole};
use crate::apple::shared::object::{class_methods, methods, register_empty_protocol};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `MPSNNPaddingMethod` bits.
const ALIGN_TOP_LEFT: usize = 1;
const ALIGN_BOTTOM_RIGHT: usize = 2;
const REMAINDER_BOTTOM_RIGHT: usize = 12;
const SIZE_MASK: usize = 0x30;
const SIZE_VALID: usize = 0;
pub(super) const SIZE_SAME: usize = 0x10;
const SIZE_FULL: usize = 0x20;
const CUSTOM: usize = 1 << 14;
/// `MPSImageFeatureChannelFormatFloat16`.
const HALF: usize = 3;

/// Where a layer looks in its source.
#[derive(Clone, Copy, Debug)]
pub(super) struct Window {
    pub width: usize,
    pub height: usize,
    pub stride: [usize; 2],
    pub dilation: [usize; 2],
    pub offset: [isize; 2],
    pub edge: Edge,
    /// Average only what lies inside the source.
    pub inside_only: bool,
}

impl Window {
    /// The pixels a window spans, its gaps included.
    pub(super) fn span(&self) -> [usize; 2] {
        [
            (self.width.max(1) - 1) * self.dilation[0].max(1) + 1,
            (self.height.max(1) - 1) * self.dilation[1].max(1) + 1,
        ]
    }

    /// The source place of the window's first pixel for destination pixel `(x, y)`.
    pub(super) fn corner(&self, x: usize, y: usize) -> (isize, isize) {
        let [across, down] = self.span();
        (
            self.offset[0] + (x * self.stride[0]) as isize - (across / 2) as isize,
            self.offset[1] + (y * self.stride[1]) as isize - (down / 2) as isize,
        )
    }
}

/// Computes the destination's pixels from the source.
pub(super) type Operation = Arc<dyn Fn(&Picture, &mut Picture, &Window) + Send + Sync>;

/// How large a layer's destination is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    /// One window for each destination pixel.
    Around,
    /// Turned about: the destination is the larger one (a transposed convolution).
    Enlarging,
    /// One pixel, from a window as large as the source (a fully connected layer).
    Single,
    /// Scaled by `integerScaleFactorX` and `integerScaleFactorY` (upsampling).
    Scaled,
    /// Enlarged by `MPSNNPad` padding sizes.
    Padded,
    /// Reduces each row to width 1.
    ReduceRow,
    /// Reduces each column to height 1.
    ReduceColumn,
}

/// What a layer is made of.
#[derive(Clone, Copy)]
pub(super) struct Layer {
    /// Builds the operation from the kernel's settings.
    pub operation: fn(Id) -> Operation,
    /// The destination's feature channels for a source with this many.
    pub channels: fn(Id, usize) -> usize,
    pub shape: Shape,
}

/// A layer whose destination has as many channels as its source.
pub(super) fn same_channels(_: Id, channels: usize) -> usize {
    channels
}

static LAYERS: Mutex<Option<FxHashMap<Class, Layer>>> = Mutex::new(None);

pub(super) fn set_layer(class: Class, layer: Layer) {
    LAYERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(FxHashMap::default)
        .insert(class, layer);
}

fn layer_of(kernel: Id) -> Option<Layer> {
    let mut class = runtime::lock().class_of(kernel);
    let layers = LAYERS.lock().unwrap_or_else(PoisonError::into_inner);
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
    register_empty_protocol("MPSNNPadding");
    let padding = kernel_class("MPSNNDefaultPadding", "NSObject", &[("paddingMethod", Whole(16))]);
    runtime::add_protocols(padding, &[register_empty_protocol("MPSNNPadding")]);
    methods(
        padding,
        &[(
            "destinationImageDescriptorForSourceImages:sourceStates:forKernel:suggestedDescriptor:",
            default_padding_descriptor as usize,
        )],
    );
    class_methods(
        padding,
        &[
            ("paddingWithMethod:", padding_with_method as usize),
            ("paddingForTensorflowAveragePooling", tensorflow_padding as usize),
            (
                "paddingForTensorflowAveragePoolingValidOnly",
                tensorflow_valid_padding as usize,
            ),
        ],
    );
    let kernel = kernel_class(
        "MPSCNNKernel",
        "MPSKernel",
        &[
            ("kernelWidth", Whole(1)),
            ("kernelHeight", Whole(1)),
            ("strideInPixelsX", Whole(1)),
            ("strideInPixelsY", Whole(1)),
            ("dilationRateX", Whole(1)),
            ("dilationRateY", Whole(1)),
            ("destinationFeatureChannelOffset", Whole(0)),
            ("sourceFeatureChannelOffset", Whole(0)),
            ("destinationImageAllocator", Strong),
        ],
    );
    methods(
        kernel,
        &[
            ("padding", padding_of as usize),
            ("setPadding:", set_padding_of as usize),
            ("offset", offset as usize),
            ("setOffset:", set_offset as usize),
            ("clipRect", clip as usize),
            ("setClipRect:", set_clip as usize),
            ("edgeMode", edge_mode as usize),
            ("setEdgeMode:", set_edge_mode as usize),
            (
                "encodeToCommandBuffer:sourceImage:destinationImage:",
                encode_into as usize,
            ),
            ("encodeToCommandBuffer:sourceImage:", encode_new as usize),
            (
                "encodeBatchToCommandBuffer:sourceImages:destinationImages:",
                encode_batch_into as usize,
            ),
            ("encodeBatchToCommandBuffer:sourceImages:", encode_batch_new as usize),
        ],
    );
}

// The offset and clip rectangle are the ones every image kernel keeps.
extern "C" fn offset(this: Id, _: Sel) -> Offset {
    let [[x, y], _] = offsets(this);
    Offset { x, y, z: 0 }
}

extern "C" fn set_offset(this: Id, _: Sel, value: Offset) {
    super::kernel::keep_offset(this, value);
}

extern "C" fn clip(this: Id, _: Sel) -> crate::apple::graphics::metal::MetalRegion {
    super::kernel::clip_of(this)
}

extern "C" fn set_clip(this: Id, _: Sel, region: crate::apple::graphics::metal::MetalRegion) {
    super::kernel::keep_clip(this, region);
}

extern "C" fn edge_mode(this: Id, _: Sel) -> usize {
    whole(this, "edgeMode", 0)
}

extern "C" fn set_edge_mode(this: Id, _: Sel, mode: usize) {
    property_set(this, "edgeMode", mode as u64);
}

pub(super) fn default_padding(method: usize, inside_only: bool) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MPSNNDefaultPadding"));
    counted::track(object, |_| {});
    property_set(object, "paddingMethod", method as u64);
    property_set(object, "insideOnly", u64::from(inside_only));
    counted::autorelease(object)
}

extern "C" fn padding_of(this: Id, _: Sel) -> Id {
    let kept = property_get(this, "padding").unwrap_or(0) as Id;
    if kept != 0 {
        return kept;
    }
    let made = default_padding(SIZE_SAME, false);
    property_set_object(this, "padding", made);
    made
}

extern "C" fn set_padding_of(this: Id, _: Sel, policy: Id) {
    property_set_object(this, "padding", policy);
}

extern "C" fn default_padding_descriptor(this: Id, _: Sel, sources: Id, _states: Id, kernel: Id, suggested: Id) -> Id {
    if let Some(source) = collections::array_items(sources).first().copied() {
        if let (Some(layer), Some(from)) = (layer_of(kernel), images::surface(source)) {
            let method = whole(this, "paddingMethod", SIZE_SAME);
            let ([width, height], offset) = destination_size(kernel, &layer, method, [from.width, from.height]);
            super::kernel::keep_offset(
                kernel,
                Offset {
                    x: offset[0],
                    y: offset[1],
                    z: 0,
                },
            );
            if suggested != 0 {
                property_set(suggested, "width", width as u64);
                property_set(suggested, "height", height as u64);
            }
        }
    }
    suggested
}

extern "C" fn padding_with_method(_: Class, _: Sel, method: usize) -> Id {
    default_padding(method, false)
}

extern "C" fn tensorflow_padding(_: Class, _: Sel) -> Id {
    default_padding(CUSTOM | SIZE_SAME | REMAINDER_BOTTOM_RIGHT, true)
}

extern "C" fn tensorflow_valid_padding(_: Class, _: Sel) -> Id {
    default_padding(CUSTOM | SIZE_VALID, true)
}

/// The method of a kernel's padding policy.
fn method_of(kernel: Id) -> usize {
    let padding = property_get(kernel, "padding").unwrap_or(0) as Id;
    if padding == 0 || !runtime::responds(padding, "paddingMethod") {
        return SIZE_SAME;
    }
    runtime::send(padding, "paddingMethod", &[])
}

/// The size along one side and the offset that the method asks for.
pub(super) fn padded(method: usize, source: usize, span: usize, stride: usize, enlarges: bool) -> (usize, isize) {
    let stride = stride.max(1);
    let size = match method & SIZE_MASK {
        SIZE_VALID if enlarges => source.saturating_sub(1) * stride + span,
        SIZE_VALID => source.saturating_sub(span) / stride + 1,
        SIZE_FULL if enlarges => (source.saturating_sub(1) * stride + 2).saturating_sub(span).max(1),
        SIZE_FULL => (source + span).saturating_sub(2) / stride + 1,
        _ if enlarges => source * stride,
        _ => source.div_ceil(stride),
    }
    .max(1);
    // What the windows cover beyond the source, shared between its two sides.
    let covered = if enlarges {
        (source.saturating_sub(1) * stride + span) as isize - size as isize
    } else {
        ((size - 1) * stride + span) as isize - source as isize
    };
    let before = match method & 3 {
        ALIGN_TOP_LEFT => 0,
        ALIGN_BOTTOM_RIGHT => covered,
        _ if method & 0xC == REMAINDER_BOTTOM_RIGHT => covered.div_euclid(2),
        _ => (covered + 1).div_euclid(2),
    };
    // A transposed convolution's offset aligns the zero-inserted source in the window.
    let offset = if enlarges {
        before - (span.saturating_sub(1) / 2) as isize
    } else {
        (span / 2) as isize - before
    };
    (size, offset)
}

fn window_of(kernel: Id, offset: [isize; 2]) -> Window {
    let padding = property_get(kernel, "padding").unwrap_or(0) as Id;
    Window {
        width: whole(kernel, "kernelWidth", 1).max(1),
        height: whole(kernel, "kernelHeight", 1).max(1),
        stride: [
            whole(kernel, "strideInPixelsX", 1).max(1),
            whole(kernel, "strideInPixelsY", 1).max(1),
        ],
        dilation: [
            whole(kernel, "dilationRateX", 1).max(1),
            whole(kernel, "dilationRateY", 1).max(1),
        ],
        offset,
        edge: Edge::from_mode(whole(kernel, "edgeMode", 0)),
        inside_only: padding != 0 && whole(padding, "insideOnly", 0) != 0,
    }
}

/// Records one image's (or one batch of images') work into `destination`.
fn record(kernel: Id, command_buffer: Id, source: Id, destination: Id, offset: [isize; 2]) {
    let Some(layer) = layer_of(kernel) else {
        return;
    };
    let (Some(from), Some(mut to)) = (images::surface(source), images::surface(destination)) else {
        return;
    };
    let (left, top, width, height) = clipped(kernel, to.width, to.height);
    if width == 0 || height == 0 {
        return;
    }
    to.images = to.images.min(from.images).max(1);
    let window = window_of(kernel, offset);
    let operation = (layer.operation)(kernel);
    let first = whole(kernel, "destinationFeatureChannelOffset", 0);
    let skipped = whole(kernel, "sourceFeatureChannelOffset", 0);
    let channels = (layer.channels)(kernel, from.channels.saturating_sub(skipped));
    let held = [from.texture, to.texture];
    states::record(command_buffer, &[], &[], &held, move || {
        let mut picture = from.read();
        if skipped > 0 {
            picture = channels_from(&picture, skipped);
        }
        let mut output = Picture::new(width, height, channels, to.images);
        operation(&picture, &mut output, &window);
        if first == 0 && channels >= to.channels {
            to.write(&output, left, top);
            return;
        }
        // Channels before and after those computed keep what they hold.
        let mut merged = to.read_part(left, top, width, height);
        for image in 0..to.images {
            for y in 0..merged.height {
                for x in 0..merged.width {
                    for channel in 0..channels.min(to.channels.saturating_sub(first)) {
                        merged.set(image, x, y, first + channel, output.get(image, x, y, channel));
                    }
                }
            }
        }
        to.write(&merged, left, top);
    });
    images::note_read(source);
}

fn channels_from(picture: &Picture, first: usize) -> Picture {
    let channels = picture.channels.saturating_sub(first).max(1);
    let mut cut = Picture::new(picture.width, picture.height, channels, picture.images);
    for (kept, all) in cut
        .values
        .chunks_exact_mut(channels)
        .zip(picture.values.chunks_exact(picture.channels))
    {
        for (value, found) in kept.iter_mut().zip(&all[first.min(picture.channels)..]) {
            *value = *found;
        }
    }
    cut
}

extern "C" fn encode_into(this: Id, _: Sel, command_buffer: Id, source: Id, destination: Id) {
    let [offset, _] = offsets(this);
    record(this, command_buffer, source, destination, offset);
}

/// The destination's width and height and the offset, as the method asks.
fn destination_size(kernel: Id, layer: &Layer, method: usize, source: [usize; 2]) -> ([usize; 2], [isize; 2]) {
    match layer.shape {
        Shape::Single => return ([1, 1], [0, 0]),
        Shape::Scaled => {
            let factor_x = whole(kernel, "integerScaleFactorX", 1).max(1);
            let factor_y = whole(kernel, "integerScaleFactorY", 1).max(1);
            return ([source[0] * factor_x, source[1] * factor_y], [0, 0]);
        }
        Shape::Padded => {
            let [extra_x, extra_y] = super::network_operations::pad_extra_size(kernel);
            return ([source[0] + extra_x, source[1] + extra_y], [0, 0]);
        }
        Shape::ReduceRow => return ([1, source[1].max(1)], [0, 0]),
        Shape::ReduceColumn => return ([source[0].max(1), 1], [0, 0]),
        Shape::Around | Shape::Enlarging => {}
    }
    let window = window_of(kernel, [0, 0]);
    let span = window.span();
    let enlarges = layer.shape == Shape::Enlarging;
    let factor = whole(kernel, "subPixelScaleFactor", 1).max(1);
    let (width, across) = padded(method, source[0], span[0], window.stride[0], enlarges);
    let (height, down) = padded(method, source[1], span[1], window.stride[1], enlarges);
    ([width * factor, height * factor], [across, down])
}

/// Makes the destination as the padding policy says, records the work, and hands it back.
pub(super) fn encode_to_new(kernel: Id, command_buffer: Id, source: Id, temporary: bool) -> Id {
    encode_to_new_format(kernel, command_buffer, source, temporary, HALF)
}

/// Same as `encode_to_new`, letting the caller pick the destination's channel format.
pub(super) fn encode_to_new_format(
    kernel: Id,
    command_buffer: Id,
    source: Id,
    temporary: bool,
    channel_format: usize,
) -> Id {
    let (Some(layer), Some(from)) = (layer_of(kernel), images::surface(source)) else {
        return 0;
    };
    let format = if channel_format == 0 { HALF } else { channel_format };
    let method = method_of(kernel);
    let ([width, height], mut offset) = destination_size(kernel, &layer, method, [from.width, from.height]);
    super::kernel::keep_offset(
        kernel,
        Offset {
            x: offset[0],
            y: offset[1],
            z: 0,
        },
    );
    let skipped = whole(kernel, "sourceFeatureChannelOffset", 0);
    let channels = (layer.channels)(kernel, from.channels.saturating_sub(skipped))
        + whole(kernel, "destinationFeatureChannelOffset", 0);
    let device = property_get(kernel, "device").unwrap_or(0) as Id;
    let mut destination = images::temporary_image(device, width, height, channels, from.images, format);
    let padding = property_get(kernel, "padding").unwrap_or(0) as Id;
    let custom = method & CUSTOM != 0
        && runtime::responds(
            padding,
            "destinationImageDescriptorForSourceImages:sourceStates:forKernel:suggestedDescriptor:",
        );
    if custom {
        // The policy describes the destination and may set the kernel's offset.
        let suggested = runtime::send(
            runtime::class_named("MPSImageDescriptor"),
            "imageDescriptorWithChannelFormat:width:height:featureChannels:numberOfImages:usage:",
            &[format, width, height, channels, from.images, 3],
        );
        let sources = counted::autorelease(collections::array_from(&[source]));
        let descriptor = runtime::send(
            padding,
            "destinationImageDescriptorForSourceImages:sourceStates:forKernel:suggestedDescriptor:",
            &[sources, 0, kernel, suggested],
        );
        destination = images::image_from_descriptor(device, descriptor, temporary);
        [offset, _] = offsets(kernel);
    } else if !temporary {
        let descriptor = runtime::send(
            runtime::class_named("MPSImageDescriptor"),
            "imageDescriptorWithChannelFormat:width:height:featureChannels:numberOfImages:usage:",
            &[format, width, height, channels, from.images, 3],
        );
        destination = images::image_from_descriptor(device, descriptor, false);
    }
    record(kernel, command_buffer, source, destination, offset);
    destination
}

extern "C" fn encode_new(this: Id, _: Sel, command_buffer: Id, source: Id) -> Id {
    encode_to_new(this, command_buffer, source, false)
}

extern "C" fn encode_batch_into(this: Id, _: Sel, command_buffer: Id, sources: Id, destinations: Id) {
    let [offset, _] = offsets(this);
    let destinations = collections::array_items(destinations);
    for (source, destination) in collections::array_items(sources).into_iter().zip(destinations) {
        record(this, command_buffer, source, destination, offset);
    }
}

extern "C" fn encode_batch_new(this: Id, _: Sel, command_buffer: Id, sources: Id) -> Id {
    let made: Vec<Id> = collections::array_items(sources)
        .into_iter()
        .map(|source| encode_to_new(this, command_buffer, source, false))
        .collect();
    counted::autorelease(collections::array_from(&made))
}

/// Gives a kernel its window: size and stride.
pub(super) fn set_window(kernel: Id, width: usize, height: usize, stride_x: usize, stride_y: usize) {
    for (key, value) in [
        ("kernelWidth", width),
        ("kernelHeight", height),
        ("strideInPixelsX", stride_x),
        ("strideInPixelsY", stride_y),
    ] {
        property_set(kernel, key, value.max(1) as u64);
    }
}

/// Gives a kernel an app's padding policy.
pub(super) fn set_padding_policy_of(kernel: Id, policy: Id) {
    property_set_object(kernel, "padding", policy);
}
