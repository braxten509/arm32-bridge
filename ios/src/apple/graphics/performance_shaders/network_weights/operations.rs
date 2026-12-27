//! The sums of the convolution, transposed and binary layers.
//!
//! Used by `super` (`network_weights`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

/// Everything that turns a convolution's sums into its result.
#[derive(Clone)]
pub(super) struct Finish {
    pub(super) bias: Arc<Vec<f32>>,
    pub(super) mean: Arc<Vec<f32>>,
    pub(super) variance: Arc<Vec<f32>>,
    pub(super) gamma: Arc<Vec<f32>>,
    pub(super) beta: Arc<Vec<f32>>,
    pub(super) epsilon: f32,
    pub(super) neuron: Neuron,
}

impl Finish {
    pub(super) fn of(kernel: Id) -> Finish {
        Finish {
            bias: numbers(kernel, "bias"),
            mean: numbers(kernel, "mean"),
            variance: numbers(kernel, "variance"),
            gamma: numbers(kernel, "gamma"),
            beta: numbers(kernel, "normalizationBeta"),
            epsilon: real(kernel, "epsilon", 0.0),
            neuron: kept_neuron(kernel),
        }
    }

    pub(super) fn apply(&self, sum: f32, channel: usize) -> f32 {
        let mut value = sum + self.bias.get(channel).copied().unwrap_or(0.0);
        if let (Some(mean), Some(variance)) = (self.mean.get(channel), self.variance.get(channel)) {
            let scaled = (value - mean) / (variance + self.epsilon).sqrt();
            let gamma = self.gamma.get(channel).copied().unwrap_or(1.0);
            value = scaled * gamma + self.beta.get(channel).copied().unwrap_or(0.0);
        }
        self.neuron.apply(value, channel)
    }
}

/// The sizes of a kernel's weights.
#[derive(Clone, Copy)]
pub(super) struct Sizes {
    pub(super) inputs: usize,
    pub(super) outputs: usize,
    pub(super) groups: usize,
}

impl Sizes {
    pub(super) fn of(kernel: Id) -> Sizes {
        let groups = whole(kernel, "groups", 1).max(1);
        Sizes {
            inputs: (whole(kernel, "inputFeatureChannels", 1) / groups).max(1),
            outputs: whole(kernel, "outputFeatureChannels", 1).max(1),
            groups,
        }
    }

    /// The first source channel an output channel's group reads.
    pub(super) fn first_input(&self, output: usize) -> usize {
        (output / (self.outputs / self.groups).max(1)) * self.inputs
    }
}

/// Moves the channels of a result `factor` times larger into its pixels (depth to space).
pub(super) fn shuffle(small: &Picture, output: &mut Picture, factor: usize) {
    let channels = output.channels;
    output.fill(|image, x, y, pixel| {
        let part = (y % factor) * factor + x % factor;
        for (channel, value) in pixel.iter_mut().enumerate() {
            let from = part * channels + channel;
            let (at_x, at_y) = (x / factor, y / factor);
            if from < small.channels && at_x < small.width && at_y < small.height {
                *value = small.get(image, at_x, at_y, from);
            }
        }
    });
}

/// A convolution whose window starts at `corner(x, y)` of the source.
pub(super) fn sums(
    source: &Picture,
    output: &mut Picture,
    weights: &[f32],
    sizes: Sizes,
    finish: &Finish,
    size: [usize; 2],
    dilation: [usize; 2],
    corner: impl Fn(usize, usize) -> (isize, isize) + Sync,
    edge: super::super::picture::Edge,
) {
    let [width, height] = size;
    output.fill(|image, x, y, pixel| {
        let (left, top) = corner(x, y);
        for (channel, value) in pixel.iter_mut().enumerate() {
            if channel >= sizes.outputs {
                break;
            }
            let first = sizes.first_input(channel);
            let mut sum = 0.0;
            let mut weight = channel * width * height * sizes.inputs;
            for down in 0..height {
                let at_y = top + (down * dilation[1]) as isize;
                for across in 0..width {
                    let at_x = left + (across * dilation[0]) as isize;
                    let place = (edge.place(at_x, source.width), edge.place(at_y, source.height));
                    if let (Some(at_x), Some(at_y)) = place {
                        let numbers = source.pixel(image.min(source.images - 1), at_x, at_y);
                        let numbers = &numbers[first.min(numbers.len())..];
                        let kept = weights.get(weight..weight + sizes.inputs).unwrap_or(&[]);
                        sum += kept
                            .iter()
                            .zip(numbers)
                            .map(|(first_value, second_value)| first_value * second_value)
                            .sum::<f32>();
                    }
                    weight += sizes.inputs;
                }
            }
            *value = finish.apply(sum, channel);
        }
    });
}

pub(super) fn convolve(kernel: Id) -> Operation {
    let weights = numbers(kernel, "weights");
    let sizes = Sizes::of(kernel);
    let finish = Finish::of(kernel);
    let factor = whole(kernel, "subPixelScaleFactor", 1).max(1);
    Arc::new(move |source, output, window| {
        let size = [window.width, window.height];
        let corner = |x, y| window.corner(x, y);
        if factor == 1 {
            sums(
                source,
                output,
                &weights,
                sizes,
                &finish,
                size,
                window.dilation,
                corner,
                window.edge,
            );
            return;
        }
        let (width, height) = (output.width.div_ceil(factor), output.height.div_ceil(factor));
        let mut small = Picture::new(width, height, sizes.outputs, output.images);
        sums(
            source,
            &mut small,
            &weights,
            sizes,
            &finish,
            size,
            window.dilation,
            corner,
            window.edge,
        );
        shuffle(&small, output, factor);
    })
}

/// A convolution as large as its source: it looks from the source's upper left corner.
pub(super) fn connect(kernel: Id) -> Operation {
    let weights = numbers(kernel, "weights");
    let sizes = Sizes::of(kernel);
    let finish = Finish::of(kernel);
    Arc::new(move |source, output, window| {
        let size = [window.width, window.height];
        let corner = |x: usize, y: usize| {
            (
                window.offset[0] + (x * window.stride[0]) as isize,
                window.offset[1] + (y * window.stride[1]) as isize,
            )
        };
        sums(
            source,
            output,
            &weights,
            sizes,
            &finish,
            size,
            window.dilation,
            corner,
            window.edge,
        );
    })
}

/// The adjoint of a convolution: cross-correlates the zero-inserted strided source with the kernel weights.
pub(super) fn transpose_convolve(kernel: Id) -> Operation {
    let weights = numbers(kernel, "weights");
    let sizes = Sizes::of(kernel);
    let finish = Finish::of(kernel);
    let kernel_offset_x = property_get(kernel, "kernelOffsetX").unwrap_or(0) as isize;
    let kernel_offset_y = property_get(kernel, "kernelOffsetY").unwrap_or(0) as isize;
    Arc::new(move |source, output, window| {
        let [stride_x, stride_y] = window.stride;
        let [dilation_x, dilation_y] = window.dilation;
        let [span_x, span_y] = window.span();
        output.fill(|image, x, y, pixel| {
            let center_x = x as isize + window.offset[0] + kernel_offset_x - (span_x / 2) as isize;
            let center_y = y as isize + window.offset[1] + kernel_offset_y - (span_y / 2) as isize;
            let image = image.min(source.images - 1);
            for (channel, value) in pixel.iter_mut().enumerate() {
                if channel >= sizes.outputs {
                    break;
                }
                let group = channel / (sizes.outputs / sizes.groups).max(1);
                let first = group * sizes.inputs;
                let mut sum = 0.0;
                for down in 0..window.height {
                    let from_y = center_y + (down * dilation_y) as isize;
                    if from_y < 0 || from_y % stride_y as isize != 0 {
                        continue;
                    }
                    let at_y = from_y as usize / stride_y;
                    if at_y >= source.height {
                        continue;
                    }
                    for across in 0..window.width {
                        let from_x = center_x + (across * dilation_x) as isize;
                        if from_x < 0 || from_x % stride_x as isize != 0 {
                            continue;
                        }
                        let at_x = from_x as usize / stride_x;
                        if at_x >= source.width {
                            continue;
                        }
                        let weight = ((channel * window.height + down) * window.width + across) * sizes.inputs;
                        let numbers = source.pixel(image, at_x, at_y);
                        let numbers = &numbers[first.min(numbers.len())..];
                        let kept = weights.get(weight..weight + sizes.inputs).unwrap_or(&[]);
                        sum += kept
                            .iter()
                            .zip(numbers)
                            .map(|(first_value, second_value)| first_value * second_value)
                            .sum::<f32>();
                    }
                }
                *value = finish.apply(sum, channel);
            }
        });
    })
}

/// How a binary layer compares (`MPSCNNBinaryConvolutionType`).
pub(super) const BINARY_WEIGHTS: usize = 0;
pub(super) const XNOR: usize = 1;

pub(super) fn register_binary() {
    let convolution = kernel_class(
        "MPSCNNBinaryConvolution",
        "MPSCNNKernel",
        &[
            ("inputFeatureChannels", Whole(1)),
            ("outputFeatureChannels", Whole(1)),
            ("groups", Whole(1)),
        ],
    );
    let connected = kernel_class("MPSCNNBinaryFullyConnected", "MPSCNNBinaryConvolution", &[]);
    set_shape(convolution, convolve_binary, Shape::Around);
    set_shape(connected, connect_binary, Shape::Single);
    methods(
        convolution,
        &[
            (
                "initWithDevice:convolutionData:scaleValue:type:flags:",
                init_binary as usize,
            ),
            (
                "initWithDevice:convolutionData:outputBiasTerms:outputScaleTerms:inputBiasTerms:inputScaleTerms:type:flags:",
                init_binary_terms as usize,
            ),
        ],
    );
}

/// Reads the bit weights: each kernel place holds one bit for every input channel, in 32 bit words.
pub(super) fn load_bits(this: Id, source: Id) {
    if source == 0 {
        return;
    }
    if runtime::responds(source, "load") {
        runtime::send(source, "load", &[]);
    }
    take_descriptor(this, runtime::send(source, "descriptor", &[]) as Id);
    let sizes = Sizes::of(this);
    let places = sizes.outputs * whole(this, "kernelWidth", 1) * whole(this, "kernelHeight", 1);
    let words = sizes.inputs.div_ceil(32);
    let pointer = runtime::send(source, "weights", &[]) as *const u32;
    let mut weights = Vec::with_capacity(places * sizes.inputs);
    for place in 0..places {
        for input in 0..sizes.inputs {
            let set = !pointer.is_null() && {
                // SAFETY: the data source promises `words` words for each kernel place.
                let word = unsafe { pointer.add(place * words + input / 32).read_unaligned() };
                word >> (input % 32) & 1 == 1
            };
            weights.push(if set { 1.0 } else { -1.0 });
        }
    }
    keep_numbers(this, "weights", weights);
    let bias = if runtime::responds(source, "biasTerms") {
        runtime::send(source, "biasTerms", &[]) as *const f32
    } else {
        std::ptr::null()
    };
    keep_numbers(this, "bias", floats_at(bias, sizes.outputs));
    if runtime::responds(source, "purge") {
        runtime::send(source, "purge", &[]);
    }
}

pub(crate) extern "C" fn init_binary(
    this: Id,
    _: Sel,
    device: Id,
    source: Id,
    scale: f32,
    kind: usize,
    _flags: usize,
) -> Id {
    start(this, device);
    load_bits(this, source);
    let outputs = whole(this, "outputFeatureChannels", 1);
    keep_numbers(this, "outputScale", vec![scale; outputs]);
    property_set(this, "binaryType", kind as u64);
    this
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn init_binary_terms(
    this: Id,
    _: Sel,
    device: Id,
    source: Id,
    output_bias: *const f32,
    output_scale: *const f32,
    input_bias: *const f32,
    input_scale: *const f32,
    kind: usize,
    _flags: usize,
) -> Id {
    start(this, device);
    load_bits(this, source);
    let sizes = Sizes::of(this);
    let inputs = sizes.inputs * sizes.groups;
    if !output_bias.is_null() {
        keep_numbers(this, "bias", floats_at(output_bias, sizes.outputs));
    }
    keep_numbers(this, "outputScale", floats_at(output_scale, sizes.outputs));
    keep_numbers(this, "inputBias", floats_at(input_bias, inputs));
    keep_numbers(this, "inputScale", floats_at(input_scale, inputs));
    property_set(this, "binaryType", kind as u64);
    this
}

/// The source as the layer compares it: shifted and scaled, then +1 or -1 unless only weights are binary.
pub(super) fn prepared(source: &Picture, kernel: &Binary) -> Picture {
    let mut picture = source.clone();
    let channels = picture.channels.max(1);
    for pixel in picture.values.chunks_exact_mut(channels) {
        for (channel, value) in pixel.iter_mut().enumerate() {
            let scale = kernel.input_scale.get(channel).copied().unwrap_or(1.0);
            let bias = kernel.input_bias.get(channel).copied().unwrap_or(0.0);
            *value = *value * scale + bias;
            if kernel.kind == XNOR {
                *value = if *value >= 0.0 { 1.0 } else { -1.0 };
            } else if kernel.kind != BINARY_WEIGHTS {
                *value = if *value >= 0.0 { 1.0 } else { 0.0 };
            }
        }
    }
    picture
}

#[derive(Clone)]
pub(super) struct Binary {
    pub(super) weights: Arc<Vec<f32>>,
    pub(super) input_bias: Arc<Vec<f32>>,
    pub(super) input_scale: Arc<Vec<f32>>,
    pub(super) output_scale: Arc<Vec<f32>>,
    pub(super) bias: Arc<Vec<f32>>,
    pub(super) sizes: Sizes,
    pub(super) kind: usize,
}

pub(super) fn binary(kernel: Id, whole_source: bool) -> Operation {
    let layer = Binary {
        weights: numbers(kernel, "weights"),
        input_bias: numbers(kernel, "inputBias"),
        input_scale: numbers(kernel, "inputScale"),
        output_scale: numbers(kernel, "outputScale"),
        bias: numbers(kernel, "bias"),
        sizes: Sizes::of(kernel),
        kind: whole(kernel, "binaryType", BINARY_WEIGHTS),
    };
    Arc::new(move |source, output, window| {
        let source = prepared(source, &layer);
        // Scales and biases come after the sums.
        let plain = Finish {
            bias: Arc::default(),
            mean: Arc::default(),
            variance: Arc::default(),
            gamma: Arc::default(),
            beta: Arc::default(),
            epsilon: 0.0,
            neuron: Neuron::new(neurons::NONE, 0.0, 0.0, 0.0),
        };
        let corner = |x: usize, y: usize| {
            if whole_source {
                (window.offset[0], window.offset[1])
            } else {
                window.corner(x, y)
            }
        };
        let size = [window.width, window.height];
        sums(
            &source,
            output,
            &layer.weights,
            layer.sizes,
            &plain,
            size,
            window.dilation,
            corner,
            window.edge,
        );
        let channels = output.channels.max(1);
        for pixel in output.values.chunks_exact_mut(channels) {
            for (channel, value) in pixel.iter_mut().enumerate() {
                let scale = layer.output_scale.get(channel).copied().unwrap_or(1.0);
                *value = *value * scale + layer.bias.get(channel).copied().unwrap_or(0.0);
            }
        }
    })
}

pub(super) fn convolve_binary(kernel: Id) -> Operation {
    binary(kernel, false)
}

pub(super) fn connect_binary(kernel: Id) -> Operation {
    binary(kernel, true)
}
