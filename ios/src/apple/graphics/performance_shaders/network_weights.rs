//! The network layers with weights: convolution and its kinds, and the fully connected layer.
//!
//! Used by `super::register` and the graph. Uses `super::{kernel, network_kernels, network_layers,
//! neurons, picture}` and the app's data source objects.
//!
//! Weights lie as Apple documents them: `[output channel][kernel row][kernel column][input channel]`.
//!
//! Main parts, in order: the descriptors, the `Weights` read from a data source, the kernel classes,
//! the convolution itself, and the transposed and binary ones.

use std::sync::Arc;

use super::kernel::{floats_at, keep_numbers, kernel_class, numbers, real, set_real, start, whole};
use super::network_kernels::{set_layer, Layer, Operation, Shape};
use super::network_layers::{keep_neuron, kept_neuron, neuron_of_descriptor};
use super::neurons::{self, Neuron};
use super::picture::Picture;
use crate::apple::graphics::model_io::buffers::half_to_f32;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Single, Strong, Whole};
use crate::apple::shared::object::{class_methods, methods, register_empty_protocol};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

mod operations;
pub(crate) use operations::init_binary;
use operations::*;

/// `MPSDataType` marks of the number kinds.
const FLOAT_MARK: usize = 0x1000_0000;
const SIGNED_MARK: usize = 0x2000_0000;
const BITS_MASK: usize = 0xFFFF;

pub(super) fn register() {
    register_descriptors();
    register_convolutions();
}

fn register_descriptors() {
    register_empty_protocol("MPSCNNConvolutionDataSource");
    let descriptor = kernel_class(
        "MPSCNNConvolutionDescriptor",
        "NSObject",
        &[
            ("kernelWidth", Whole(1)),
            ("kernelHeight", Whole(1)),
            ("inputFeatureChannels", Whole(1)),
            ("outputFeatureChannels", Whole(1)),
            ("strideInPixelsX", Whole(1)),
            ("strideInPixelsY", Whole(1)),
            ("dilationRateX", Whole(1)),
            ("dilationRateY", Whole(1)),
            ("groups", Whole(1)),
            ("neuronType", Whole(0)),
            ("neuronParameterA", Single(0.0)),
            ("neuronParameterB", Single(0.0)),
            ("neuronParameterC", Single(0.0)),
            ("fusedNeuronDescriptor", Strong),
        ],
    );
    class_methods(
        descriptor,
        &[
            (
                "cnnConvolutionDescriptorWithKernelWidth:kernelHeight:inputFeatureChannels:outputFeatureChannels:",
                describe as usize,
            ),
            (
                "cnnConvolutionDescriptorWithKernelWidth:kernelHeight:inputFeatureChannels:outputFeatureChannels:neuronFilter:",
                describe_with_neuron as usize,
            ),
        ],
    );
    methods(
        descriptor,
        &[
            ("setNeuronType:parameterA:parameterB:", set_neuron as usize),
            ("setNeuronToPReLUWithParametersA:", set_slopes as usize),
            (
                "setBatchNormalizationParametersForInferenceWithMean:variance:gamma:beta:epsilon:",
                set_normalization as usize,
            ),
        ],
    );
    kernel_class(
        "MPSCNNDepthWiseConvolutionDescriptor",
        "MPSCNNConvolutionDescriptor",
        &[("channelMultiplier", Whole(1))],
    );
    kernel_class(
        "MPSCNNSubPixelConvolutionDescriptor",
        "MPSCNNConvolutionDescriptor",
        &[("subPixelScaleFactor", Whole(1))],
    );
}

fn describe_in(class: Class, width: usize, height: usize, inputs: usize, outputs: usize) -> Id {
    let object = runtime::alloc_instance(class);
    let object = runtime::send(object, "init", &[]) as Id;
    let depthwise = runtime::is_kind_of(object, runtime::class_named("MPSCNNDepthWiseConvolutionDescriptor"));
    for (key, value) in [
        ("kernelWidth", width),
        ("kernelHeight", height),
        ("inputFeatureChannels", inputs),
        ("outputFeatureChannels", outputs),
        ("strideInPixelsX", 1),
        ("strideInPixelsY", 1),
        ("dilationRateX", 1),
        ("dilationRateY", 1),
        ("groups", if depthwise { inputs } else { 1 }),
    ] {
        property_set(object, key, value as u64);
    }
    if depthwise {
        property_set(object, "channelMultiplier", (outputs / inputs.max(1)).max(1) as u64);
    }
    counted::autorelease(object)
}

extern "C" fn describe(class: Class, _: Sel, width: usize, height: usize, inputs: usize, outputs: usize) -> Id {
    describe_in(class, width, height, inputs, outputs)
}

extern "C" fn describe_with_neuron(
    class: Class,
    _: Sel,
    width: usize,
    height: usize,
    inputs: usize,
    outputs: usize,
    neuron: Id,
) -> Id {
    let descriptor = describe_in(class, width, height, inputs, outputs);
    if neuron != 0 {
        keep_neuron(descriptor, &kept_neuron(neuron));
    }
    descriptor
}

extern "C" fn set_neuron(this: Id, _: Sel, kind: i32, first_value: f32, second_value: f32) {
    property_set(this, "neuronType", kind.max(0) as u64);
    set_real(this, "neuronParameterA", first_value);
    set_real(this, "neuronParameterB", second_value);
    property_set_object(this, "fusedNeuronDescriptor", 0);
}

extern "C" fn set_slopes(this: Id, _: Sel, data: Id) {
    property_set(this, "neuronType", neurons::PARAMETRIC as u64);
    let bytes = if data == 0 {
        Vec::new()
    } else {
        crate::apple::core_data::data::bytes(data).to_vec()
    };
    keep_numbers(this, "values", floats(&bytes));
    property_set_object(this, "fusedNeuronDescriptor", 0);
}

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        .collect()
}

extern "C" fn set_normalization(
    this: Id,
    _: Sel,
    mean: *const f32,
    variance: *const f32,
    gamma: *const f32,
    beta: *const f32,
    epsilon: f32,
) {
    let count = whole(this, "outputFeatureChannels", 1);
    keep_numbers(this, "mean", floats_at(mean, count));
    keep_numbers(this, "variance", floats_at(variance, count));
    keep_numbers(this, "gamma", floats_at(gamma, count));
    keep_numbers(this, "bias", floats_at(beta, count));
    set_real(this, "epsilon", epsilon);
}

/// The activation a convolution descriptor asks to run after it.
fn neuron_after(descriptor: Id) -> Neuron {
    let fused = property_get(descriptor, "fusedNeuronDescriptor").unwrap_or(0) as Id;
    if fused != 0 {
        return neuron_of_descriptor(fused);
    }
    let mut neuron = Neuron::new(
        whole(descriptor, "neuronType", neurons::NONE),
        real(descriptor, "neuronParameterA", 0.0),
        real(descriptor, "neuronParameterB", 0.0),
        real(descriptor, "neuronParameterC", 0.0),
    );
    neuron.slopes = numbers(descriptor, "values");
    neuron
}

/// Takes the sizes, the activation and the batch normalization from a descriptor.
fn take_descriptor(this: Id, descriptor: Id) {
    for key in [
        "kernelWidth",
        "kernelHeight",
        "inputFeatureChannels",
        "outputFeatureChannels",
        "strideInPixelsX",
        "strideInPixelsY",
        "dilationRateX",
        "dilationRateY",
        "groups",
    ] {
        property_set(this, key, whole(descriptor, key, 1).max(1) as u64);
    }
    for key in ["subPixelScaleFactor", "channelMultiplier"] {
        property_set(this, key, whole(descriptor, key, 1).max(1) as u64);
    }
    keep_neuron(this, &neuron_after(descriptor));
    for key in ["mean", "variance", "gamma"] {
        keep_numbers(this, key, numbers(descriptor, key).to_vec());
    }
    keep_numbers(this, "normalizationBeta", numbers(descriptor, "bias").to_vec());
    set_real(this, "epsilon", real(descriptor, "epsilon", 0.0));
}

/// How many numbers the weights of this kernel hold.
fn weight_count(this: Id) -> usize {
    let groups = whole(this, "groups", 1).max(1);
    whole(this, "outputFeatureChannels", 1)
        * whole(this, "kernelWidth", 1)
        * whole(this, "kernelHeight", 1)
        * (whole(this, "inputFeatureChannels", 1) / groups).max(1)
}

/// Reads `count` weights of the data source's number kind.
fn weights_at(source: Id, pointer: usize, data_type: usize, count: usize, outputs: usize) -> Vec<f32> {
    if pointer == 0 {
        return vec![0.0; count];
    }
    let bits = data_type & BITS_MASK;
    let read = |size: usize| {
        // SAFETY: the data source promises as many weights of this kind as its descriptor names.
        unsafe { std::slice::from_raw_parts(pointer as *const u8, count * size) }
    };
    if data_type == 0 || (data_type & FLOAT_MARK != 0 && bits == 32) {
        return floats(read(4));
    }
    if data_type & FLOAT_MARK != 0 && bits == 16 {
        return read(2)
            .chunks_exact(2)
            .map(|pair| half_to_f32(u16::from_le_bytes([pair[0], pair[1]])))
            .collect();
    }
    // Eight bits: each output channel's numbers spread over its range.
    let ranges = if runtime::responds(source, "rangesForUInt8Kernel") {
        let ranges = runtime::send(source, "rangesForUInt8Kernel", &[]) as *const f32;
        floats_at(ranges, outputs * 2)
    } else {
        Vec::new()
    };
    let each = (count / outputs.max(1)).max(1);
    read(1)
        .iter()
        .enumerate()
        .map(|(index, &byte)| {
            let output = index / each;
            let low = ranges.get(output * 2).copied().unwrap_or(0.0);
            let high = ranges.get(output * 2 + 1).copied().unwrap_or(1.0);
            let step = if data_type & SIGNED_MARK != 0 {
                (i16::from(byte as i8) + 128) as f32
            } else {
                byte as f32
            };
            low + step * (high - low) / 255.0
        })
        .collect()
}

/// Loads descriptor, weights and biases from a data source.
fn load(this: Id, source: Id) {
    if source == 0 {
        return;
    }
    if runtime::responds(source, "load") {
        runtime::send(source, "load", &[]);
    }
    take_descriptor(this, runtime::send(source, "descriptor", &[]) as Id);
    let data_type = if runtime::responds(source, "dataType") {
        runtime::send(source, "dataType", &[]) & 0xFFFF_FFFF
    } else {
        0
    };
    let outputs = whole(this, "outputFeatureChannels", 1);
    let pointer = runtime::send(source, "weights", &[]);
    keep_numbers(
        this,
        "weights",
        weights_at(source, pointer, data_type, weight_count(this), outputs),
    );
    let bias = runtime::send(source, "biasTerms", &[]) as *const f32;
    keep_numbers(this, "bias", floats_at(bias, outputs));
    if runtime::responds(source, "purge") {
        runtime::send(source, "purge", &[]);
    }
}

fn set_shape(class: Class, operation: fn(Id) -> Operation, shape: Shape) {
    set_layer(
        class,
        Layer {
            operation,
            channels: output_channels,
            shape,
        },
    );
}

fn output_channels(kernel: Id, channels: usize) -> usize {
    whole(kernel, "outputFeatureChannels", channels).max(1) / whole(kernel, "subPixelScaleFactor", 1).pow(2).max(1)
}

fn register_convolutions() {
    let convolution = kernel_class(
        "MPSCNNConvolution",
        "MPSCNNKernel",
        &[
            ("inputFeatureChannels", Whole(1)),
            ("outputFeatureChannels", Whole(1)),
            ("groups", Whole(1)),
            ("subPixelScaleFactor", Whole(1)),
            ("channelMultiplier", Whole(1)),
            ("accumulatorPrecisionOption", Whole(0)),
            ("dataSource", Strong),
        ],
    );
    methods(
        convolution,
        &[
            ("initWithDevice:weights:", init_from_source as usize),
            (
                "initWithDevice:convolutionDescriptor:kernelWeights:biasTerms:flags:",
                init_from_numbers as usize,
            ),
            ("reloadWeightsAndBiasesFromDataSource", reload as usize),
            ("reloadWeightsAndBiasesWithDataSource:", reload_from as usize),
            ("reloadWithDataSource:", reload_from as usize),
            ("neuronType", neuron_kind as usize),
            ("neuronParameterA", first_parameter as usize),
            ("neuronParameterB", second_parameter as usize),
            ("neuronParameterC", third_parameter as usize),
            ("neuron", neuron_object as usize),
        ],
    );
    set_shape(convolution, convolve, Shape::Around);
    let connected = kernel_class("MPSCNNFullyConnected", "MPSCNNConvolution", &[]);
    set_shape(connected, connect, Shape::Single);
    let transposed = kernel_class(
        "MPSCNNConvolutionTranspose",
        "MPSCNNKernel",
        &[("kernelOffsetX", Whole(0)), ("kernelOffsetY", Whole(0))],
    );
    methods(
        transposed,
        &[
            ("initWithDevice:weights:", init_from_source as usize),
            ("reloadWeightsAndBiasesFromDataSource", reload as usize),
            ("reloadWeightsAndBiasesWithDataSource:", reload_from as usize),
            ("inputFeatureChannels", input_channels as usize),
            ("outputFeatureChannels", outputs as usize),
            ("groups", groups as usize),
        ],
    );
    set_shape(transposed, transpose_convolve, Shape::Enlarging);
    register_binary();
}

extern "C" fn init_from_source(this: Id, _: Sel, device: Id, source: Id) -> Id {
    start(this, device);
    property_set_object(this, "dataSource", source);
    load(this, source);
    this
}

extern "C" fn init_from_numbers(
    this: Id,
    _: Sel,
    device: Id,
    descriptor: Id,
    weights: *const f32,
    bias: *const f32,
    _flags: usize,
) -> Id {
    start(this, device);
    take_descriptor(this, descriptor);
    keep_numbers(this, "weights", floats_at(weights, weight_count(this)));
    let outputs = whole(this, "outputFeatureChannels", 1);
    keep_numbers(this, "bias", floats_at(bias, outputs));
    this
}

extern "C" fn reload(this: Id, _: Sel) {
    load(this, property_get(this, "dataSource").unwrap_or(0) as Id);
}

extern "C" fn reload_from(this: Id, _: Sel, source: Id) {
    property_set_object(this, "dataSource", source);
    load(this, source);
}

extern "C" fn neuron_kind(this: Id, _: Sel) -> i32 {
    whole(this, "neuronType", neurons::NONE) as i32
}

extern "C" fn first_parameter(this: Id, _: Sel) -> f32 {
    real(this, "a", 0.0)
}

extern "C" fn second_parameter(this: Id, _: Sel) -> f32 {
    real(this, "b", 0.0)
}

extern "C" fn third_parameter(this: Id, _: Sel) -> f32 {
    real(this, "c", 0.0)
}

/// The activation as a neuron kernel of its own, or nil when none follows.
extern "C" fn neuron_object(this: Id, _: Sel) -> Id {
    let neuron = kept_neuron(this);
    if neuron.kind == neurons::NONE {
        return 0;
    }
    let object = runtime::alloc_instance(runtime::class_named("MPSCNNNeuron"));
    counted::track(object, |_| {});
    let device = property_get(this, "device").unwrap_or(0) as Id;
    start(object, device);
    keep_neuron(object, &neuron);
    counted::autorelease(object)
}

extern "C" fn input_channels(this: Id, _: Sel) -> usize {
    whole(this, "inputFeatureChannels", 1)
}

extern "C" fn outputs(this: Id, _: Sel) -> usize {
    whole(this, "outputFeatureChannels", 1)
}

extern "C" fn groups(this: Id, _: Sel) -> usize {
    whole(this, "groups", 1)
}
