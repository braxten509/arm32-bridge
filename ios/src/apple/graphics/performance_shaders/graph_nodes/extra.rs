//! Extra graph filter nodes: arithmetic, concatenation, reshape, pad, scale, and upsampling.
//!
//! Used by `super` (`graph_nodes`) and `super::super::graph`. Uses what `super` imports.
//!
//! Main parts: registering the extra node classes, their initializers, and per-node settings.

use super::*;
use crate::apple::core_data::collections;
use crate::apple::graphics::metal::MetalSize;
use crate::apple::graphics::performance_shaders::network_operations::ImageCoordinate;
use crate::apple::shared::per_object::PerObject;

/// Accessors of one number of an arithmetic node. The node's record keeps it, so it outlasts the node.
macro_rules! number_setting {
    ($get:ident, $set:ident, $key:literal, $usual:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> f32 {
            real(record_of(this), $key, $usual)
        }
        extern "C" fn $set(this: Id, _: Sel, value: f32) {
            set_real(record_of(this), $key, value);
        }
    };
}

/// The same for one stride.
macro_rules! stride_setting {
    ($get:ident, $set:ident, $key:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> usize {
            whole(record_of(this), $key, 1)
        }
        extern "C" fn $set(this: Id, _: Sel, value: usize) {
            property_set(record_of(this), $key, value as u64);
        }
    };
}

number_setting!(primary_scale, set_primary_scale, "primaryScale", 1.0);
number_setting!(secondary_scale, set_secondary_scale, "secondaryScale", 1.0);
number_setting!(bias, set_bias, "bias", 0.0);
number_setting!(minimum_value, set_minimum_value, "minimumValue", -f32::MAX);
number_setting!(maximum_value, set_maximum_value, "maximumValue", f32::MAX);
stride_setting!(primary_stride_x, set_primary_stride_x, "primaryStrideInPixelsX");
stride_setting!(primary_stride_y, set_primary_stride_y, "primaryStrideInPixelsY");
stride_setting!(secondary_stride_x, set_secondary_stride_x, "secondaryStrideInPixelsX");
stride_setting!(secondary_stride_y, set_secondary_stride_y, "secondaryStrideInPixelsY");
stride_setting!(
    primary_channel_stride,
    set_primary_channel_stride,
    "primaryStrideInFeatureChannels"
);
stride_setting!(
    secondary_channel_stride,
    set_secondary_channel_stride,
    "secondaryStrideInFeatureChannels"
);

fn register_arithmetic_settings(class: Class) {
    methods(
        class,
        &[
            ("primaryScale", primary_scale as usize),
            ("setPrimaryScale:", set_primary_scale as usize),
            ("secondaryScale", secondary_scale as usize),
            ("setSecondaryScale:", set_secondary_scale as usize),
            ("bias", bias as usize),
            ("setBias:", set_bias as usize),
            ("minimumValue", minimum_value as usize),
            ("setMinimumValue:", set_minimum_value as usize),
            ("maximumValue", maximum_value as usize),
            ("setMaximumValue:", set_maximum_value as usize),
            ("primaryStrideInPixelsX", primary_stride_x as usize),
            ("setPrimaryStrideInPixelsX:", set_primary_stride_x as usize),
            ("primaryStrideInPixelsY", primary_stride_y as usize),
            ("setPrimaryStrideInPixelsY:", set_primary_stride_y as usize),
            ("secondaryStrideInPixelsX", secondary_stride_x as usize),
            ("setSecondaryStrideInPixelsX:", set_secondary_stride_x as usize),
            ("secondaryStrideInPixelsY", secondary_stride_y as usize),
            ("setSecondaryStrideInPixelsY:", set_secondary_stride_y as usize),
            ("primaryStrideInFeatureChannels", primary_channel_stride as usize),
            (
                "setPrimaryStrideInFeatureChannels:",
                set_primary_channel_stride as usize,
            ),
            ("secondaryStrideInFeatureChannels", secondary_channel_stride as usize),
            (
                "setSecondaryStrideInFeatureChannels:",
                set_secondary_channel_stride as usize,
            ),
        ],
    );
}

/// Pad geometry stored on a pad filter record.
#[derive(Clone, Copy, Default)]
pub(in crate::apple::graphics::performance_shaders) struct PadNodeSettings {
    pub before: ImageCoordinate,
    pub after: ImageCoordinate,
    pub edge_mode: usize,
    pub fill: f32,
}

static NODE_SOURCES: PerObject<Vec<Id>> = PerObject::new();
static PAD_NODE_SETTINGS: PerObject<PadNodeSettings> = PerObject::new();

pub(in crate::apple::graphics::performance_shaders) fn record_sources(record: Id) -> Vec<Id> {
    if let Some(list) = NODE_SOURCES.read(record, Clone::clone) {
        if !list.is_empty() {
            return list;
        }
    }
    let single = property_get(record, "source").unwrap_or(0) as Id;
    if single != 0 {
        vec![single]
    } else {
        Vec::new()
    }
}

pub(in crate::apple::graphics::performance_shaders) fn pad_node_settings(record: Id) -> PadNodeSettings {
    PAD_NODE_SETTINGS.read(record, |settings| *settings).unwrap_or_default()
}

pub(super) fn register_extra_nodes() {
    let arithmetic = kernel_class("MPSNNBinaryArithmeticNode", "MPSNNFilterNode", &[]);
    register_arithmetic_settings(arithmetic);
    makers(
        arithmetic,
        "initWithSources:",
        init_multi_sources as usize,
        "nodeWithSources:",
        multi_sources_node as usize,
    );
    makers(
        arithmetic,
        "initWithLeftSource:rightSource:",
        init_pair_sources as usize,
        "nodeWithLeftSource:rightSource:",
        pair_sources_node as usize,
    );
    for name in [
        "MPSNNAdditionNode",
        "MPSNNSubtractionNode",
        "MPSNNMultiplicationNode",
        "MPSNNDivisionNode",
    ] {
        kernel_class(name, "MPSNNBinaryArithmeticNode", &[]);
    }

    let concatenation = kernel_class("MPSNNConcatenationNode", "MPSNNFilterNode", &[]);
    makers(
        concatenation,
        "initWithSources:",
        init_multi_sources as usize,
        "nodeWithSources:",
        multi_sources_node as usize,
    );

    let reshape = kernel_class("MPSNNReshapeNode", "MPSNNFilterNode", &[]);
    makers(
        reshape,
        "initWithSource:resultWidth:resultHeight:resultFeatureChannels:",
        init_reshape as usize,
        "nodeWithSource:resultWidth:resultHeight:resultFeatureChannels:",
        reshape_node as usize,
    );

    let pad = kernel_class("MPSNNPadNode", "MPSNNFilterNode", &[]);
    methods(
        pad,
        &[
            ("fillValue", pad_fill_value as usize),
            ("setFillValue:", set_pad_fill_value as usize),
        ],
    );
    makers(
        pad,
        "initWithSource:paddingSizeBefore:paddingSizeAfter:edgeMode:",
        init_pad_node as usize,
        "nodeWithSource:paddingSizeBefore:paddingSizeAfter:edgeMode:",
        pad_node as usize,
    );

    let scale = kernel_class("MPSNNScaleNode", "MPSNNFilterNode", &[]);
    makers(
        scale,
        "initWithSource:outputSize:",
        init_scale as usize,
        "nodeWithSource:outputSize:",
        scale_node as usize,
    );
    makers(
        scale,
        "initWithSource:transformProvider:outputSize:",
        init_scale_transformed as usize,
        "nodeWithSource:transformProvider:outputSize:",
        scale_transformed_node as usize,
    );
    for name in ["MPSNNBilinearScaleNode", "MPSNNLanczosScaleNode"] {
        kernel_class(name, "MPSNNScaleNode", &[]);
    }

    for name in ["MPSCNNUpsamplingNearestNode", "MPSCNNUpsamplingBilinearNode"] {
        let class = kernel_class(name, "MPSNNFilterNode", &[]);
        makers(
            class,
            "initWithSource:integerScaleFactorX:integerScaleFactorY:",
            init_upsample as usize,
            "nodeWithSource:integerScaleFactorX:integerScaleFactorY:",
            upsample_node as usize,
        );
        if name == "MPSCNNUpsamplingBilinearNode" {
            makers(
                class,
                "initWithSource:integerScaleFactorX:integerScaleFactorY:alignCorners:",
                init_upsample_aligned as usize,
                "nodeWithSource:integerScaleFactorX:integerScaleFactorY:alignCorners:",
                upsample_aligned_node as usize,
            );
        }
    }

    runtime::on_object_finished(|dead| {
        if let Some(sources) = NODE_SOURCES.forget(dead) {
            for source in sources {
                if source != 0 {
                    counted::release(source);
                }
            }
        }
        PAD_NODE_SETTINGS.forget(dead);
    });
}

fn store_sources(record: Id, sources: &[Id]) {
    let retained: Vec<Id> = sources
        .iter()
        .copied()
        .filter(|&item| item != 0)
        .map(counted::retain)
        .collect();
    if let Some(&first) = retained.first() {
        property_set_object(record, "source", first);
    }
    let old = NODE_SOURCES.read(record, Clone::clone).unwrap_or_default();
    NODE_SOURCES.set(record, retained);
    for source in old {
        if source != 0 {
            counted::release(source);
        }
    }
}

extern "C" fn init_multi_sources(this: Id, _: Sel, sources: Id) -> Id {
    let items = collections::array_items(sources);
    let record = set_up(this, items.first().copied().unwrap_or(0));
    store_sources(record, &items);
    this
}
node_maker!(multi_sources_node, init_multi_sources(sources: Id));

extern "C" fn init_pair_sources(this: Id, _: Sel, left: Id, right: Id) -> Id {
    let record = set_up(this, left);
    store_sources(record, &[left, right]);
    this
}
node_maker!(pair_sources_node, init_pair_sources(left: Id, right: Id));

extern "C" fn init_reshape(this: Id, _: Sel, source: Id, width: usize, height: usize, channels: usize) -> Id {
    keep_sizes(set_up(this, source), &[width, height, channels]);
    this
}
node_maker!(reshape_node, init_reshape(source: Id, width: usize, height: usize, channels: usize));

extern "C" fn init_pad_node(
    this: Id,
    _: Sel,
    source: Id,
    before: ImageCoordinate,
    after: ImageCoordinate,
    edge_mode: usize,
) -> Id {
    let record = set_up(this, source);
    PAD_NODE_SETTINGS.set(
        record,
        PadNodeSettings {
            before,
            after,
            edge_mode,
            fill: 0.0,
        },
    );
    this
}
node_maker!(pad_node, init_pad_node(source: Id, before: ImageCoordinate, after: ImageCoordinate, edge_mode: usize));

extern "C" fn pad_fill_value(this: Id, _: Sel) -> f32 {
    pad_node_settings(record_of(this)).fill
}

extern "C" fn set_pad_fill_value(this: Id, _: Sel, value: f32) {
    PAD_NODE_SETTINGS.with(record_of(this), |settings| settings.fill = value);
}

extern "C" fn init_scale(this: Id, _: Sel, source: Id, output_size: MetalSize) -> Id {
    keep_sizes(
        set_up(this, source),
        &[output_size.width, output_size.height, output_size.depth],
    );
    this
}
node_maker!(scale_node, init_scale(source: Id, output_size: MetalSize));

extern "C" fn init_scale_transformed(this: Id, selector: Sel, source: Id, _provider: Id, output_size: MetalSize) -> Id {
    init_scale(this, selector, source, output_size)
}
node_maker!(scale_transformed_node, init_scale_transformed(source: Id, provider: Id, output_size: MetalSize));

extern "C" fn init_upsample(this: Id, _: Sel, source: Id, factor_x: usize, factor_y: usize) -> Id {
    let record = set_up(this, source);
    keep_sizes(record, &[factor_x, factor_y]);
    property_set(record, "third", 0);
    this
}
node_maker!(upsample_node, init_upsample(source: Id, factor_x: usize, factor_y: usize));

extern "C" fn init_upsample_aligned(
    this: Id,
    _: Sel,
    source: Id,
    factor_x: usize,
    factor_y: usize,
    align_corners: u8,
) -> Id {
    let record = set_up(this, source);
    keep_sizes(record, &[factor_x, factor_y]);
    property_set(record, "third", u64::from(align_corners != 0));
    this
}
node_maker!(upsample_aligned_node, init_upsample_aligned(source: Id, factor_x: usize, factor_y: usize, align_corners: u8));
