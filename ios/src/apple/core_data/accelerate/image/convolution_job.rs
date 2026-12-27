//! What every convolution shares: the checked images, the edge styles, and the two filtering engines.
//!
//! Used by `super::{convolution, morphology}`. Uses `super` for buffers, planes and flags.
//!
//! As in vImage, kernels are applied as written (not turned around), centered on each pixel.
//!
//! Main parts, in order: `Job` and its checks, writing the result, the full two-dimensional kernel, and
//! the separable passes.

use super::{
    Buffer, Plane, Sample, BACKGROUND_COLOR_FILL, COPY_IN_PLACE, EDGE_EXTEND, INVALID_EDGE_STYLE, INVALID_KERNEL_SIZE,
    INVALID_OFFSET_X, INVALID_OFFSET_Y, LEAVE_ALPHA_UNCHANGED, NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT,
    TRUNCATE_KERNEL,
};

const EDGE_STYLES: u32 = COPY_IN_PLACE | BACKGROUND_COLOR_FILL | EDGE_EXTEND | TRUNCATE_KERNEL;

/// A source, the region of it to filter and how it continues past its sides.
pub(super) struct Job {
    pub(super) source: Plane,
    pub(super) target: Buffer,
    offset: (usize, usize),
    /// Half the kernel's width and height.
    pub(super) radius: (usize, usize),
    edges: u32,
    background: Vec<f32>,
    flags: u32,
}

/// What a program asks of a filter.
pub(super) struct Request<'a> {
    pub(super) source: *const Buffer,
    pub(super) target: *const Buffer,
    pub(super) offset: (usize, usize),
    /// Height and width, as vImage orders them.
    pub(super) kernel: (u32, u32),
    pub(super) background: &'a [f32],
    pub(super) flags: u32,
}

impl Job {
    pub(super) unsafe fn new<S: Sample>(request: Request<'_>, channels: usize) -> Result<Job, isize> {
        let (height, width) = request.kernel;
        if height % 2 == 0 || width % 2 == 0 {
            return Err(INVALID_KERNEL_SIZE);
        }
        let size = size_of::<S>() * channels;
        let source = Buffer::read(request.source, size)?;
        let target = Buffer::read(request.target, size)?;
        let edges = request.flags & EDGE_STYLES;
        if edges.count_ones() != 1 {
            return Err(INVALID_EDGE_STYLE);
        }
        if request.offset.0 >= source.width {
            return Err(INVALID_OFFSET_X);
        }
        if request.offset.1 >= source.height {
            return Err(INVALID_OFFSET_Y);
        }
        if target.width > source.width - request.offset.0 || target.height > source.height - request.offset.1 {
            return Err(ROI_LARGER_THAN_INPUT);
        }
        if edges == BACKGROUND_COLOR_FILL && request.background.len() < channels {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let mut background = request.background.to_vec();
        background.resize(channels, 0.0);
        Ok(Job {
            source: Plane::read::<S>(&source, channels),
            target,
            offset: request.offset,
            radius: (width as usize / 2, height as usize / 2),
            edges,
            background,
            flags: request.flags,
        })
    }

    pub(super) fn truncates(&self) -> bool {
        self.edges == TRUNCATE_KERNEL
    }

    /// The pixel standing at a source position, or `None` where a truncated kernel skips.
    #[inline(always)]
    pub(super) fn at(&self, x: isize, y: isize) -> Option<&[f32]> {
        let inside = x >= 0 && y >= 0 && (x as usize) < self.source.width && (y as usize) < self.source.height;
        if !inside {
            match self.edges {
                TRUNCATE_KERNEL => return None,
                BACKGROUND_COLOR_FILL => return Some(&self.background),
                _ => {}
            }
        }
        Some(self.source.pixel(
            x.clamp(0, self.source.width as isize - 1) as usize,
            y.clamp(0, self.source.height as isize - 1) as usize,
        ))
    }

    /// The source position of a destination pixel.
    pub(super) fn center(&self, x: usize, y: usize) -> (isize, isize) {
        ((x + self.offset.0) as isize, (y + self.offset.1) as isize)
    }

    /// An empty result of the destination's size.
    pub(super) fn blank(&self) -> Plane {
        Plane::zero(self.target.width, self.target.height, self.source.channels)
    }

    /// Writes a result, keeping the source's pixels where the flags say so.
    pub(super) unsafe fn finish<S: Sample>(&self, mut result: Plane) {
        let (radius_x, radius_y) = (self.radius.0 as isize, self.radius.1 as isize);
        let keeps_alpha = self.flags & LEAVE_ALPHA_UNCHANGED != 0 && self.source.channels == 4;
        if keeps_alpha || self.edges == COPY_IN_PLACE {
            for y in 0..result.height {
                for x in 0..result.width {
                    let (column, row) = self.center(x, y);
                    let inside = column >= radius_x
                        && column + radius_x < self.source.width as isize
                        && row >= radius_y
                        && row + radius_y < self.source.height as isize;
                    let original = self.source.pixel(column as usize, row as usize);
                    if self.edges == COPY_IN_PLACE && !inside {
                        result.pixel_mut(x, y).copy_from_slice(original);
                    } else if keeps_alpha {
                        result.pixel_mut(x, y)[0] = original[0];
                    }
                }
            }
        }
        result.write::<S>(&self.target);
    }
}

/// A full kernel per channel: each result is `sum / divisor + bias`.
pub(super) struct Kernel {
    pub(super) weights: Vec<f32>,
    pub(super) divisor: f32,
    pub(super) bias: f32,
}

/// Applies one kernel to every channel, or one each when four are given.
pub(super) fn correlate(job: &Job, kernels: &[Kernel]) -> Plane {
    let mut result = job.blank();
    let (width, height) = (job.radius.0 * 2 + 1, job.radius.1 * 2 + 1);
    let totals: Vec<f32> = kernels.iter().map(|kernel| kernel.weights.iter().sum()).collect();
    for y in 0..result.height {
        for x in 0..result.width {
            let (column, row) = job.center(x, y);
            let mut sums = [0.0f32; 4];
            let mut used = [0.0f32; 4];
            for down in 0..height {
                for across in 0..width {
                    let from_x = column - job.radius.0 as isize + across as isize;
                    let from_y = row - job.radius.1 as isize + down as isize;
                    let Some(pixel) = job.at(from_x, from_y) else {
                        continue;
                    };
                    for (channel, &value) in pixel.iter().enumerate() {
                        let weight = kernels[channel.min(kernels.len() - 1)].weights[down * width + across];
                        sums[channel] += value * weight;
                        used[channel] += weight;
                    }
                }
            }
            for (channel, out) in result.pixel_mut(x, y).iter_mut().enumerate() {
                let index = channel.min(kernels.len() - 1);
                let kernel = &kernels[index];
                // A truncated kernel keeps its overall gain.
                let scale = if job.truncates() && used[channel] != 0.0 && totals[index] != 0.0 {
                    totals[index] / used[channel]
                } else {
                    1.0
                };
                *out = sums[channel] * scale / kernel.divisor + kernel.bias;
            }
        }
    }
    result
}

/// One axis of a separable filter.
pub(super) enum Line {
    /// Equal weights over this many samples.
    Box(usize),
    /// Weights rising to the middle and falling again, over this many samples.
    Tent(usize),
    Weights(Vec<f32>),
}

impl Line {
    fn length(&self) -> usize {
        match self {
            Line::Box(length) | Line::Tent(length) => *length,
            Line::Weights(weights) => weights.len(),
        }
    }

    /// Filters `input` into the `input.len() - length + 1` sums it yields. Weights are unscaled.
    fn apply(&self, input: &[f64]) -> Vec<f64> {
        let boxed = |input: &[f64], length: usize| {
            let mut sum: f64 = input[..length - 1].iter().sum();
            (length - 1..input.len())
                .map(|end| {
                    sum += input[end];
                    let made = sum;
                    sum -= input[end + 1 - length];
                    made
                })
                .collect::<Vec<f64>>()
        };
        match self {
            Line::Box(length) => boxed(input, *length),
            // A tent is two boxes of half its width, one after the other.
            Line::Tent(length) => boxed(&boxed(input, length.div_ceil(2)), length.div_ceil(2)),
            Line::Weights(weights) => input
                .windows(weights.len())
                .map(|window| {
                    window
                        .iter()
                        .zip(weights)
                        .map(|(&value, &weight)| value * f64::from(weight))
                        .sum()
                })
                .collect(),
        }
    }

    fn total(&self) -> f64 {
        match self {
            Line::Box(length) => *length as f64,
            Line::Tent(length) => (length.div_ceil(2) as f64).powi(2),
            Line::Weights(weights) => weights.iter().map(|&weight| f64::from(weight)).sum(),
        }
    }
}

/// Filters rows then columns. With `averaging` the sums are divided by the weights used.
pub(super) fn separable(job: &Job, across: &Line, down: &Line, averaging: bool, bias: f32) -> Plane {
    let mut result = job.blank();
    let channels = job.source.channels;
    let (width, height) = (result.width, result.height);
    let (radius_x, radius_y) = (across.length() / 2, down.length() / 2);
    let lines = height + 2 * radius_y;
    let total = across.total() * down.total();
    let truncates = job.truncates();
    for channel in 0..channels {
        // Row sums over every row the columns will need, with the weight each one used.
        let mut sums = vec![0.0f64; width * lines];
        let mut used = vec![0.0f64; width * lines];
        for line in 0..lines {
            let row = job.center(0, 0).1 - radius_y as isize + line as isize;
            let start = job.center(0, 0).0 - radius_x as isize;
            let pixels: Vec<Option<f32>> = (0..width + 2 * radius_x)
                .map(|step| job.at(start + step as isize, row).map(|pixel| pixel[channel]))
                .collect();
            let values: Vec<f64> = pixels.iter().map(|value| f64::from(value.unwrap_or(0.0))).collect();
            sums[line * width..][..width].copy_from_slice(&across.apply(&values)[..width]);
            if truncates {
                let present: Vec<f64> = pixels
                    .iter()
                    .map(|value| f64::from(u8::from(value.is_some())))
                    .collect();
                used[line * width..][..width].copy_from_slice(&across.apply(&present)[..width]);
            }
        }
        for x in 0..width {
            let column: Vec<f64> = (0..lines).map(|line| sums[line * width + x]).collect();
            let filtered = down.apply(&column);
            let weights = truncates.then(|| {
                let column: Vec<f64> = (0..lines).map(|line| used[line * width + x]).collect();
                down.apply(&column)
            });
            for y in 0..height {
                let mut value = filtered[y];
                match &weights {
                    Some(weights) if weights[y] != 0.0 => {
                        value = value / weights[y] * if averaging { 1.0 } else { total };
                    }
                    _ if averaging => value /= total,
                    _ => {}
                }
                result.pixel_mut(x, y)[channel] = value as f32 + bias;
            }
        }
    }
    result
}
