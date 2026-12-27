//! The first BNNS creators, from image stack, vector and layer data descriptions.
//!
//! Used by `super::filters::register`. Uses `super::filters` for `Filter`, `super::layers` for the layer
//! shapes, `super` for tensors and `loader::symbols`.
//!
//! Main parts, in order: the descriptions, the layer parameters, the creators, and `register`.

use super::filters::{finish, lends, stored, Filter, FilterParameters, Stored, Work};
use super::layers::{Convolution, Window};
use super::{Activation, Numbers, Shape};
use crate::loader::symbols::Registry;

/// Apple's `BNNSImageStackDescriptor`.
#[repr(C)]
#[derive(Clone, Copy)]
struct ImageStack {
    width: usize,
    height: usize,
    channels: usize,
    row_stride: usize,
    image_stride: usize,
    data_type: u32,
    data_scale: f32,
    data_bias: f32,
}

impl ImageStack {
    fn sizes(&self) -> [usize; 3] {
        [self.width, self.height, self.channels]
    }

    fn shape(&self) -> Option<Shape> {
        let numbers = Numbers::new(self.data_type, self.data_scale, self.data_bias)?;
        Shape::with_strides(&self.sizes(), &[1, self.row_stride, self.image_stride], numbers)
    }
}

/// Apple's `BNNSVectorDescriptor`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Vector {
    size: usize,
    data_type: u32,
    data_scale: f32,
    data_bias: f32,
}

impl Vector {
    fn shape(&self) -> Option<Shape> {
        Shape::contiguous(
            &[self.size],
            Numbers::new(self.data_type, self.data_scale, self.data_bias)?,
        )
    }
}

/// Apple's `BNNSLayerData`.
#[repr(C)]
#[derive(Clone, Copy)]
struct LayerData {
    data: *const u8,
    data_type: u32,
    data_scale: f32,
    data_bias: f32,
    table: *const f32,
}

impl LayerData {
    /// `count` values; nothing when there is no data.
    fn stored(&self, count: usize, lend: bool) -> Option<Stored> {
        if self.data.is_null() {
            return Some(Stored::Owned(Vec::new()));
        }
        let numbers = Numbers::new(self.data_type, self.data_scale, self.data_bias)?;
        Some(stored(Shape::contiguous(&[count], numbers)?, self.data, lend))
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FullyConnectedParameters {
    in_size: usize,
    out_size: usize,
    weights: LayerData,
    bias: LayerData,
    activation: Activation,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ConvolutionParameters {
    x_stride: usize,
    y_stride: usize,
    x_padding: usize,
    y_padding: usize,
    k_width: usize,
    k_height: usize,
    in_channels: usize,
    out_channels: usize,
    weights: LayerData,
    bias: LayerData,
    activation: Activation,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PoolingParameters {
    x_stride: usize,
    y_stride: usize,
    x_padding: usize,
    y_padding: usize,
    k_width: usize,
    k_height: usize,
    in_channels: usize,
    out_channels: usize,
    function: u32,
    bias: LayerData,
    activation: Activation,
}

unsafe extern "C" fn create_fully_connected_layer(
    input: *const Vector,
    output: *const Vector,
    layer: *const FullyConnectedParameters,
    parameters: *const FilterParameters,
) -> *mut Filter {
    if input.is_null() || output.is_null() || layer.is_null() {
        return std::ptr::null_mut();
    }
    let (input, output, layer) = (*input, *output, layer.read_unaligned());
    let lend = lends(parameters);
    finish((|| {
        let count = layer.in_size.checked_mul(layer.out_size)?;
        Some(Filter {
            inputs: vec![input.shape()?],
            output: output.shape()?,
            activation: layer.activation,
            work: Work::FullyConnected {
                weights: layer.weights.stored(count, lend)?,
                bias: layer.bias.stored(layer.out_size, lend)?,
                column_major: false,
            },
        })
    })())
}

unsafe extern "C" fn create_convolution_layer(
    input: *const ImageStack,
    output: *const ImageStack,
    layer: *const ConvolutionParameters,
    parameters: *const FilterParameters,
) -> *mut Filter {
    if input.is_null() || output.is_null() || layer.is_null() {
        return std::ptr::null_mut();
    }
    let (input, output, layer) = (*input, *output, layer.read_unaligned());
    let lend = lends(parameters);
    finish((|| {
        let shapes = (input.shape()?, output.shape()?);
        let convolution = Convolution {
            window: Window {
                kernel: (layer.k_width, layer.k_height),
                stride: (layer.x_stride.max(1), layer.y_stride.max(1)),
                dilation: (1, 1),
                padding: (layer.x_padding, layer.y_padding),
            },
            input: input.sizes(),
            output: output.sizes(),
            groups: 1,
        };
        Some(Filter {
            inputs: vec![shapes.0],
            output: shapes.1,
            activation: layer.activation,
            work: Work::Convolution {
                weights: layer.weights.stored(convolution.weight_count(), lend)?,
                bias: layer.bias.stored(output.channels, lend)?,
                layer: convolution,
            },
        })
    })())
}

unsafe extern "C" fn create_pooling_layer(
    input: *const ImageStack,
    output: *const ImageStack,
    layer: *const PoolingParameters,
    parameters: *const FilterParameters,
) -> *mut Filter {
    if input.is_null() || output.is_null() || layer.is_null() {
        return std::ptr::null_mut();
    }
    let (input, output, layer) = (*input, *output, layer.read_unaligned());
    let lend = lends(parameters);
    finish((|| {
        (layer.function <= 1).then_some(())?;
        Some(Filter {
            inputs: vec![input.shape()?],
            output: output.shape()?,
            activation: layer.activation,
            work: Work::Pooling {
                window: Window {
                    kernel: (layer.k_width, layer.k_height),
                    stride: (layer.x_stride.max(1), layer.y_stride.max(1)),
                    dilation: (1, 1),
                    padding: (layer.x_padding, layer.y_padding),
                },
                input: input.sizes(),
                output: output.sizes(),
                average: layer.function == 1,
                bias: layer.bias.stored(output.channels, lend)?,
            },
        })
    })())
}

unsafe extern "C" fn create_vector_activation(
    input: *const Vector,
    output: *const Vector,
    activation: *const Activation,
    _parameters: *const FilterParameters,
) -> *mut Filter {
    if input.is_null() || output.is_null() || activation.is_null() {
        return std::ptr::null_mut();
    }
    let (input, output, activation) = (*input, *output, activation.read_unaligned());
    finish((|| {
        Some(Filter {
            inputs: vec![input.shape()?],
            output: output.shape()?,
            activation,
            work: Work::Activation,
        })
    })())
}

/// Registers these creators.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        (
            "BNNSFilterCreateFullyConnectedLayer",
            create_fully_connected_layer as usize,
        ),
        ("BNNSFilterCreateConvolutionLayer", create_convolution_layer as usize),
        ("BNNSFilterCreatePoolingLayer", create_pooling_layer as usize),
        (
            "BNNSFilterCreateVectorActivationLayer",
            create_vector_activation as usize,
        ),
    ] {
        registry.function(name, function);
    }
}
