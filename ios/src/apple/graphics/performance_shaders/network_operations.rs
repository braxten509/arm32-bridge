//! Neural network layers that take one image: upsampling, reshape, pad and reductions.
//!
//! Upsampling is nearest or bilinear; the reductions go across feature channels, rows or columns.
//!
//! Used by `super::register` and `super::graph`. Uses `super::{kernel, network_kernels, picture}`.
//!
//! Main parts, in order: registration, upsampling, reshape, pad, and unary reductions.

use std::sync::Arc;

use super::kernel::{also_carry, keep_numbers, kernel_class, numbers, real, set_real, start, whole};
use super::network_kernels::{same_channels, set_layer, Layer, Operation, Shape};
use super::picture::Edge;
use crate::apple::core_data::data;
use crate::apple::graphics::metal::{MetalOrigin, MetalRegion, MetalSize};
use crate::apple::shared::described::Kind::{Flag, Single, Whole};
use crate::apple::shared::object::methods;
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MPSImageCoordinate`: x, y, and feature channel count.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct ImageCoordinate {
    pub x: usize,
    pub y: usize,
    pub channel: usize,
}

#[derive(Clone, Copy, Default)]
struct PadBounds {
    before: ImageCoordinate,
    after: ImageCoordinate,
}

/// `MPSImageEdgeModeConstant`.
const CONSTANT_EDGE_MODE: u64 = 5;

static PAD_BOUNDS: PerObject<PadBounds> = PerObject::new();
static SOURCE_CLIPS: PerObject<Option<MetalRegion>> = PerObject::new();

pub(super) fn register() {
    register_upsampling();
    register_reshape_and_pad();
    register_reductions();
    also_carry(|from, to| {
        PAD_BOUNDS.carry(from, to);
        SOURCE_CLIPS.carry(from, to);
    });
    runtime::on_object_finished(|dead| {
        PAD_BOUNDS.forget(dead);
        SOURCE_CLIPS.forget(dead);
    });
}

fn register_upsampling() {
    let base = kernel_class(
        "MPSCNNUpsampling",
        "MPSCNNKernel",
        &[
            ("integerScaleFactorX", Whole(1)),
            ("integerScaleFactorY", Whole(1)),
            ("alignCorners", Flag(false)),
        ],
    );
    methods(
        base,
        &[
            ("scaleFactorX", scale_factor_x as usize),
            ("scaleFactorY", scale_factor_y as usize),
        ],
    );
    let nearest = kernel_class("MPSCNNUpsamplingNearest", "MPSCNNUpsampling", &[]);
    methods(
        nearest,
        &[(
            "initWithDevice:integerScaleFactorX:integerScaleFactorY:",
            init_upsampling as usize,
        )],
    );
    set_layer(
        nearest,
        Layer {
            operation: upsample_nearest,
            channels: same_channels,
            shape: Shape::Scaled,
        },
    );
    let bilinear = kernel_class("MPSCNNUpsamplingBilinear", "MPSCNNUpsampling", &[]);
    methods(
        bilinear,
        &[
            (
                "initWithDevice:integerScaleFactorX:integerScaleFactorY:",
                init_upsampling as usize,
            ),
            (
                "initWithDevice:integerScaleFactorX:integerScaleFactorY:alignCorners:",
                init_upsampling_aligned as usize,
            ),
        ],
    );
    set_layer(
        bilinear,
        Layer {
            operation: upsample_bilinear,
            channels: same_channels,
            shape: Shape::Scaled,
        },
    );
}

fn register_reshape_and_pad() {
    let reshape = kernel_class("MPSNNReshape", "MPSCNNKernel", &[]);
    methods(reshape, &[("initWithDevice:", init_plain as usize)]);
    set_layer(
        reshape,
        Layer {
            operation: reshape_operation,
            channels: same_channels,
            shape: Shape::Around,
        },
    );

    let pad = kernel_class("MPSNNPad", "MPSCNNKernel", &[("fillValue", Single(0.0))]);
    methods(
        pad,
        &[
            ("initWithDevice:", init_plain as usize),
            (
                "initWithDevice:paddingSizeBefore:paddingSizeAfter:fillValueArray:",
                init_pad as usize,
            ),
            ("paddingSizeBefore", pad_before as usize),
            ("setPaddingSizeBefore:", set_pad_before as usize),
            ("paddingSizeAfter", pad_after as usize),
            ("setPaddingSizeAfter:", set_pad_after as usize),
        ],
    );
    set_layer(
        pad,
        Layer {
            operation: pad_operation,
            channels: pad_channels,
            shape: Shape::Padded,
        },
    );
}

fn register_reductions() {
    let base = kernel_class("MPSNNReduceUnary", "MPSCNNKernel", &[]);
    methods(
        base,
        &[
            ("initWithDevice:", init_plain as usize),
            ("clipRectSource", clip_source as usize),
            ("setClipRectSource:", set_clip_source as usize),
        ],
    );
    for (name, operation) in [
        (
            "MPSNNReduceFeatureChannelsMin",
            reduce_channels_min as fn(Id) -> Operation,
        ),
        ("MPSNNReduceFeatureChannelsMax", reduce_channels_max),
        ("MPSNNReduceFeatureChannelsSum", reduce_channels_sum),
        ("MPSNNReduceFeatureChannelsMean", reduce_channels_mean),
        ("MPSNNReduceFeatureChannelsArgumentMin", reduce_channels_argmin),
        ("MPSNNReduceFeatureChannelsArgumentMax", reduce_channels_argmax),
    ] {
        let class = kernel_class(name, "MPSNNReduceUnary", &[]);
        set_layer(
            class,
            Layer {
                operation,
                channels: single_channel,
                shape: Shape::Around,
            },
        );
    }
    for (name, operation) in [
        ("MPSNNReduceRowMin", reduce_row_min as fn(Id) -> Operation),
        ("MPSNNReduceRowMax", reduce_row_max),
        ("MPSNNReduceRowSum", reduce_row_sum),
        ("MPSNNReduceRowMean", reduce_row_mean),
    ] {
        let class = kernel_class(name, "MPSNNReduceUnary", &[]);
        set_layer(
            class,
            Layer {
                operation,
                channels: same_channels,
                shape: Shape::ReduceRow,
            },
        );
    }
    for (name, operation) in [
        ("MPSNNReduceColumnMin", reduce_column_min as fn(Id) -> Operation),
        ("MPSNNReduceColumnMax", reduce_column_max),
        ("MPSNNReduceColumnSum", reduce_column_sum),
        ("MPSNNReduceColumnMean", reduce_column_mean),
    ] {
        let class = kernel_class(name, "MPSNNReduceUnary", &[]);
        set_layer(
            class,
            Layer {
                operation,
                channels: same_channels,
                shape: Shape::ReduceColumn,
            },
        );
    }
}

fn single_channel(_: Id, _: usize) -> usize {
    1
}

fn pad_channels(kernel: Id, channels: usize) -> usize {
    let bounds = PAD_BOUNDS.read(kernel, |bounds| *bounds).unwrap_or_default();
    channels + bounds.before.channel + bounds.after.channel
}

/// Extra spatial padding of an `MPSNNPad` kernel: `(width_extra, height_extra)`.
pub(super) fn pad_extra_size(kernel: Id) -> [usize; 2] {
    let bounds = PAD_BOUNDS.read(kernel, |bounds| *bounds).unwrap_or_default();
    [bounds.before.x + bounds.after.x, bounds.before.y + bounds.after.y]
}

extern "C" fn init_plain(this: Id, _: Sel, device: Id) -> Id {
    start(this, device)
}

extern "C" fn scale_factor_x(this: Id, _: Sel) -> f64 {
    whole(this, "integerScaleFactorX", 1).max(1) as f64
}

extern "C" fn scale_factor_y(this: Id, _: Sel) -> f64 {
    whole(this, "integerScaleFactorY", 1).max(1) as f64
}

extern "C" fn init_upsampling(this: Id, _: Sel, device: Id, factor_x: usize, factor_y: usize) -> Id {
    start(this, device);
    property_set(this, "integerScaleFactorX", factor_x.max(1) as u64);
    property_set(this, "integerScaleFactorY", factor_y.max(1) as u64);
    property_set(this, "alignCorners", 0);
    this
}

extern "C" fn init_upsampling_aligned(
    this: Id,
    _: Sel,
    device: Id,
    factor_x: usize,
    factor_y: usize,
    align_corners: u8,
) -> Id {
    init_upsampling(this, 0, device, factor_x, factor_y);
    property_set(this, "alignCorners", u64::from(align_corners != 0));
    this
}

fn upsample_nearest(kernel: Id) -> Operation {
    let factor_x = whole(kernel, "integerScaleFactorX", 1).max(1);
    let factor_y = whole(kernel, "integerScaleFactorY", 1).max(1);
    Arc::new(move |source, output, window| {
        output.fill(|image, x, y, pixel| {
            let at_x = (x / factor_x) as isize + window.offset[0];
            let at_y = (y / factor_y) as isize + window.offset[1];
            for (channel, slot) in pixel.iter_mut().enumerate() {
                *slot = source.sample(image, at_x, at_y, channel, Edge::Clamp);
            }
        });
    })
}

fn upsample_bilinear(kernel: Id) -> Operation {
    let factor_x = whole(kernel, "integerScaleFactorX", 1).max(1) as f32;
    let factor_y = whole(kernel, "integerScaleFactorY", 1).max(1) as f32;
    let align_corners = whole(kernel, "alignCorners", 0) != 0;
    Arc::new(move |source, output, window| {
        let (out_width, out_height) = (output.width, output.height);
        output.fill(|image, x, y, pixel| {
            let source_x = if align_corners && out_width > 1 {
                x as f32 * (source.width.saturating_sub(1) as f32) / ((out_width - 1) as f32)
            } else {
                (x as f32 + 0.5) / factor_x - 0.5
            } + window.offset[0] as f32;
            let source_y = if align_corners && out_height > 1 {
                y as f32 * (source.height.saturating_sub(1) as f32) / ((out_height - 1) as f32)
            } else {
                (y as f32 + 0.5) / factor_y - 0.5
            } + window.offset[1] as f32;
            for (channel, slot) in pixel.iter_mut().enumerate() {
                *slot = source.between(image, source_x, source_y, channel, Edge::Clamp);
            }
        });
    })
}

fn reshape_operation(_: Id) -> Operation {
    Arc::new(move |source, output, _| {
        let per_source = source.width * source.height * source.channels;
        let per_output = output.width * output.height * output.channels;
        let copied = per_source.min(per_output);
        for image in 0..output.images {
            let source_image = image.min(source.images.saturating_sub(1));
            let source_start = source_image * per_source;
            let output_start = image * per_output;
            output.values[output_start..output_start + copied]
                .copy_from_slice(&source.values[source_start..source_start + copied]);
        }
    })
}

extern "C" fn init_pad(
    this: Id,
    _: Sel,
    device: Id,
    before: ImageCoordinate,
    after: ImageCoordinate,
    fill_array: Id,
) -> Id {
    start(this, device);
    PAD_BOUNDS.set(this, PadBounds { before, after });
    if fill_array != 0 {
        let bytes = data::bytes(fill_array);
        let values: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect();
        keep_numbers(this, "fillValues", values);
        // Fill values only mean something with `MPSImageEdgeModeConstant`.
        property_set(this, "edgeMode", CONSTANT_EDGE_MODE);
    }
    this
}

extern "C" fn pad_before(this: Id, _: Sel) -> ImageCoordinate {
    PAD_BOUNDS.read(this, |bounds| bounds.before).unwrap_or_default()
}

extern "C" fn set_pad_before(this: Id, _: Sel, value: ImageCoordinate) {
    PAD_BOUNDS.with(this, |bounds| bounds.before = value);
}

extern "C" fn pad_after(this: Id, _: Sel) -> ImageCoordinate {
    PAD_BOUNDS.read(this, |bounds| bounds.after).unwrap_or_default()
}

extern "C" fn set_pad_after(this: Id, _: Sel, value: ImageCoordinate) {
    PAD_BOUNDS.with(this, |bounds| bounds.after = value);
}

pub(super) fn set_pad_settings(
    kernel: Id,
    before: ImageCoordinate,
    after: ImageCoordinate,
    edge_mode: usize,
    fill: f32,
) {
    PAD_BOUNDS.set(kernel, PadBounds { before, after });
    property_set(kernel, "edgeMode", edge_mode as u64);
    set_real(kernel, "fillValue", fill);
}

fn pad_operation(kernel: Id) -> Operation {
    let bounds = PAD_BOUNDS.read(kernel, |bounds| *bounds).unwrap_or_default();
    let default_fill = real(kernel, "fillValue", 0.0);
    let fill_values = numbers(kernel, "fillValues");
    Arc::new(move |source, output, window| {
        output.fill(|image, x, y, pixel| {
            let at_x = x as isize + window.offset[0] - bounds.before.x as isize;
            let at_y = y as isize + window.offset[1] - bounds.before.y as isize;
            for (channel, slot) in pixel.iter_mut().enumerate() {
                let fill = fill_values.get(channel).copied().unwrap_or(default_fill);
                let source_channel = channel as isize - bounds.before.channel as isize;
                if source_channel < 0 || source_channel as usize >= source.channels {
                    *slot = fill;
                    continue;
                }
                let place_x = window.edge.place(at_x, source.width);
                let place_y = window.edge.place(at_y, source.height);
                *slot = match (place_x, place_y) {
                    (Some(sx), Some(sy)) => source.get(
                        image.min(source.images.saturating_sub(1)),
                        sx,
                        sy,
                        source_channel as usize,
                    ),
                    _ if window.edge == Edge::Constant => fill,
                    _ => 0.0,
                };
            }
        });
    })
}

extern "C" fn clip_source(this: Id, _: Sel) -> MetalRegion {
    SOURCE_CLIPS
        .read(this, |region| *region)
        .flatten()
        .unwrap_or(MetalRegion {
            origin: MetalOrigin::default(),
            size: MetalSize {
                width: usize::MAX,
                height: usize::MAX,
                depth: usize::MAX,
            },
        })
}

extern "C" fn set_clip_source(this: Id, _: Sel, region: MetalRegion) {
    SOURCE_CLIPS.set(this, Some(region));
}

fn source_bounds(region: Option<MetalRegion>, width: usize, height: usize) -> [usize; 4] {
    let Some(region) = region else {
        return [0, 0, width, height];
    };
    let left = region.origin.x.min(width);
    let top = region.origin.y.min(height);
    [
        left,
        top,
        region.size.width.min(width - left),
        region.size.height.min(height - top),
    ]
}

#[derive(Clone, Copy)]
enum ReduceKind {
    Min,
    Max,
    Sum,
    Mean,
    ArgMin,
    ArgMax,
}

fn fold_values(values: impl Iterator<Item = f32>, kind: ReduceKind) -> f32 {
    match kind {
        ReduceKind::Min => values.fold(f32::INFINITY, f32::min),
        ReduceKind::Max => values.fold(f32::NEG_INFINITY, f32::max),
        ReduceKind::Sum => values.sum(),
        ReduceKind::Mean => {
            let (mut total, mut count) = (0.0f64, 0usize);
            for value in values {
                total += f64::from(value);
                count += 1;
            }
            (total / count.max(1) as f64) as f32
        }
        ReduceKind::ArgMin => {
            let (mut best_index, mut best_value) = (0usize, f32::INFINITY);
            for (index, value) in values.enumerate() {
                if value < best_value {
                    best_value = value;
                    best_index = index;
                }
            }
            best_index as f32
        }
        ReduceKind::ArgMax => {
            let (mut best_index, mut best_value) = (0usize, f32::NEG_INFINITY);
            for (index, value) in values.enumerate() {
                if value > best_value {
                    best_value = value;
                    best_index = index;
                }
            }
            best_index as f32
        }
    }
}

fn reduce_channels(kernel: Id, kind: ReduceKind) -> Operation {
    let region = SOURCE_CLIPS.read(kernel, |region| *region).flatten();
    Arc::new(move |source, output, window| {
        let [left, top, _, _] = source_bounds(region, source.width, source.height);
        output.fill(|image, x, y, pixel| {
            let at_x = (left + x) as isize + window.offset[0];
            let at_y = (top + y) as isize + window.offset[1];
            let answer = fold_values(
                (0..source.channels).map(|channel| source.sample(image, at_x, at_y, channel, window.edge)),
                kind,
            );
            if let Some(slot) = pixel.first_mut() {
                *slot = answer;
            }
        });
    })
}

fn reduce_spatial(kernel: Id, across_rows: bool, kind: ReduceKind) -> Operation {
    let region = SOURCE_CLIPS.read(kernel, |region| *region).flatten();
    Arc::new(move |source, output, window| {
        let [left, top, width, height] = source_bounds(region, source.width, source.height);
        output.fill(|image, x, y, pixel| {
            for (channel, slot) in pixel.iter_mut().enumerate() {
                *slot = if across_rows {
                    let at_y = (top + y) as isize + window.offset[1];
                    fold_values(
                        (0..width).map(|across| {
                            source.sample(
                                image,
                                (left + across) as isize + window.offset[0],
                                at_y,
                                channel,
                                window.edge,
                            )
                        }),
                        kind,
                    )
                } else {
                    let at_x = (left + x) as isize + window.offset[0];
                    fold_values(
                        (0..height).map(|down| {
                            source.sample(
                                image,
                                at_x,
                                (top + down) as isize + window.offset[1],
                                channel,
                                window.edge,
                            )
                        }),
                        kind,
                    )
                };
            }
        });
    })
}

fn reduce_channels_min(kernel: Id) -> Operation {
    reduce_channels(kernel, ReduceKind::Min)
}
fn reduce_channels_max(kernel: Id) -> Operation {
    reduce_channels(kernel, ReduceKind::Max)
}
fn reduce_channels_sum(kernel: Id) -> Operation {
    reduce_channels(kernel, ReduceKind::Sum)
}
fn reduce_channels_mean(kernel: Id) -> Operation {
    reduce_channels(kernel, ReduceKind::Mean)
}
fn reduce_channels_argmin(kernel: Id) -> Operation {
    reduce_channels(kernel, ReduceKind::ArgMin)
}
fn reduce_channels_argmax(kernel: Id) -> Operation {
    reduce_channels(kernel, ReduceKind::ArgMax)
}
fn reduce_row_min(kernel: Id) -> Operation {
    reduce_spatial(kernel, true, ReduceKind::Min)
}
fn reduce_row_max(kernel: Id) -> Operation {
    reduce_spatial(kernel, true, ReduceKind::Max)
}
fn reduce_row_sum(kernel: Id) -> Operation {
    reduce_spatial(kernel, true, ReduceKind::Sum)
}
fn reduce_row_mean(kernel: Id) -> Operation {
    reduce_spatial(kernel, true, ReduceKind::Mean)
}
fn reduce_column_min(kernel: Id) -> Operation {
    reduce_spatial(kernel, false, ReduceKind::Min)
}
fn reduce_column_max(kernel: Id) -> Operation {
    reduce_spatial(kernel, false, ReduceKind::Max)
}
fn reduce_column_sum(kernel: Id) -> Operation {
    reduce_spatial(kernel, false, ReduceKind::Sum)
}
fn reduce_column_mean(kernel: Id) -> Operation {
    reduce_spatial(kernel, false, ReduceKind::Mean)
}
