//! The `MPSMatrix` kernels that compute: products, sums, layers and random numbers.
//!
//! Used by `super::register`. Uses `super::{arrays, kernel, neurons, states}`.
//!
//! Every kernel reads its matrices when its turn on the command buffer comes, computes in `f32` and
//! writes the results in their data types.
//!
//! Main parts, in order: what the kernels keep, the classes, multiplication, softmax, top values,
//! neurons and layers, normalization, copies, and random numbers (Philox 4x32 with 10 rounds).

use super::arrays::{self, Table};
use super::kernel::{also_carry, kernel_class, real, set_real, start, whole};
use super::neurons::{self, Neuron};
use super::states;
use crate::apple::core_data::collections;
use crate::apple::graphics::metal::MetalOrigin;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Single, Whole};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

mod products;
pub(crate) use products::neuron_of;
use products::*;
mod activations;
use activations::*;
mod layers;
use layers::*;
mod copies;
use copies::*;

/// The columns a distribution descriptor may name.
const UNIFORM: usize = 2;
const NORMAL: usize = 3;

/// Where a matrix kernel reads and writes, and its numbers that need their full precision.
#[derive(Clone, Copy)]
pub(super) struct Settings {
    /// Source (or left), second (or right) and result.
    pub origins: [MetalOrigin; 3],
    pub alpha: f64,
    pub beta: f64,
    pub flags: [bool; 4],
    pub sizes: [usize; 3],
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            origins: Default::default(),
            alpha: 1.0,
            beta: 0.0,
            flags: [false; 4],
            sizes: [0; 3],
        }
    }
}

static SETTINGS: PerObject<Settings> = PerObject::new();
/// The descriptors of copies: source, destination and their four offsets.
static COPIES: PerObject<Vec<(Id, Id, [u32; 4])>> = PerObject::new();

pub(super) fn settings(kernel: Id) -> Settings {
    SETTINGS.read(kernel, |settings| *settings).unwrap_or_default()
}

pub(super) fn keep_settings(kernel: Id, change: impl FnOnce(&mut Settings)) {
    SETTINGS.with(kernel, change);
}

/// The matrices a batch covers.
pub(super) fn batch(kernel: Id, count: usize) -> std::ops::Range<usize> {
    let first = whole(kernel, "batchStart", 0).min(count);
    let length = whole(kernel, "batchSize", usize::MAX);
    first..first.saturating_add(length).min(count)
}

/// A matrix kernel class; those right under `MPSKernel` get the origins the others inherit.
fn matrix_class(name: &'static str, parent: &'static str) -> Class {
    let class = kernel_class(name, parent, &[]);
    if parent == "MPSKernel" {
        add_origins(class);
    }
    class
}

fn add_origins(class: Class) {
    methods(
        class,
        &[
            ("sourceMatrixOrigin", first_origin as usize),
            ("setSourceMatrixOrigin:", set_first_origin as usize),
            ("primarySourceMatrixOrigin", first_origin as usize),
            ("setPrimarySourceMatrixOrigin:", set_first_origin as usize),
            ("leftMatrixOrigin", first_origin as usize),
            ("setLeftMatrixOrigin:", set_first_origin as usize),
            ("secondarySourceMatrixOrigin", second_origin as usize),
            ("setSecondarySourceMatrixOrigin:", set_second_origin as usize),
            ("rightMatrixOrigin", second_origin as usize),
            ("setRightMatrixOrigin:", set_second_origin as usize),
            ("resultMatrixOrigin", result_origin as usize),
            ("setResultMatrixOrigin:", set_result_origin as usize),
        ],
    );
}

pub(super) fn register() {
    for name in ["MPSMatrixUnaryKernel", "MPSMatrixBinaryKernel"] {
        add_origins(kernel_class(
            name,
            "MPSKernel",
            &[("batchStart", Whole(0)), ("batchSize", Whole(isize::MAX))],
        ));
    }
    also_carry(|from, to| {
        SETTINGS.carry(from, to);
        DRAWS.carry(from, to);
    });
    register_products();
    register_activations();
    register_layers();
    register_copies();
    register_random();
    runtime::on_object_finished(|object| {
        SETTINGS.forget(object);
        COPIES.forget(object);
        DRAWS.forget(object);
    });
}

fn register_products() {
    let product = matrix_class("MPSMatrixMultiplication", "MPSMatrixBinaryKernel");
    methods(
        product,
        &[
            (
                "initWithDevice:transposeLeft:transposeRight:resultRows:resultColumns:interiorColumns:alpha:beta:",
                init_product as usize,
            ),
            (
                "initWithDevice:resultRows:resultColumns:interiorColumns:",
                init_plain_product as usize,
            ),
            (
                "encodeToCommandBuffer:leftMatrix:rightMatrix:resultMatrix:",
                multiply as usize,
            ),
        ],
    );
    let vector = matrix_class("MPSMatrixVectorMultiplication", "MPSMatrixBinaryKernel");
    methods(
        vector,
        &[
            (
                "initWithDevice:transpose:rows:columns:alpha:beta:",
                init_vector_product as usize,
            ),
            ("initWithDevice:rows:columns:", init_plain_vector_product as usize),
            (
                "encodeToCommandBuffer:inputMatrix:inputVector:resultVector:",
                multiply_vector as usize,
            ),
        ],
    );
    let sum = matrix_class("MPSMatrixSum", "MPSKernel");
    methods(
        sum,
        &[
            ("initWithDevice:count:rows:columns:transpose:", init_sum as usize),
            (
                "encodeToCommandBuffer:sourceMatrices:resultMatrix:scaleVector:offsetVector:biasVector:startIndex:",
                add_matrices as usize,
            ),
            ("setNeuronType:parameterA:parameterB:parameterC:", set_neuron as usize),
            ("neuronType", neuron_type as usize),
        ],
    );
}

fn register_activations() {
    for (name, function) in [
        ("MPSMatrixSoftMax", soft_max as usize),
        ("MPSMatrixLogSoftMax", log_soft_max as usize),
    ] {
        let class = matrix_class(name, "MPSMatrixUnaryKernel");
        methods(
            class,
            &[
                ("initWithDevice:rows:columns:", init_sized as usize),
                ("encodeToCommandBuffer:inputMatrix:resultMatrix:", function),
            ],
        );
    }
    for (name, function) in [
        ("MPSMatrixSoftMaxGradient", soft_max_gradient as usize),
        ("MPSMatrixLogSoftMaxGradient", log_soft_max_gradient as usize),
    ] {
        let class = matrix_class(name, "MPSMatrixBinaryKernel");
        methods(
            class,
            &[
                ("initWithDevice:rows:columns:", init_sized as usize),
                (
                    "encodeToCommandBuffer:gradientMatrix:valueMatrix:resultMatrix:",
                    function,
                ),
            ],
        );
    }
    let top = kernel_class(
        "MPSMatrixFindTopK",
        "MPSMatrixUnaryKernel",
        &[
            ("indexOffset", Whole(0)),
            ("numberOfTopKValues", Whole(1)),
            ("sourceRows", Whole(0)),
            ("sourceColumns", Whole(0)),
        ],
    );
    methods(
        top,
        &[
            ("initWithDevice:numberOfTopKValues:", init_top as usize),
            (
                "encodeToCommandBuffer:inputMatrix:resultIndexMatrix:resultValueMatrix:",
                find_top as usize,
            ),
        ],
    );
}

fn register_layers() {
    let neuron = matrix_class("MPSMatrixNeuron", "MPSMatrixUnaryKernel");
    methods(
        neuron,
        &[
            ("initWithDevice:", init_plain as usize),
            ("setNeuronType:parameterA:parameterB:parameterC:", set_neuron as usize),
            ("neuronType", neuron_type as usize),
            (
                "encodeToCommandBuffer:inputMatrix:biasVector:resultMatrix:",
                run_neuron as usize,
            ),
        ],
    );
    let neuron_gradient = matrix_class("MPSMatrixNeuronGradient", "MPSMatrixNeuron");
    methods(
        neuron_gradient,
        &[(
            "encodeToCommandBuffer:gradientMatrix:inputMatrix:biasVector:resultGradientForDataMatrix:resultGradientForBiasVector:",
            run_neuron_gradient as usize,
        )],
    );
    let connected = matrix_class("MPSMatrixFullyConnected", "MPSMatrixBinaryKernel");
    methods(
        connected,
        &[
            ("initWithDevice:", init_plain as usize),
            ("setNeuronType:parameterA:parameterB:parameterC:", set_neuron as usize),
            ("neuronType", neuron_type as usize),
            (
                "encodeToCommandBuffer:inputMatrix:weightMatrix:biasVector:resultMatrix:",
                run_connected as usize,
            ),
        ],
    );
    let connected_gradient = matrix_class("MPSMatrixFullyConnectedGradient", "MPSMatrixBinaryKernel");
    methods(
        connected_gradient,
        &[
            ("initWithDevice:", init_plain as usize),
            (
                "encodeGradientForDataToCommandBuffer:gradientMatrix:weightMatrix:resultGradientForDataMatrix:",
                connected_data_gradient as usize,
            ),
            (
                "encodeGradientForWeightsAndBiasToCommandBuffer:gradientMatrix:inputMatrix:resultGradientForWeightMatrix:resultGradientForBiasVector:",
                connected_weight_gradient as usize,
            ),
        ],
    );
    let normalization = kernel_class(
        "MPSMatrixBatchNormalization",
        "MPSMatrixUnaryKernel",
        &[("computeStatistics", Flag(true)), ("epsilon", Single(f32::EPSILON))],
    );
    methods(
        normalization,
        &[
            ("initWithDevice:", init_normalization as usize),
            ("setNeuronType:parameterA:parameterB:parameterC:", set_neuron as usize),
            ("neuronType", neuron_type as usize),
            (
                "encodeToCommandBuffer:inputMatrix:meanVector:varianceVector:gammaVector:betaVector:resultMatrix:",
                normalize as usize,
            ),
        ],
    );
    let normalization_gradient = matrix_class("MPSMatrixBatchNormalizationGradient", "MPSMatrixBatchNormalization");
    methods(
        normalization_gradient,
        &[(
            "encodeToCommandBuffer:gradientMatrix:inputMatrix:meanVector:varianceVector:gammaVector:betaVector:resultGradientForDataMatrix:resultGradientForGammaVector:resultGradientForBetaVector:",
            normalize_gradient as usize,
        )],
    );
}

fn register_copies() {
    let descriptor = kernel_class("MPSMatrixCopyDescriptor", "NSObject", &[]);
    methods(
        descriptor,
        &[
            (
                "initWithSourceMatrices:destinationMatrices:offsetVector:offset:",
                init_copies_listed as usize,
            ),
            ("initWithDevice:count:", init_copy_count as usize),
            (
                "setCopyOperationAtIndex:sourceMatrix:destinationMatrix:offsets:",
                set_copy as usize,
            ),
        ],
    );
    class_methods(
        descriptor,
        &[(
            "descriptorWithSourceMatrix:destinationMatrix:offsets:",
            one_copy as usize,
        )],
    );
    let copy = matrix_class("MPSMatrixCopy", "MPSKernel");
    methods(
        copy,
        &[
            (
                "initWithDevice:copyRows:copyColumns:sourcesAreTransposed:destinationsAreTransposed:",
                init_copy as usize,
            ),
            ("encodeToCommandBuffer:copyDescriptor:", run_copy as usize),
            (
                "encodeToCommandBuffer:copyDescriptor:rowPermuteVector:rowPermuteOffset:columnPermuteVector:columnPermuteOffset:",
                run_permuted_copy as usize,
            ),
        ],
    );
}

fn register_random() {
    let distribution = kernel_class(
        "MPSMatrixRandomDistributionDescriptor",
        "NSObject",
        &[
            ("distributionType", Whole(UNIFORM as isize)),
            ("minimum", Single(0.0)),
            ("maximum", Single(1.0)),
            ("mean", Single(0.0)),
            ("standardDeviation", Single(1.0)),
        ],
    );
    class_methods(
        distribution,
        &[
            ("defaultDistributionDescriptor", default_distribution as usize),
            ("uniformDistributionDescriptorWithMinimum:maximum:", uniform as usize),
            (
                "normalDistributionDescriptorWithMean:standardDeviation:",
                normal as usize,
            ),
            (
                "normalDistributionDescriptorWithMean:standardDeviation:minimum:maximum:",
                bounded_normal as usize,
            ),
        ],
    );
    let random = matrix_class("MPSMatrixRandom", "MPSKernel");
    methods(
        random,
        &[
            (
                "initWithDevice:destinationDataType:seed:distributionDescriptor:",
                init_random as usize,
            ),
            ("initWithDevice:", init_plain as usize),
            ("encodeToCommandBuffer:destinationMatrix:", random_matrix as usize),
            ("encodeToCommandBuffer:destinationVector:", random_vector as usize),
            ("synchronizeStateOnCommandBuffer:", ignore as usize),
        ],
    );
    for name in ["MPSMatrixRandomMTGP32", "MPSMatrixRandomPhilox"] {
        kernel_class(name, "MPSMatrixRandom", &[]);
    }
}

extern "C" fn ignore(_: Id, _: Sel, _command_buffer: Id) {}

extern "C" fn init_plain(this: Id, _: Sel, device: Id) -> Id {
    start(this, device)
}

extern "C" fn first_origin(this: Id, _: Sel) -> MetalOrigin {
    settings(this).origins[0]
}

extern "C" fn set_first_origin(this: Id, _: Sel, origin: MetalOrigin) {
    keep_settings(this, |settings| settings.origins[0] = origin);
}

extern "C" fn second_origin(this: Id, _: Sel) -> MetalOrigin {
    settings(this).origins[1]
}

extern "C" fn set_second_origin(this: Id, _: Sel, origin: MetalOrigin) {
    keep_settings(this, |settings| settings.origins[1] = origin);
}

extern "C" fn result_origin(this: Id, _: Sel) -> MetalOrigin {
    settings(this).origins[2]
}

extern "C" fn set_result_origin(this: Id, _: Sel, origin: MetalOrigin) {
    keep_settings(this, |settings| settings.origins[2] = origin);
}

/// A matrix read whole, looked at from an origin.
struct Read {
    values: Vec<f32>,
    columns: usize,
    rows: usize,
    origin: MetalOrigin,
}

impl Read {
    fn new(table: &Table, matrix: usize, origin: MetalOrigin) -> Read {
        Read {
            values: table.read(matrix),
            columns: table.columns,
            rows: table.rows,
            origin,
        }
    }

    fn at(&self, row: usize, column: usize) -> f32 {
        let (row, column) = (row + self.origin.x, column + self.origin.y);
        if row >= self.rows || column >= self.columns {
            return 0.0;
        }
        self.values[row * self.columns + column]
    }
}
