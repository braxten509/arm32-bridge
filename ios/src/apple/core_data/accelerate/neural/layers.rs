//! What the BNNS layers compute, on tensors read into floats with the first dimension fastest.
//!
//! Used by `super::filters` and `super::operations`. Uses nothing outside this folder.
//!
//! Images are `[width, height, channels]`; convolution weights add input and output channel dimensions.
//!
//! Main parts, in order: `Window`, fully connected, convolution, pooling and matrix products.

/// How a kernel moves over an image.
#[derive(Clone, Copy)]
pub(super) struct Window {
    pub(super) kernel: (usize, usize),
    pub(super) stride: (usize, usize),
    pub(super) dilation: (usize, usize),
    pub(super) padding: (usize, usize),
}

impl Window {
    /// The source column or row kernel step `step` reads for destination place `place`, if inside.
    fn source(
        place: usize,
        step: usize,
        stride: usize,
        dilation: usize,
        padding: usize,
        length: usize,
    ) -> Option<usize> {
        (place * stride + step * dilation)
            .checked_sub(padding)
            .filter(|&source| source < length)
    }

    pub(super) fn across(&self, x: usize, step: usize, width: usize) -> Option<usize> {
        Window::source(x, step, self.stride.0, self.dilation.0, self.padding.0, width)
    }

    pub(super) fn down(&self, y: usize, step: usize, height: usize) -> Option<usize> {
        Window::source(y, step, self.stride.1, self.dilation.1, self.padding.1, height)
    }
}

/// `result[o] = sum over i of weights[i, o] * input[i] + bias[o]`.
pub(super) fn fully_connected(input: &[f32], weights: &[f32], bias: &[f32], outputs: usize) -> Vec<f32> {
    (0..outputs)
        .map(|target| {
            let row = weights.iter().skip(target * input.len()).take(input.len());
            let sum: f32 = row.zip(input).map(|(weight, value)| weight * value).sum();
            sum + bias.get(target).copied().unwrap_or(0.0)
        })
        .collect()
}

pub(super) struct Convolution {
    pub(super) window: Window,
    /// Width, height and channels.
    pub(super) input: [usize; 3],
    pub(super) output: [usize; 3],
    /// Channels split into this many independent sets.
    pub(super) groups: usize,
}

impl Convolution {
    /// Input and output channels in each group.
    pub(super) fn per_group(&self) -> (usize, usize) {
        (self.input[2] / self.groups, self.output[2] / self.groups)
    }

    pub(super) fn weight_count(&self) -> usize {
        self.window.kernel.0 * self.window.kernel.1 * self.per_group().0 * self.output[2]
    }

    /// Calls `pair(input index, output index, weight index)` for every product of a forward pass.
    pub(super) fn each(&self, mut pair: impl FnMut(usize, usize, usize)) {
        let [width, height, _] = self.input;
        let [out_width, out_height, out_channels] = self.output;
        let (inputs, outputs) = self.per_group();
        let (kernel_width, kernel_height) = self.window.kernel;
        for target in 0..out_channels {
            let group = target / outputs;
            for i in 0..inputs {
                let channel = group * inputs + i;
                for ky in 0..kernel_height {
                    for kx in 0..kernel_width {
                        let weight = ((target * inputs + i) * kernel_height + ky) * kernel_width + kx;
                        for y in 0..out_height {
                            let Some(from_y) = self.window.down(y, ky, height) else {
                                continue;
                            };
                            for x in 0..out_width {
                                if let Some(from_x) = self.window.across(x, kx, width) {
                                    let from = (channel * height + from_y) * width + from_x;
                                    pair(from, (target * out_height + y) * out_width + x, weight);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    pub(super) fn apply(&self, input: &[f32], weights: &[f32], bias: &[f32]) -> Vec<f32> {
        let mut result = vec![0.0; self.output.iter().product()];
        self.each(|from, to, weight| result[to] += input[from] * weights[weight]);
        add_channel_bias(&mut result, self.output, bias);
        result
    }
}

pub(super) fn add_channel_bias(values: &mut [f32], [width, height, _]: [usize; 3], bias: &[f32]) {
    for (channel, plane) in values.chunks_mut((width * height).max(1)).enumerate() {
        let added = bias.get(channel).copied().unwrap_or(0.0);
        plane.iter_mut().for_each(|value| *value += added);
    }
}

/// Maximum or (`average`) mean over each window, counting only values inside the image.
pub(super) fn pool(
    window: &Window,
    input: &[f32],
    [width, height, channels]: [usize; 3],
    output: [usize; 3],
    average: bool,
    bias: &[f32],
) -> Vec<f32> {
    let mut result = vec![0.0; output.iter().product()];
    let [out_width, out_height, _] = output;
    for channel in 0..output[2].min(channels) {
        for y in 0..out_height {
            for x in 0..out_width {
                let mut best = f32::NEG_INFINITY;
                let (mut sum, mut count) = (0.0, 0.0f32);
                for ky in 0..window.kernel.1 {
                    let Some(from_y) = window.down(y, ky, height) else {
                        continue;
                    };
                    for kx in 0..window.kernel.0 {
                        if let Some(from_x) = window.across(x, kx, width) {
                            let value = input[(channel * height + from_y) * width + from_x];
                            (best, sum, count) = (best.max(value), sum + value, count + 1.0);
                        }
                    }
                }
                let value = if count == 0.0 {
                    0.0
                } else if average {
                    sum / count
                } else {
                    best
                };
                result[(channel * out_height + y) * out_width + x] = value;
            }
        }
    }
    add_channel_bias(&mut result, output, bias);
    result
}

/// A matrix read row by row: `(values, rows, columns)`.
pub(super) struct Matrix {
    pub(super) values: Vec<f32>,
    pub(super) rows: usize,
    pub(super) columns: usize,
}

impl Matrix {
    pub(super) fn transposed(self) -> Matrix {
        let values = (0..self.columns)
            .flat_map(|column| (0..self.rows).map(move |row| (row, column)))
            .map(|(row, column)| self.values[row * self.columns + column])
            .collect();
        Matrix {
            values,
            rows: self.columns,
            columns: self.rows,
        }
    }

    /// `alpha * self * other`, or `None` when the inner sizes differ.
    pub(super) fn times(&self, other: &Matrix, alpha: f32) -> Option<Matrix> {
        if self.columns != other.rows {
            return None;
        }
        let mut values = vec![0.0; self.rows * other.columns];
        for (row, made) in values.chunks_mut(other.columns.max(1)).enumerate() {
            for inner in 0..self.columns {
                let factor = alpha * self.values[row * self.columns + inner];
                let line = &other.values[inner * other.columns..][..other.columns];
                for (value, &from) in made.iter_mut().zip(line) {
                    *value += factor * from;
                }
            }
        }
        Some(Matrix {
            values,
            rows: self.rows,
            columns: other.columns,
        })
    }
}
