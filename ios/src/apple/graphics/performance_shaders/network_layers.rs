//! The network layers without weights of their own: pooling, activation, softmax and the normalizations.
//!
//! Used by `super::register` and the graph. Uses `super::{kernel, network_kernels, neurons, picture}`.
//!
//! Main parts, in order: the classes, pooling, activations and their descriptor, softmax, and the
//! normalizations (spatial, cross channel, local contrast, batch, instance and group).

use std::sync::Arc;

use super::kernel::{keep_numbers, kernel_class, numbers, real, set_real, start, whole};
use super::network_kernels::{same_channels, set_layer, set_window, Layer, Operation, Shape, Window};
use super::neurons::{self, Neuron};
use super::picture::{Edge, Picture};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Single, Strong, Whole};
use crate::apple::shared::object::{class_methods, methods, register_empty_protocol};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

mod activations;
use activations::*;
pub(crate) use activations::{describe_neuron, describe_slopes, keep_neuron, kept_neuron, neuron_of_descriptor};
mod normalizations;
pub(crate) use normalizations::init_from_source;
use normalizations::*;

/// The smallest step added to a variance when a data source names none.
const EPSILON: f32 = 1e-5;

pub(super) fn register() {
    register_pooling();
    register_neurons();
    register_softmax();
    register_normalizations();
}

fn layer(class: Class, operation: fn(Id) -> Operation) {
    set_layer(
        class,
        Layer {
            operation,
            channels: same_channels,
            shape: Shape::Around,
        },
    );
}

fn register_pooling() {
    let base = kernel_class("MPSCNNPooling", "MPSCNNKernel", &[]);
    methods(
        base,
        &[
            ("initWithDevice:kernelWidth:kernelHeight:", init_pooling as usize),
            (
                "initWithDevice:kernelWidth:kernelHeight:strideInPixelsX:strideInPixelsY:",
                init_strided_pooling as usize,
            ),
        ],
    );
    for (name, parent, operation) in [
        ("MPSCNNPoolingMax", "MPSCNNPooling", pool_most as fn(Id) -> Operation),
        ("MPSCNNPoolingAverage", "MPSCNNPooling", pool_mean),
        ("MPSCNNPoolingL2Norm", "MPSCNNPooling", pool_length),
        ("MPSCNNDilatedPoolingMax", "MPSCNNPooling", pool_most),
    ] {
        layer(kernel_class(name, parent, &[]), operation);
    }
    methods(
        runtime::class_named("MPSCNNDilatedPoolingMax"),
        &[(
            "initWithDevice:kernelWidth:kernelHeight:dilationRateX:dilationRateY:strideInPixelsX:strideInPixelsY:",
            init_dilated_pooling as usize,
        )],
    );
}

extern "C" fn init_pooling(this: Id, _: Sel, device: Id, width: usize, height: usize) -> Id {
    start(this, device);
    set_window(this, width, height, 1, 1);
    this
}

extern "C" fn init_strided_pooling(
    this: Id,
    _: Sel,
    device: Id,
    width: usize,
    height: usize,
    stride_x: usize,
    stride_y: usize,
) -> Id {
    start(this, device);
    set_window(this, width, height, stride_x, stride_y);
    this
}

#[allow(clippy::too_many_arguments)]
extern "C" fn init_dilated_pooling(
    this: Id,
    _: Sel,
    device: Id,
    width: usize,
    height: usize,
    dilation_x: usize,
    dilation_y: usize,
    stride_x: usize,
    stride_y: usize,
) -> Id {
    start(this, device);
    set_window(this, width, height, stride_x, stride_y);
    property_set(this, "dilationRateX", dilation_x.max(1) as u64);
    property_set(this, "dilationRateY", dilation_y.max(1) as u64);
    this
}

/// Folds the numbers of each window; `inside` says whether a number lies in the source.
fn pool(finish: fn(&[f32], usize) -> f32, keep_outside: bool) -> Operation {
    Arc::new(move |source, output, window| {
        output.fill(|image, x, y, pixel| {
            let (left, top) = window.corner(x, y);
            let mut found = Vec::with_capacity(window.width * window.height);
            for (channel, value) in pixel.iter_mut().enumerate() {
                found.clear();
                for down in 0..window.height {
                    for across in 0..window.width {
                        let at_x = left + (across * window.dilation[0]) as isize;
                        let at_y = top + (down * window.dilation[1]) as isize;
                        let inside =
                            at_x >= 0 && at_y >= 0 && (at_x as usize) < source.width && (at_y as usize) < source.height;
                        if inside {
                            found.push(source.sample(image, at_x, at_y, channel, Edge::Zero));
                        } else if keep_outside && !window.inside_only && window.edge != Edge::Zero {
                            found.push(source.sample(image, at_x, at_y, channel, window.edge));
                        }
                    }
                }
                let whole_window = window.width * window.height;
                let count = if window.inside_only { found.len() } else { whole_window };
                *value = finish(&found, count.max(1));
            }
        });
    })
}

fn pool_most(_: Id) -> Operation {
    pool(
        |found, _| {
            let most = found.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            if most.is_finite() {
                most
            } else {
                0.0
            }
        },
        false,
    )
}

fn pool_mean(_: Id) -> Operation {
    pool(|found, count| found.iter().sum::<f32>() / count as f32, true)
}

fn pool_length(_: Id) -> Operation {
    pool(
        |found, _| found.iter().map(|value| value * value).sum::<f32>().sqrt(),
        true,
    )
}

fn register_softmax() {
    for (name, operation) in [
        ("MPSCNNSoftMax", soft_max as fn(Id) -> Operation),
        ("MPSCNNLogSoftMax", log_soft_max),
    ] {
        layer(kernel_class(name, "MPSCNNKernel", &[]), operation);
    }
}

/// The logarithms of the softmax over the channels, or the softmax itself.
fn shares(logarithms: bool) -> Operation {
    Arc::new(move |source, output, window| {
        output.fill(|image, x, y, pixel| {
            let (at_x, at_y) = window.corner(x, y);
            for (channel, value) in pixel.iter_mut().enumerate() {
                *value = source.sample(image, at_x, at_y, channel, window.edge);
            }
            let most = pixel.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let total: f32 = pixel.iter().map(|value| (value - most).exp()).sum();
            for value in pixel.iter_mut() {
                let logarithm = *value - most - total.ln();
                *value = if logarithms { logarithm } else { logarithm.exp() };
            }
        });
    })
}

fn soft_max(_: Id) -> Operation {
    shares(false)
}

fn log_soft_max(_: Id) -> Operation {
    shares(true)
}
