//! The window filters of `MPSImage`: convolutions, blurs, edges and morphology.
//!
//! Used by `super::register`. Uses `super::{kernel, picture}`.
//!
//! Every window is centered on the source place of the pixel written: `offset` plus its place in the
//! destination rectangle.
//!
//! Main parts, in order: the classes, `init…` methods, and the filters they build.

use std::sync::Arc;

use super::kernel::{
    floats_at, keep_numbers, kernel_class, numbers, real, set_maker, set_reach, set_real, start, whole, Filter,
};
use super::picture::{Edge, Picture};
use crate::apple::shared::described::Kind::{Flag, Single, Whole};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{Class, Id, Sel};

/// The weights of red, green and blue in a gray value.
pub(super) const GRAY: [f32; 3] = [0.299, 0.587, 0.114];
const LEAST_MEDIAN: usize = 3;
const MOST_MEDIAN: usize = 9;
const WIDEST_WINDOW: usize = 1025;
const LAPLACIAN: [f32; 9] = [0.0, 1.0, 0.0, 1.0, -4.0, 1.0, 0.0, 1.0, 0.0];

pub(super) fn register() {
    let unary = "MPSUnaryImageKernel";
    let sized = &[("kernelWidth", Whole(1)), ("kernelHeight", Whole(1))];
    let convolution = kernel_class(
        "MPSImageConvolution",
        unary,
        &[
            ("kernelWidth", Whole(1)),
            ("kernelHeight", Whole(1)),
            ("bias", Single(0.0)),
        ],
    );
    methods(
        convolution,
        &[(
            "initWithDevice:kernelWidth:kernelHeight:weights:",
            init_convolution as usize,
        )],
    );
    set_maker(convolution, convolution_filter);
    let laplacian = kernel_class("MPSImageLaplacian", unary, &[("bias", Single(0.0))]);
    methods(laplacian, &[("initWithDevice:", init_laplacian as usize)]);
    set_maker(laplacian, convolution_filter);

    for (name, maker, initializer) in [
        ("MPSImageBox", box_filter as super::kernel::Maker, init_window as usize),
        ("MPSImageTent", tent_filter, init_window as usize),
        ("MPSImageAreaMax", area_most, init_window as usize),
        ("MPSImageAreaMin", area_least, init_window as usize),
    ] {
        let parent = if name == "MPSImageTent" { "MPSImageBox" } else { unary };
        let class = kernel_class(name, parent, sized);
        methods(class, &[("initWithDevice:kernelWidth:kernelHeight:", initializer)]);
        set_maker(class, maker);
    }
    for (name, parent, maker) in [
        ("MPSImageDilate", unary, dilate as super::kernel::Maker),
        ("MPSImageErode", "MPSImageDilate", erode),
    ] {
        let class = kernel_class(name, parent, sized);
        methods(
            class,
            &[(
                "initWithDevice:kernelWidth:kernelHeight:values:",
                init_morphology as usize,
            )],
        );
        set_maker(class, maker);
    }

    let gaussian = kernel_class("MPSImageGaussianBlur", unary, &[("sigma", Single(1.0))]);
    methods(gaussian, &[("initWithDevice:sigma:", init_gaussian as usize)]);
    set_maker(gaussian, gaussian_filter);

    let sobel = kernel_class("MPSImageSobel", unary, &[]);
    methods(
        sobel,
        &[
            ("initWithDevice:", init_sobel as usize),
            ("initWithDevice:linearGrayColorTransform:", init_sobel_gray as usize),
            ("colorTransform", color_transform as usize),
        ],
    );
    set_maker(sobel, sobel_filter);

    let canny = kernel_class(
        "MPSImageCanny",
        unary,
        &[
            ("sigma", Single(std::f32::consts::SQRT_2)),
            ("highThreshold", Single(0.2)),
            ("lowThreshold", Single(0.1)),
            ("useFastMode", Flag(false)),
        ],
    );
    methods(
        canny,
        &[
            ("initWithDevice:", init_sobel as usize),
            ("initWithDevice:linearToGrayScaleTransform:sigma:", init_canny as usize),
            ("colorTransform", color_transform as usize),
        ],
    );
    set_maker(canny, canny_filter);

    let median = kernel_class("MPSImageMedian", unary, &[("kernelDiameter", Whole(3))]);
    methods(median, &[("initWithDevice:kernelDiameter:", init_median as usize)]);
    class_methods(
        median,
        &[
            ("maxKernelDiameter", most_median as usize),
            ("minKernelDiameter", least_median as usize),
        ],
    );
    set_maker(median, median_filter);
}

fn window_of(this: Id) -> (usize, usize) {
    let width = whole(this, "kernelWidth", 1).clamp(1, WIDEST_WINDOW);
    let height = whole(this, "kernelHeight", 1).clamp(1, WIDEST_WINDOW);
    (width, height)
}

fn keep_window(this: Id, width: usize, height: usize) {
    property_set(this, "kernelWidth", width as u64);
    property_set(this, "kernelHeight", height as u64);
    set_reach(this, width / 2, height / 2);
}

extern "C" fn init_window(this: Id, _: Sel, device: Id, width: usize, height: usize) -> Id {
    start(this, device);
    keep_window(this, width, height);
    this
}

extern "C" fn init_convolution(this: Id, _: Sel, device: Id, width: usize, height: usize, weights: *const f32) -> Id {
    start(this, device);
    keep_window(this, width, height);
    keep_numbers(this, "weights", floats_at(weights, width * height));
    this
}

extern "C" fn init_laplacian(this: Id, _: Sel, device: Id) -> Id {
    start(this, device);
    keep_window(this, 3, 3);
    keep_numbers(this, "weights", LAPLACIAN.to_vec());
    this
}

extern "C" fn init_morphology(this: Id, _: Sel, device: Id, width: usize, height: usize, values: *const f32) -> Id {
    start(this, device);
    keep_window(this, width, height);
    keep_numbers(this, "values", floats_at(values, width * height));
    this
}

extern "C" fn init_gaussian(this: Id, _: Sel, device: Id, sigma: f32) -> Id {
    start(this, device);
    set_real(this, "sigma", sigma);
    let reach = gaussian_weights(sigma).len() / 2;
    set_reach(this, reach, reach);
    this
}

extern "C" fn init_sobel(this: Id, _: Sel, device: Id) -> Id {
    start(this, device);
    set_reach(this, 1, 1);
    keep_numbers(this, "transform", GRAY.to_vec());
    this
}

extern "C" fn init_sobel_gray(this: Id, _: Sel, device: Id, transform: *const f32) -> Id {
    init_sobel(this, 0, device);
    if !transform.is_null() {
        keep_numbers(this, "transform", floats_at(transform, 3));
    }
    this
}

extern "C" fn init_canny(this: Id, _: Sel, device: Id, transform: *const f32, sigma: f32) -> Id {
    init_sobel_gray(this, 0, device, transform);
    set_real(this, "sigma", sigma);
    this
}

extern "C" fn color_transform(this: Id, _: Sel) -> *const f32 {
    // The list stays as long as the kernel keeps it.
    numbers(this, "transform").as_ptr()
}

extern "C" fn init_median(this: Id, _: Sel, device: Id, diameter: usize) -> Id {
    start(this, device);
    let diameter = (diameter | 1).clamp(LEAST_MEDIAN, MOST_MEDIAN);
    property_set(this, "kernelDiameter", diameter as u64);
    set_reach(this, diameter / 2, diameter / 2);
    this
}

extern "C" fn most_median(_: Class, _: Sel) -> usize {
    MOST_MEDIAN
}

extern "C" fn least_median(_: Class, _: Sel) -> usize {
    LEAST_MEDIAN
}

/// Sums `weights` times the window around each pixel, plus `bias`.
pub(super) fn convolve(
    source: &Picture,
    output: &mut Picture,
    offset: [isize; 2],
    edge: Edge,
    (width, height): (usize, usize),
    weights: &[f32],
    bias: f32,
) {
    let (left, top) = (width as isize / 2, height as isize / 2);
    output.fill(|image, x, y, pixel| {
        let center_x = x as isize + offset[0];
        let center_y = y as isize + offset[1];
        for (channel, value) in pixel.iter_mut().enumerate() {
            let mut sum = bias;
            for down in 0..height {
                for across in 0..width {
                    let weight = weights.get(down * width + across).copied().unwrap_or(0.0);
                    if weight != 0.0 {
                        let at_x = center_x - left + across as isize;
                        let at_y = center_y - top + down as isize;
                        sum += weight * source.sample(image, at_x, at_y, channel, edge);
                    }
                }
            }
            *value = sum;
        }
    });
}

/// The same for weights that are a row times a column, in two passes.
pub(super) fn convolve_apart(
    source: &Picture,
    output: &mut Picture,
    offset: [isize; 2],
    edge: Edge,
    across: &[f32],
    down: &[f32],
) {
    let (left, top) = (across.len() as isize / 2, down.len() as isize / 2);
    let mut rows = Picture::new(
        output.width,
        output.height + down.len() - 1,
        output.channels,
        output.images,
    );
    rows.fill(|image, x, y, pixel| {
        let center_x = x as isize + offset[0];
        let at_y = y as isize + offset[1] - top;
        for (channel, value) in pixel.iter_mut().enumerate() {
            *value = across
                .iter()
                .enumerate()
                .map(|(index, weight)| {
                    weight * source.sample(image, center_x - left + index as isize, at_y, channel, edge)
                })
                .sum();
        }
    });
    output.fill(|image, x, y, pixel| {
        for (channel, value) in pixel.iter_mut().enumerate() {
            *value = down
                .iter()
                .enumerate()
                .map(|(index, weight)| weight * rows.get(image, x, y + index, channel))
                .sum();
        }
    });
}

fn convolution_filter(kernel: Id) -> Filter {
    let window = window_of(kernel);
    let weights = numbers(kernel, "weights");
    let bias = real(kernel, "bias", 0.0);
    Box::new(move |sources, output, frame| {
        convolve(
            &sources[0],
            output,
            frame.offset[0],
            frame.edge[0],
            window,
            &weights,
            bias,
        );
    })
}

fn separable(across: Vec<f32>, down: Vec<f32>) -> Filter {
    Box::new(move |sources, output, frame| {
        convolve_apart(&sources[0], output, frame.offset[0], frame.edge[0], &across, &down);
    })
}

fn box_filter(kernel: Id) -> Filter {
    let (width, height) = window_of(kernel);
    separable(vec![1.0 / width as f32; width], vec![1.0 / height as f32; height])
}

/// Weights that rise in equal steps to the middle and fall again, adding up to 1.
fn tent_weights(length: usize) -> Vec<f32> {
    let middle = (length as f32 - 1.0) / 2.0;
    let rising: Vec<f32> = (0..length)
        .map(|index| middle + 1.0 - (index as f32 - middle).abs())
        .collect();
    let total: f32 = rising.iter().sum();
    rising.into_iter().map(|weight| weight / total).collect()
}

fn tent_filter(kernel: Id) -> Filter {
    let (width, height) = window_of(kernel);
    separable(tent_weights(width), tent_weights(height))
}

pub(super) fn gaussian_weights(sigma: f32) -> Vec<f32> {
    if sigma.is_nan() || sigma <= 0.0 {
        return vec![1.0];
    }
    let reach = ((sigma * 3.0).ceil() as usize).min(WIDEST_WINDOW / 2);
    let scale = std::f32::consts::FRAC_1_SQRT_2 / sigma;
    let weights: Vec<f32> = (0..=2 * reach)
        .map(|index| {
            let from_middle = index as f32 - reach as f32;
            let high = super::neurons::error_function((from_middle + 0.5) * scale);
            let low = super::neurons::error_function((from_middle - 0.5) * scale);
            0.5 * (high - low)
        })
        .collect();
    let total: f32 = weights.iter().sum();
    weights.into_iter().map(|weight| weight / total).collect()
}

fn gaussian_filter(kernel: Id) -> Filter {
    let weights = gaussian_weights(real(kernel, "sigma", 1.0));
    separable(weights.clone(), weights)
}

/// The gray value of a pixel of `source` under `transform`; a one-channel source is gray already.
pub(super) fn gray_at(source: &Picture, image: usize, x: isize, y: isize, edge: Edge, transform: &[f32]) -> f32 {
    if source.channels < 3 {
        return source.sample(image, x, y, 0, edge);
    }
    (0..3)
        .map(|channel| {
            transform.get(channel).copied().unwrap_or(GRAY[channel]) * source.sample(image, x, y, channel, edge)
        })
        .sum()
}

/// Writes a gray value to the color channels, leaving alpha full.
pub(super) fn put_gray(pixel: &mut [f32], value: f32) {
    for (channel, slot) in pixel.iter_mut().enumerate() {
        *slot = if channel == 3 { 1.0 } else { value };
    }
}

/// The change across and down around a pixel, by Sobel's weights.
fn slope_at(gray: impl Fn(isize, isize) -> f32, x: isize, y: isize) -> (f32, f32) {
    let across = gray(x + 1, y - 1) + 2.0 * gray(x + 1, y) + gray(x + 1, y + 1)
        - gray(x - 1, y - 1)
        - 2.0 * gray(x - 1, y)
        - gray(x - 1, y + 1);
    let down = gray(x - 1, y + 1) + 2.0 * gray(x, y + 1) + gray(x + 1, y + 1)
        - gray(x - 1, y - 1)
        - 2.0 * gray(x, y - 1)
        - gray(x + 1, y - 1);
    (across, down)
}

fn sobel_filter(kernel: Id) -> Filter {
    let transform = numbers(kernel, "transform");
    Box::new(move |sources, output, frame| {
        let (source, offset, edge) = (&sources[0], frame.offset[0], frame.edge[0]);
        let to_gray = !frame.source_monochrome && frame.destination_monochrome;
        output.fill(|image, x, y, pixel| {
            let (center_x, center_y) = (x as isize + offset[0], y as isize + offset[1]);
            if to_gray {
                let gray = |x, y| gray_at(source, image, x, y, edge, &transform);
                let (across, down) = slope_at(gray, center_x, center_y);
                put_gray(pixel, (across * across + down * down).sqrt());
            } else {
                for (channel, slot) in pixel.iter_mut().enumerate() {
                    let read = |x, y| source.sample(image, x, y, channel, edge);
                    let (across, down) = slope_at(read, center_x, center_y);
                    *slot = (across * across + down * down).sqrt();
                }
            }
        });
    })
}

/// Canny's edges: smooth, take slopes, keep the ridges, then join weak ones to strong ones.
pub(super) fn canny_edges(gray: &Picture, sigma: f32, low: f32, high: f32) -> Vec<bool> {
    let (width, height) = (gray.width, gray.height);
    let mut smooth = Picture::new(width, height, 1, 1);
    let weights = gaussian_weights(sigma);
    convolve_apart(gray, &mut smooth, [0, 0], Edge::Clamp, &weights, &weights);
    let slopes: Vec<(f32, f32)> = (0..width * height)
        .map(|index| {
            let read = |x, y| smooth.sample(0, x, y, 0, Edge::Clamp);
            slope_at(read, (index % width) as isize, (index / width) as isize)
        })
        .collect();
    let strength: Vec<f32> = slopes.iter().map(|&(x, y)| (x * x + y * y).sqrt()).collect();
    let at = |x: isize, y: isize| {
        let inside = x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height;
        if inside {
            strength[y as usize * width + x as usize]
        } else {
            0.0
        }
    };
    let ridges: Vec<f32> = (0..width * height)
        .map(|index| {
            let (x, y) = ((index % width) as isize, (index / width) as isize);
            let (across, down) = slopes[index];
            // The neighbors along the slope, in eighths of a turn.
            let angle = down.atan2(across);
            let eighth = (angle / std::f32::consts::FRAC_PI_4).round() as isize;
            let (step_x, step_y) = match eighth.rem_euclid(4) {
                0 => (1, 0),
                1 => (1, 1),
                2 => (0, 1),
                _ => (-1, 1),
            };
            let here = strength[index];
            let ridge = here >= at(x + step_x, y + step_y) && here >= at(x - step_x, y - step_y);
            if ridge {
                here
            } else {
                0.0
            }
        })
        .collect();
    let mut edges = vec![false; width * height];
    let mut open: Vec<usize> = (0..width * height).filter(|&index| ridges[index] > high).collect();
    open.iter().for_each(|&index| edges[index] = true);
    while let Some(index) = open.pop() {
        let (x, y) = (index % width, index / width);
        for down in y.saturating_sub(1)..(y + 2).min(height) {
            for across in x.saturating_sub(1)..(x + 2).min(width) {
                let next = down * width + across;
                if !edges[next] && ridges[next] > low {
                    edges[next] = true;
                    open.push(next);
                }
            }
        }
    }
    edges
}

/// The gray values of one image of a source, as far as `output` reaches.
pub(super) fn gray_picture(
    source: &Picture,
    image: usize,
    width: usize,
    height: usize,
    offset: [isize; 2],
    edge: Edge,
    transform: &[f32],
) -> Picture {
    let mut gray = Picture::new(width, height, 1, 1);
    gray.fill(|_, x, y, pixel| {
        let (x, y) = (x as isize + offset[0], y as isize + offset[1]);
        pixel[0] = gray_at(source, image, x, y, edge, transform);
    });
    gray
}

fn canny_filter(kernel: Id) -> Filter {
    let transform = numbers(kernel, "transform");
    let sigma = real(kernel, "sigma", std::f32::consts::SQRT_2);
    let low = real(kernel, "lowThreshold", 0.1);
    let high = real(kernel, "highThreshold", 0.2);
    Box::new(move |sources, output, frame| {
        let (width, height) = (output.width, output.height);
        for image in 0..output.images {
            let gray = gray_picture(
                &sources[0],
                image,
                width,
                height,
                frame.offset[0],
                frame.edge[0],
                &transform,
            );
            let edges = canny_edges(&gray, sigma, low, high);
            for (index, &edge) in edges.iter().enumerate() {
                for channel in 0..output.channels {
                    let value = if edge || channel == 3 { 1.0 } else { 0.0 };
                    output.set(image, index % width, index / width, channel, value);
                }
            }
        }
    })
}

/// Picks one number out of the window around each pixel.
fn pick(
    window: (usize, usize),
    values: Arc<Vec<f32>>,
    choose: impl Fn(&mut [f32]) -> f32 + Send + Sync + 'static,
    sign: f32,
) -> Filter {
    let (width, height) = window;
    Box::new(move |sources, output, frame| {
        let (source, offset, edge) = (&sources[0], frame.offset[0], frame.edge[0]);
        output.fill(|image, x, y, pixel| {
            let left = x as isize + offset[0] - width as isize / 2;
            let top = y as isize + offset[1] - height as isize / 2;
            let mut found = Vec::with_capacity(width * height);
            for (channel, value) in pixel.iter_mut().enumerate() {
                found.clear();
                for down in 0..height {
                    for across in 0..width {
                        let at_x = left + across as isize;
                        let at_y = top + down as isize;
                        let shape = values.get(down * width + across).copied().unwrap_or(0.0);
                        found.push(source.sample(image, at_x, at_y, channel, edge) + sign * shape);
                    }
                }
                *value = choose(&mut found);
            }
        });
    })
}

fn most(found: &mut [f32]) -> f32 {
    found.iter().copied().fold(f32::NEG_INFINITY, f32::max)
}

fn least(found: &mut [f32]) -> f32 {
    found.iter().copied().fold(f32::INFINITY, f32::min)
}

fn area_most(kernel: Id) -> Filter {
    pick(window_of(kernel), Arc::default(), most, 0.0)
}

fn area_least(kernel: Id) -> Filter {
    pick(window_of(kernel), Arc::default(), least, 0.0)
}

/// The greatest of the pixels less the shape's values.
fn dilate(kernel: Id) -> Filter {
    pick(window_of(kernel), numbers(kernel, "values"), most, -1.0)
}

/// The least of the pixels plus the shape's values.
fn erode(kernel: Id) -> Filter {
    pick(window_of(kernel), numbers(kernel, "values"), least, 1.0)
}

fn median_filter(kernel: Id) -> Filter {
    let diameter = whole(kernel, "kernelDiameter", LEAST_MEDIAN);
    let middle = |found: &mut [f32]| {
        let half = found.len() / 2;
        *found.select_nth_unstable_by(half, f32::total_cmp).1
    };
    pick((diameter, diameter), Arc::default(), middle, 0.0)
}
