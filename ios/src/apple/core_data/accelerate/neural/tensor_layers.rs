//! The BNNS creators that take tensor descriptions (`BNNSNDArrayDescriptor`).
//!
//! Used by `super::filters::register`. Uses `super::filters` for `Filter`, `super::layers` for the layer
//! shapes, `super` for tensors and `loader::symbols`.
//!
//! Main parts, in order: the layer parameters, their helpers, the creators, and `register`.

use super::filters::{finish, lends, stored, Filter, FilterParameters, Stored, Work};
use super::layers::{Convolution, Matrix, Window};
use super::{Activation, NdArray, Shape, COLUMN_MAJOR_MATRIX};
use crate::loader::symbols::Registry;

/// Apple's `BNNSLayerParametersFullyConnected`.
#[repr(C)]
#[derive(Clone, Copy)]
struct FullyConnectedTensors {
    input: NdArray,
    weights: NdArray,
    output: NdArray,
    bias: NdArray,
    activation: Activation,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct ConvolutionTensors {
    pub(super) input: NdArray,
    pub(super) weights: NdArray,
    pub(super) output: NdArray,
    pub(super) bias: NdArray,
    pub(super) activation: Activation,
    pub(super) x_stride: usize,
    pub(super) y_stride: usize,
    pub(super) x_dilation: usize,
    pub(super) y_dilation: usize,
    pub(super) x_padding: usize,
    pub(super) y_padding: usize,
    pub(super) groups: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PoolingTensors {
    input: NdArray,
    output: NdArray,
    bias: NdArray,
    activation: Activation,
    function: u32,
    k_width: usize,
    k_height: usize,
    x_stride: usize,
    y_stride: usize,
    x_dilation: usize,
    y_dilation: usize,
    x_padding: usize,
    y_padding: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ActivationTensors {
    input: NdArray,
    output: NdArray,
    activation: Activation,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MatrixProductTensors {
    alpha: f32,
    beta: f32,
    transpose_first: bool,
    transpose_second: bool,
    quadratic: bool,
    first_is_weights: bool,
    second_is_weights: bool,
    first: NdArray,
    second: NdArray,
    output: NdArray,
}

/// A descriptor's values, or none when it has no data.
pub(super) fn optional(array: &NdArray, lend: bool) -> Stored {
    match Shape::of(array) {
        Some(shape) => stored(shape, array.data, lend),
        None => Stored::Owned(Vec::new()),
    }
}

/// The first three dimensions of an image tensor.
pub(super) fn image_sizes(shape: &Shape) -> [usize; 3] {
    std::array::from_fn(|index| shape.sizes.get(index).copied().unwrap_or(1))
}

unsafe extern "C" fn create_fully_connected(
    layer: *const FullyConnectedTensors,
    parameters: *const FilterParameters,
) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    let lend = lends(parameters);
    finish((|| {
        let (input, output) = (Shape::of(&layer.input)?, Shape::of(&layer.output)?);
        let shape = Shape::of(&layer.weights)?;
        if layer.weights.data.is_null() || shape.count() < input.count() * output.count() {
            return None;
        }
        // Column-major weights are laid out input by input, so they are copied into row order.
        let column_major = layer.weights.layout == COLUMN_MAJOR_MATRIX;
        let weights = if column_major {
            let matrix = Matrix {
                values: unsafe { shape.load(layer.weights.data) },
                rows: input.count(),
                columns: output.count(),
            };
            Stored::Owned(matrix.transposed().values)
        } else {
            stored(shape, layer.weights.data, lend)
        };
        Some(Filter {
            inputs: vec![input],
            output,
            activation: layer.activation,
            work: Work::FullyConnected {
                weights,
                bias: optional(&layer.bias, lend),
                column_major,
            },
        })
    })())
}

unsafe extern "C" fn create_convolution(
    layer: *const ConvolutionTensors,
    parameters: *const FilterParameters,
) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    let lend = lends(parameters);
    finish((|| {
        let (input, output) = (Shape::of(&layer.input)?, Shape::of(&layer.output)?);
        let weights = Shape::of(&layer.weights)?;
        let convolution = Convolution {
            window: Window {
                kernel: (weights.sizes[0], weights.sizes.get(1).copied().unwrap_or(1)),
                stride: (layer.x_stride.max(1), layer.y_stride.max(1)),
                dilation: (layer.x_dilation.max(1), layer.y_dilation.max(1)),
                padding: (layer.x_padding, layer.y_padding),
            },
            input: image_sizes(&input),
            output: image_sizes(&output),
            groups: layer.groups.max(1),
        };
        let usable = convolution.input[2].is_multiple_of(convolution.groups)
            && convolution.output[2].is_multiple_of(convolution.groups)
            && !layer.weights.data.is_null()
            && weights.count() >= convolution.weight_count();
        usable.then(|| Filter {
            inputs: vec![input],
            output,
            activation: layer.activation,
            work: Work::Convolution {
                weights: stored(weights, layer.weights.data, lend),
                bias: optional(&layer.bias, lend),
                layer: convolution,
            },
        })
    })())
}

unsafe extern "C" fn create_pooling(layer: *const PoolingTensors, parameters: *const FilterParameters) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    let lend = lends(parameters);
    finish((|| {
        let (input, output) = (Shape::of(&layer.input)?, Shape::of(&layer.output)?);
        (layer.function <= 1).then_some(())?;
        Some(Filter {
            work: Work::Pooling {
                window: Window {
                    kernel: (layer.k_width, layer.k_height),
                    stride: (layer.x_stride.max(1), layer.y_stride.max(1)),
                    dilation: (layer.x_dilation.max(1), layer.y_dilation.max(1)),
                    padding: (layer.x_padding, layer.y_padding),
                },
                input: image_sizes(&input),
                output: image_sizes(&output),
                average: layer.function == 1,
                bias: optional(&layer.bias, lend),
            },
            inputs: vec![input],
            output,
            activation: layer.activation,
        })
    })())
}

unsafe extern "C" fn create_activation(
    layer: *const ActivationTensors,
    _parameters: *const FilterParameters,
) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    finish((|| {
        Some(Filter {
            inputs: vec![Shape::of(&layer.input)?],
            output: Shape::of(&layer.output)?,
            activation: layer.activation,
            work: Work::Activation,
        })
    })())
}

unsafe extern "C" fn create_matrix_product(
    layer: *const MatrixProductTensors,
    _parameters: *const FilterParameters,
) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    // The quadratic form is not carried out.
    if layer.quadratic {
        return std::ptr::null_mut();
    }
    finish((|| {
        let column_major =
            [&layer.first, &layer.second, &layer.output].map(|array| array.layout == COLUMN_MAJOR_MATRIX);
        Some(Filter {
            inputs: vec![Shape::of(&layer.first)?, Shape::of(&layer.second)?],
            output: Shape::of(&layer.output)?,
            activation: std::mem::zeroed(),
            work: Work::MatrixProduct {
                alpha: layer.alpha,
                beta: layer.beta,
                transpose: (layer.transpose_first, layer.transpose_second),
                column_major,
            },
        })
    })())
}

/// Registers these creators.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("BNNSFilterCreateLayerFullyConnected", create_fully_connected as usize),
        ("BNNSFilterCreateLayerConvolution", create_convolution as usize),
        ("BNNSFilterCreateLayerPooling", create_pooling as usize),
        ("BNNSFilterCreateLayerActivation", create_activation as usize),
        ("BNNSFilterCreateLayerBroadcastMatMul", create_matrix_product as usize),
    ] {
        registry.function(name, function);
    }
}
