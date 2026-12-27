//! The graph's nodes: `MPSNNImageNode`, `MPSNNStateNode` and the filter nodes of each layer.
//!
//! Used by `super::register` and `super::graph`. Uses `super::{network_kernels, network_layers,
//! network_weights, neurons}`.
//!
//! A filter node keeps what it is made of on a record object that its result image also holds, so an
//! image node alone keeps the whole chain before it alive, and nothing holds itself.
//!
//! Main parts, in order: `Maker`, registering, image nodes, filter nodes, and each layer's initializers.

use super::kernel::{kernel_class, real, set_real, whole};
use super::network_layers::{describe_neuron, describe_slopes};
use super::neurons;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Single, Strong, Whole};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Which kernel a record stands for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Maker {
    Convolution,
    FullyConnected,
    Transposed,
    Binary,
    BinaryConnected,
    Max,
    Average,
    Length,
    DilatedMax,
    Neuron,
    SoftMax,
    LogSoftMax,
    Spatial,
    CrossChannel,
    Contrast,
    Batch,
    Instance,
    Group,
    Addition,
    Subtraction,
    Multiplication,
    Division,
    Concatenation,
    Reshape,
    Pad,
    BilinearScale,
    LanczosScale,
    UpsamplingNearest,
    UpsamplingBilinear,
}

const MAKERS: [(Maker, &str); 29] = [
    (Maker::Convolution, "MPSCNNConvolutionNode"),
    (Maker::FullyConnected, "MPSCNNFullyConnectedNode"),
    (Maker::Transposed, "MPSCNNConvolutionTransposeNode"),
    (Maker::Binary, "MPSCNNBinaryConvolutionNode"),
    (Maker::BinaryConnected, "MPSCNNBinaryFullyConnectedNode"),
    (Maker::Max, "MPSCNNPoolingMaxNode"),
    (Maker::Average, "MPSCNNPoolingAverageNode"),
    (Maker::Length, "MPSCNNPoolingL2NormNode"),
    (Maker::DilatedMax, "MPSCNNDilatedPoolingMaxNode"),
    (Maker::Neuron, "MPSCNNNeuronNode"),
    (Maker::SoftMax, "MPSCNNSoftMaxNode"),
    (Maker::LogSoftMax, "MPSCNNLogSoftMaxNode"),
    (Maker::Spatial, "MPSCNNSpatialNormalizationNode"),
    (Maker::CrossChannel, "MPSCNNCrossChannelNormalizationNode"),
    (Maker::Contrast, "MPSCNNLocalContrastNormalizationNode"),
    (Maker::Batch, "MPSCNNBatchNormalizationNode"),
    (Maker::Instance, "MPSCNNInstanceNormalizationNode"),
    (Maker::Group, "MPSCNNGroupNormalizationNode"),
    (Maker::Addition, "MPSNNAdditionNode"),
    (Maker::Subtraction, "MPSNNSubtractionNode"),
    (Maker::Multiplication, "MPSNNMultiplicationNode"),
    (Maker::Division, "MPSNNDivisionNode"),
    (Maker::Concatenation, "MPSNNConcatenationNode"),
    (Maker::Reshape, "MPSNNReshapeNode"),
    (Maker::Pad, "MPSNNPadNode"),
    (Maker::BilinearScale, "MPSNNBilinearScaleNode"),
    (Maker::LanczosScale, "MPSNNLanczosScaleNode"),
    (Maker::UpsamplingNearest, "MPSCNNUpsamplingNearestNode"),
    (Maker::UpsamplingBilinear, "MPSCNNUpsamplingBilinearNode"),
];

impl Maker {
    pub(super) fn of_record(record: Id) -> Maker {
        MAKERS[whole(record, "maker", 0).min(MAKERS.len() - 1)].0
    }

    fn of_node(node: Id) -> Maker {
        MAKERS
            .iter()
            .find(|(_, name)| runtime::is_kind_of(node, runtime::class_named(name)))
            .map_or(Maker::Convolution, |&(maker, _)| maker)
    }
}

/// A class method that makes a node of the receiving class and initializes it.
macro_rules! node_maker {
    ($name:ident, $init:ident($($argument:ident: $kind:ty),*)) => {
        #[allow(clippy::too_many_arguments)]
        extern "C" fn $name(class: Class, selector: Sel, $($argument: $kind),*) -> Id {
            let node = runtime::alloc_instance(class);
            let node = runtime::send(node, "init", &[]) as Id;
            counted::autorelease($init(node, selector, $($argument),*))
        }
    };
}

// After `node_maker`, which the node classes in here are made with.
mod extra;
use extra::register_extra_nodes;
pub(super) use extra::{pad_node_settings, record_sources};

/// Registers an initializer and the class method that goes with it.
fn makers(class: Class, initializer: &str, init: usize, node: &str, make: usize) {
    methods(class, &[(initializer, init)]);
    class_methods(class, &[(node, make)]);
}

pub(super) fn register() {
    kernel_class(
        "GameBridgeFilterRecord",
        "NSObject",
        &[
            ("maker", Whole(0)),
            ("source", Strong),
            ("weights", Strong),
            ("padding", Strong),
            ("neuron", Strong),
            ("first", Whole(1)),
            ("second", Whole(1)),
            ("third", Whole(1)),
            ("fourth", Whole(1)),
            ("fifth", Whole(1)),
            ("sixth", Whole(1)),
            ("scale", Single(1.0)),
            ("primaryScale", Single(1.0)),
            ("secondaryScale", Single(1.0)),
            ("bias", Single(0.0)),
            ("minimumValue", Single(-f32::MAX)),
            ("maximumValue", Single(f32::MAX)),
            ("primaryStrideInPixelsX", Whole(1)),
            ("primaryStrideInPixelsY", Whole(1)),
            ("secondaryStrideInPixelsX", Whole(1)),
            ("secondaryStrideInPixelsY", Whole(1)),
            ("primaryStrideInFeatureChannels", Whole(1)),
            ("secondaryStrideInFeatureChannels", Whole(1)),
        ],
    );
    register_images();
    register_filters();
}

fn register_images() {
    let image = kernel_class(
        "MPSNNImageNode",
        "NSObject",
        &[
            ("handle", Strong),
            ("record", Strong),
            ("format", Whole(0)),
            ("exportFromGraph", Flag(false)),
            ("synchronizeResource", Flag(false)),
            ("stopGradient", Flag(false)),
            ("imageAllocator", Strong),
        ],
    );
    methods(image, &[("initWithHandle:", init_image as usize)]);
    class_methods(
        image,
        &[
            ("nodeWithHandle:", image_node as usize),
            ("exportedNodeWithHandle:", exported_node as usize),
        ],
    );
    let state = kernel_class("MPSNNStateNode", "NSObject", &[("handle", Strong)]);
    methods(state, &[("initWithHandle:", init_image as usize)]);
    class_methods(state, &[("nodeWithHandle:", image_node as usize)]);
}

extern "C" fn init_image(this: Id, _: Sel, handle: Id) -> Id {
    property_set_object(this, "handle", handle);
    property_set(this, "format", 0);
    this
}

extern "C" fn image_node(class: Class, selector: Sel, handle: Id) -> Id {
    let node = runtime::alloc_instance(class);
    let node = runtime::send(node, "init", &[]) as Id;
    counted::autorelease(init_image(node, selector, handle))
}

extern "C" fn exported_node(class: Class, selector: Sel, handle: Id) -> Id {
    let node = image_node(class, selector, handle);
    property_set(node, "exportFromGraph", 1);
    node
}

fn register_filters() {
    let base = kernel_class(
        "MPSNNFilterNode",
        "NSObject",
        &[("record", Strong), ("resultImage", Strong), ("label", Strong)],
    );
    methods(
        base,
        &[
            ("paddingPolicy", padding_policy as usize),
            ("setPaddingPolicy:", set_padding_policy as usize),
            ("resultState", no_state as usize),
            ("resultStates", no_state as usize),
        ],
    );
    for name in ["MPSCNNPoolingNode", "MPSCNNNeuronNode"] {
        kernel_class(name, "MPSNNFilterNode", &[]);
    }
    for (maker, name) in MAKERS {
        let parent = match maker {
            Maker::Max | Maker::Average | Maker::Length | Maker::DilatedMax => "MPSCNNPoolingNode",
            Maker::Neuron
            | Maker::Addition
            | Maker::Subtraction
            | Maker::Multiplication
            | Maker::Division
            | Maker::Concatenation
            | Maker::Reshape
            | Maker::Pad
            | Maker::BilinearScale
            | Maker::LanczosScale
            | Maker::UpsamplingNearest
            | Maker::UpsamplingBilinear => continue,
            Maker::FullyConnected => "MPSCNNConvolutionNode",
            Maker::BinaryConnected => "MPSCNNBinaryConvolutionNode",
            _ => "MPSNNFilterNode",
        };
        kernel_class(name, parent, &[]);
    }
    register_weighted();
    register_pooling();
    register_neurons();
    register_others();
    register_extra_nodes();
}

fn record_of(node: Id) -> Id {
    property_get(node, "record").unwrap_or(0) as Id
}

/// Gives a new filter node its record and its result image.
fn set_up(node: Id, source: Id) -> Id {
    let record = runtime::alloc_instance(runtime::class_named("GameBridgeFilterRecord"));
    counted::track(record, |_| {});
    let maker = Maker::of_node(node);
    let index = MAKERS.iter().position(|&(found, _)| found == maker).unwrap_or(0);
    property_set(record, "maker", index as u64);
    property_set_object(record, "source", source);
    property_set_object(node, "record", record);
    let image = image_node(runtime::class_named("MPSNNImageNode"), 0 as Sel, 0);
    property_set_object(image, "record", record);
    property_set_object(node, "resultImage", image);
    counted::release(record);
    record
}

extern "C" fn padding_policy(this: Id, _: Sel) -> Id {
    let record = record_of(this);
    let kept = property_get(record, "padding").unwrap_or(0) as Id;
    if kept != 0 {
        return kept;
    }
    let made = super::network_kernels::default_padding(super::network_kernels::SIZE_SAME, false);
    property_set_object(record, "padding", made);
    made
}

extern "C" fn set_padding_policy(this: Id, _: Sel, policy: Id) {
    property_set_object(record_of(this), "padding", policy);
}

extern "C" fn no_state(_: Id, _: Sel) -> Id {
    0
}

fn register_weighted() {
    for name in ["MPSCNNConvolutionNode", "MPSCNNFullyConnectedNode"] {
        makers(
            runtime::class_named(name),
            "initWithSource:weights:",
            init_weighted as usize,
            "nodeWithSource:weights:",
            weighted_node as usize,
        );
    }
    makers(
        runtime::class_named("MPSCNNConvolutionTransposeNode"),
        "initWithSource:convolutionGradientState:weights:",
        init_transposed as usize,
        "nodeWithSource:convolutionGradientState:weights:",
        transposed_node as usize,
    );
    for name in ["MPSCNNBinaryConvolutionNode", "MPSCNNBinaryFullyConnectedNode"] {
        makers(
            runtime::class_named(name),
            "initWithSource:weights:scaleValue:type:flags:",
            init_binary as usize,
            "nodeWithSource:weights:scaleValue:type:flags:",
            binary_node as usize,
        );
    }
}

extern "C" fn init_weighted(this: Id, _: Sel, source: Id, weights: Id) -> Id {
    let record = set_up(this, source);
    property_set_object(record, "weights", weights);
    this
}
node_maker!(weighted_node, init_weighted(source: Id, weights: Id));

extern "C" fn init_transposed(this: Id, selector: Sel, source: Id, _state: Id, weights: Id) -> Id {
    init_weighted(this, selector, source, weights)
}
node_maker!(transposed_node, init_transposed(source: Id, state: Id, weights: Id));

extern "C" fn init_binary(
    this: Id,
    selector: Sel,
    source: Id,
    weights: Id,
    scale: f32,
    kind: usize,
    _flags: usize,
) -> Id {
    init_weighted(this, selector, source, weights);
    let record = record_of(this);
    set_real(record, "scale", scale);
    property_set(record, "first", kind as u64);
    this
}
node_maker!(binary_node, init_binary(source: Id, weights: Id, scale: f32, kind: usize, flags: usize));

fn register_pooling() {
    for name in [
        "MPSCNNPoolingMaxNode",
        "MPSCNNPoolingAverageNode",
        "MPSCNNPoolingL2NormNode",
    ] {
        let class = runtime::class_named(name);
        makers(
            class,
            "initWithSource:filterSize:",
            init_pooling as usize,
            "nodeWithSource:filterSize:",
            pooling_node as usize,
        );
        makers(
            class,
            "initWithSource:filterSize:stride:",
            init_strided as usize,
            "nodeWithSource:filterSize:stride:",
            strided_node as usize,
        );
        makers(
            class,
            "initWithSource:kernelWidth:kernelHeight:strideInPixelsX:strideInPixelsY:",
            init_rectangle as usize,
            "nodeWithSource:kernelWidth:kernelHeight:strideInPixelsX:strideInPixelsY:",
            rectangle_node as usize,
        );
    }
    makers(
        runtime::class_named("MPSCNNDilatedPoolingMaxNode"),
        "initWithSource:filterSize:stride:dilationRate:",
        init_dilated as usize,
        "nodeWithSource:filterSize:stride:dilationRate:",
        dilated_node as usize,
    );
}

fn keep_sizes(record: Id, sizes: &[usize]) {
    for (key, &size) in ["first", "second", "third", "fourth", "fifth", "sixth"]
        .iter()
        .zip(sizes)
    {
        property_set(record, key, size.max(1) as u64);
    }
}

extern "C" fn init_rectangle(
    this: Id,
    _: Sel,
    source: Id,
    width: usize,
    height: usize,
    stride_x: usize,
    stride_y: usize,
) -> Id {
    keep_sizes(set_up(this, source), &[width, height, stride_x, stride_y]);
    this
}
node_maker!(rectangle_node, init_rectangle(source: Id, width: usize, height: usize, stride_x: usize, stride_y: usize));

extern "C" fn init_strided(this: Id, selector: Sel, source: Id, size: usize, stride: usize) -> Id {
    init_rectangle(this, selector, source, size, size, stride, stride)
}
node_maker!(strided_node, init_strided(source: Id, size: usize, stride: usize));

// One size alone: windows side by side.
extern "C" fn init_pooling(this: Id, selector: Sel, source: Id, size: usize) -> Id {
    init_strided(this, selector, source, size, size)
}
node_maker!(pooling_node, init_pooling(source: Id, size: usize));

extern "C" fn init_dilated(this: Id, _: Sel, source: Id, size: usize, stride: usize, dilation: usize) -> Id {
    keep_sizes(set_up(this, source), &[size, size, stride, stride, dilation, dilation]);
    this
}
node_maker!(dilated_node, init_dilated(source: Id, size: usize, stride: usize, dilation: usize));

/// A neuron node with its activation.
fn neuron_with(this: Id, source: Id, descriptor: Id) -> Id {
    let record = set_up(this, source);
    property_set_object(record, "neuron", descriptor);
    this
}

extern "C" fn init_neuron(this: Id, _: Sel, source: Id, descriptor: Id) -> Id {
    neuron_with(this, source, descriptor)
}
node_maker!(neuron_node, init_neuron(source: Id, descriptor: Id));

/// A neuron node class without parameters.
macro_rules! plain_neuron {
    ($init:ident, $node:ident, $kind:expr) => {
        extern "C" fn $init(this: Id, _: Sel, source: Id) -> Id {
            neuron_with(this, source, describe_neuron($kind, 0.0, 0.0, 0.0))
        }
        node_maker!($node, $init(source: Id));
    };
}

plain_neuron!(init_sigmoid, sigmoid_node, neurons::SIGMOID);
plain_neuron!(init_absolute, absolute_node, neurons::ABSOLUTE);
plain_neuron!(init_soft_sign, soft_sign_node, neurons::SOFT_SIGN);
plain_neuron!(init_error_linear, error_linear_node, neurons::GAUSSIAN_ERROR);

extern "C" fn init_rectified(this: Id, _: Sel, source: Id, first_value: f32) -> Id {
    neuron_with(this, source, describe_neuron(neurons::RECTIFIED, first_value, 0.0, 0.0))
}
node_maker!(rectified_node, init_rectified(source: Id, first_value: f32));

extern "C" fn init_exponential_linear(this: Id, _: Sel, source: Id, first_value: f32) -> Id {
    neuron_with(
        this,
        source,
        describe_neuron(neurons::EXPONENTIAL_LINEAR, first_value, 0.0, 0.0),
    )
}
node_maker!(exponential_linear_node, init_exponential_linear(source: Id, first_value: f32));

/// A neuron node class with two parameters.
macro_rules! paired_neuron {
    ($init:ident, $node:ident, $kind:expr) => {
        extern "C" fn $init(this: Id, _: Sel, source: Id, first_value: f32, second_value: f32) -> Id {
            neuron_with(this, source, describe_neuron($kind, first_value, second_value, 0.0))
        }
        node_maker!($node, $init(source: Id, first_value: f32, second_value: f32));
    };
}

paired_neuron!(init_linear, linear_node, neurons::LINEAR);
paired_neuron!(init_hard_sigmoid, hard_sigmoid_node, neurons::HARD_SIGMOID);
paired_neuron!(init_hyperbolic, hyperbolic_node, neurons::HYPERBOLIC);
paired_neuron!(init_soft_plus, soft_plus_node, neurons::SOFT_PLUS);
paired_neuron!(init_capped, capped_node, neurons::CAPPED);

/// A neuron node class with three parameters.
macro_rules! triple_neuron {
    ($init:ident, $node:ident, $kind:expr) => {
        extern "C" fn $init(this: Id, _: Sel, source: Id, first_value: f32, second_value: f32, third_value: f32) -> Id {
            neuron_with(this, source, describe_neuron($kind, first_value, second_value, third_value))
        }
        node_maker!($node, $init(source: Id, first_value: f32, second_value: f32, third_value: f32));
    };
}

triple_neuron!(init_power, power_node, neurons::POWER);
triple_neuron!(init_exponential, exponential_node, neurons::EXPONENTIAL);
triple_neuron!(init_logarithm, logarithm_node, neurons::LOGARITHM);

extern "C" fn init_parametric(this: Id, selector: Sel, source: Id, data: Id) -> Id {
    neuron_with(this, source, describe_slopes(0 as Class, selector, data, 0))
}
node_maker!(parametric_node, init_parametric(source: Id, data: Id));

fn register_neurons() {
    makers(
        runtime::class_named("MPSCNNNeuronNode"),
        "initWithSource:descriptor:",
        init_neuron as usize,
        "nodeWithSource:descriptor:",
        neuron_node as usize,
    );
    let plain = ("initWithSource:", "nodeWithSource:");
    let one = ("initWithSource:a:", "nodeWithSource:a:");
    let two = ("initWithSource:a:b:", "nodeWithSource:a:b:");
    let three = ("initWithSource:a:b:c:", "nodeWithSource:a:b:c:");
    let data = ("initWithSource:aData:", "nodeWithSource:aData:");
    for (name, (initializer, node), init, make) in [
        (
            "MPSCNNNeuronSigmoidNode",
            plain,
            init_sigmoid as usize,
            sigmoid_node as usize,
        ),
        (
            "MPSCNNNeuronAbsoluteNode",
            plain,
            init_absolute as usize,
            absolute_node as usize,
        ),
        (
            "MPSCNNNeuronSoftSignNode",
            plain,
            init_soft_sign as usize,
            soft_sign_node as usize,
        ),
        (
            "MPSCNNNeuronGeLUNode",
            plain,
            init_error_linear as usize,
            error_linear_node as usize,
        ),
        (
            "MPSCNNNeuronReLUNode",
            one,
            init_rectified as usize,
            rectified_node as usize,
        ),
        (
            "MPSCNNNeuronELUNode",
            one,
            init_exponential_linear as usize,
            exponential_linear_node as usize,
        ),
        (
            "MPSCNNNeuronLinearNode",
            two,
            init_linear as usize,
            linear_node as usize,
        ),
        (
            "MPSCNNNeuronHardSigmoidNode",
            two,
            init_hard_sigmoid as usize,
            hard_sigmoid_node as usize,
        ),
        (
            "MPSCNNNeuronTanHNode",
            two,
            init_hyperbolic as usize,
            hyperbolic_node as usize,
        ),
        (
            "MPSCNNNeuronSoftPlusNode",
            two,
            init_soft_plus as usize,
            soft_plus_node as usize,
        ),
        ("MPSCNNNeuronReLUNNode", two, init_capped as usize, capped_node as usize),
        ("MPSCNNNeuronPowerNode", three, init_power as usize, power_node as usize),
        (
            "MPSCNNNeuronExponentialNode",
            three,
            init_exponential as usize,
            exponential_node as usize,
        ),
        (
            "MPSCNNNeuronLogarithmNode",
            three,
            init_logarithm as usize,
            logarithm_node as usize,
        ),
        (
            "MPSCNNNeuronPReLUNode",
            data,
            init_parametric as usize,
            parametric_node as usize,
        ),
    ] {
        let class = kernel_class(name, "MPSCNNNeuronNode", &[]);
        makers(class, initializer, init, node, make);
    }
}

extern "C" fn init_plain(this: Id, _: Sel, source: Id) -> Id {
    set_up(this, source);
    this
}
node_maker!(plain_node, init_plain(source: Id));

extern "C" fn init_sized(this: Id, _: Sel, source: Id, size: usize) -> Id {
    keep_sizes(set_up(this, source), &[size, size]);
    this
}
node_maker!(sized_node, init_sized(source: Id, size: usize));

fn register_others() {
    for name in ["MPSCNNSoftMaxNode", "MPSCNNLogSoftMaxNode"] {
        makers(
            runtime::class_named(name),
            "initWithSource:",
            init_plain as usize,
            "nodeWithSource:",
            plain_node as usize,
        );
    }
    for name in [
        "MPSCNNSpatialNormalizationNode",
        "MPSCNNCrossChannelNormalizationNode",
        "MPSCNNLocalContrastNormalizationNode",
    ] {
        makers(
            runtime::class_named(name),
            "initWithSource:kernelSize:",
            init_sized as usize,
            "nodeWithSource:kernelSize:",
            sized_node as usize,
        );
    }
    for name in [
        "MPSCNNBatchNormalizationNode",
        "MPSCNNInstanceNormalizationNode",
        "MPSCNNGroupNormalizationNode",
    ] {
        makers(
            runtime::class_named(name),
            "initWithSource:dataSource:",
            init_weighted as usize,
            "nodeWithSource:dataSource:",
            weighted_node as usize,
        );
    }
}
