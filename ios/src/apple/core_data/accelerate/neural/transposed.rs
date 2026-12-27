//! The BNNS transposed convolution: a convolution run backwards, so that it grows the image.
//!
//! Used by `super::register`. Uses `super::filters` for `Filter`, `super::tensor_layers` for the
//! parameters, `super::layers` for the convolution, `super::layer_kinds` for the passes and
//! `loader::symbols`.
//!
//! The weights are `[kernel width, kernel height, input channels, output channels]` of this layer.
//!
//! Main parts, in order: `Transposed`, the creator and `register`.

use super::filters::{finish, lends, Filter, FilterParameters, Stored, Work};
use super::gradients::channel_sums;
use super::layer_kinds::{Gradients, Layer};
use super::layers::{add_channel_bias, Convolution, Window};
use super::tensor_layers::{image_sizes, optional, ConvolutionTensors};
use super::Shape;
use crate::loader::symbols::Registry;

struct Transposed {
    /// The forward convolution this layer undoes the shape of: its input is this layer's output.
    convolution: Convolution,
    weights: Stored,
    bias: Stored,
}

impl Transposed {
    /// Where the convolution's weight number `index` sits among this layer's stored weights.
    fn stored_index(&self, index: usize) -> usize {
        let kernel = self.convolution.window.kernel.0 * self.convolution.window.kernel.1;
        let (inputs, outputs) = self.convolution.per_group();
        // The convolution orders by (its output, its input); this layer stores the reverse, its input
        // channels counted within a group.
        let (target, inner) = (index / kernel / inputs, index / kernel % inputs);
        let own_output = target / outputs * inputs + inner;
        (own_output * outputs + target % outputs) * kernel + index % kernel
    }
}

impl Layer for Transposed {
    fn forward(&self, loaded: &[Vec<f32>]) -> Option<Vec<f32>> {
        let input = loaded.first()?;
        let weights = unsafe { self.weights.values() };
        let ready = input.len() >= self.convolution.output.iter().product();
        (ready && weights.len() >= self.convolution.weight_count()).then_some(())?;
        let mut made = vec![0.0; self.convolution.input.iter().product()];
        self.convolution
            .each(|from, to, weight| made[from] += input[to] * weights[self.stored_index(weight)]);
        add_channel_bias(&mut made, self.convolution.input, &unsafe { self.bias.values() });
        Some(made)
    }

    fn backward(&self, inputs: &[Vec<Vec<f32>>], deltas: &[Vec<f32>]) -> Option<Gradients> {
        let weights = unsafe { self.weights.values() };
        let mut made = Gradients {
            weights: vec![0.0; self.convolution.weight_count()],
            ..Gradients::default()
        };
        let [width, height, _] = self.convolution.input;
        for (entry, delta) in inputs.iter().zip(deltas) {
            let input = entry.first()?;
            let mut back = vec![0.0; input.len()];
            self.convolution.each(|from, to, weight| {
                let at = self.stored_index(weight);
                back[to] += delta[from] * weights[at];
                made.weights[at] += input[to] * delta[from];
            });
            channel_sums(&mut made.bias, delta, width * height);
            made.inputs.push(vec![back]);
        }
        Some(made)
    }
}

unsafe extern "C" fn create(layer: *const ConvolutionTensors, parameters: *const FilterParameters) -> *mut Filter {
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
                kernel: (weights.size(0), weights.size(1)),
                stride: (layer.x_stride.max(1), layer.y_stride.max(1)),
                dilation: (layer.x_dilation.max(1), layer.y_dilation.max(1)),
                padding: (layer.x_padding, layer.y_padding),
            },
            input: image_sizes(&output),
            output: image_sizes(&input),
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
            work: Work::Layer(Box::new(Transposed {
                convolution,
                weights: optional(&layer.weights, lend),
                bias: optional(&layer.bias, lend),
            })),
        })
    })())
}

/// Registers the transposed convolution creator.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSFilterCreateLayerTransposedConvolution", create as usize);
}
