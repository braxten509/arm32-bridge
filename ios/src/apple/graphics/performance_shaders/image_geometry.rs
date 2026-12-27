//! The `MPSImage` kernels that move pixels: scaling, transposing, pyramids and the guided filter.
//!
//! Used by `super::register`. Uses `super::{image_filters, kernel, picture, states}`.
//!
//! A scale transform maps a source place to `place * scale + translate` in the destination; without one,
//! the whole source fills the whole destination.
//!
//! Main parts, in order: the classes, scaling, transposing, pyramids over a texture's mip levels, and
//! the guided filter.

use super::image_filters::convolve_apart;
use super::kernel::{
    also_carry, keep_numbers, kernel_class, numbers, real, set_maker, set_reach, set_real, start, whole, Filter, Frame,
};
use super::picture::{Edge, Picture, Surface};
use super::states;
use crate::apple::shared::described::Kind::{Single, Whole};
use crate::apple::shared::object::methods;
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Lobes of the Lanczos filter on each side.
const LANCZOS_LOBES: f32 = 3.0;
/// `MPSImageEdgeModeClamp`, which the scaling kernels start with.
const CLAMP: u64 = 1;
const PYRAMID_WEIGHTS: [f32; 5] = [0.0625, 0.25, 0.375, 0.25, 0.0625];

/// `MPSScaleTransform`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct ScaleTransform {
    scale: [f64; 2],
    translate: [f64; 2],
}

/// Held in its own box so the pointer `scaleTransform` hands out stays good.
static TRANSFORMS: PerObject<Option<Box<ScaleTransform>>> = PerObject::new();

pub(super) fn register() {
    let unary = "MPSUnaryImageKernel";
    let scale = kernel_class("MPSImageScale", unary, &[]);
    methods(
        scale,
        &[
            ("initWithDevice:", init_scale as usize),
            ("scaleTransform", transform as usize),
            ("setScaleTransform:", set_transform as usize),
        ],
    );
    set_maker(scale, bilinear_filter);
    set_maker(
        kernel_class("MPSImageBilinearScale", "MPSImageScale", &[]),
        bilinear_filter,
    );
    set_maker(
        kernel_class("MPSImageLanczosScale", "MPSImageScale", &[]),
        lanczos_filter,
    );

    let transpose = kernel_class("MPSImageTranspose", unary, &[]);
    set_maker(transpose, transpose_filter);

    let pyramid = kernel_class("MPSImagePyramid", unary, &[]);
    methods(
        pyramid,
        &[
            ("initWithDevice:", init_pyramid as usize),
            ("initWithDevice:centerWeight:", init_pyramid_center as usize),
            (
                "initWithDevice:kernelWidth:kernelHeight:weights:",
                init_pyramid_weights as usize,
            ),
            (
                "encodeToCommandBuffer:sourceTexture:destinationTexture:",
                pyramid_textures as usize,
            ),
            (
                "encodeToCommandBuffer:inPlaceTexture:fallbackCopyAllocator:",
                pyramid_in_place as usize,
            ),
        ],
    );
    kernel_class("MPSImageGaussianPyramid", "MPSImagePyramid", &[]);
    let laplacian = kernel_class(
        "MPSImageLaplacianPyramid",
        "MPSImagePyramid",
        &[("laplacianBias", Single(0.0)), ("laplacianScale", Single(1.0))],
    );
    methods(
        laplacian,
        &[(
            "encodeToCommandBuffer:sourceTexture:destinationTexture:",
            laplacian_textures as usize,
        )],
    );
    kernel_class("MPSImageLaplacianPyramidSubtract", "MPSImageLaplacianPyramid", &[]);
    let add = kernel_class("MPSImageLaplacianPyramidAdd", "MPSImageLaplacianPyramid", &[]);
    methods(
        add,
        &[(
            "encodeToCommandBuffer:sourceTexture:destinationTexture:",
            add_textures as usize,
        )],
    );

    let guided = kernel_class(
        "MPSImageGuidedFilter",
        "MPSKernel",
        &[
            ("kernelDiameter", Whole(3)),
            ("epsilon", Single(1e-4)),
            ("reconstructScale", Single(1.0)),
            ("reconstructOffset", Single(0.0)),
        ],
    );
    methods(
        guided,
        &[
            ("initWithDevice:kernelDiameter:", init_guided as usize),
            (
                "encodeRegressionToCommandBuffer:sourceTexture:guidanceTexture:weightsTexture:destinationCoefficientsTexture:",
                guided_regression as usize,
            ),
            (
                "encodeReconstructionToCommandBuffer:guidanceTexture:coefficientsTexture:destinationTexture:",
                guided_reconstruction as usize,
            ),
            (
                "encodeRegressionToCommandBuffer:sourceTextureArray:guidanceTextureArray:weightsTextureArray:destinationCoefficientsTextureArray:",
                guided_regression as usize,
            ),
        ],
    );
    also_carry(|from, to| TRANSFORMS.carry(from, to));
    runtime::on_object_finished(|object| {
        TRANSFORMS.forget(object);
    });
}

extern "C" fn init_scale(this: Id, _: Sel, device: Id) -> Id {
    start(this, device);
    property_set(this, "edgeMode", CLAMP);
    set_reach(this, LANCZOS_LOBES as usize, LANCZOS_LOBES as usize);
    this
}

extern "C" fn transform(this: Id, _: Sel) -> *const ScaleTransform {
    TRANSFORMS
        .read(this, |kept| kept.as_deref().map(std::ptr::from_ref))
        .flatten()
        .unwrap_or(std::ptr::null())
}

extern "C" fn set_transform(this: Id, _: Sel, transform: *const ScaleTransform) {
    // SAFETY: the game's transform, or nil.
    let copied = (!transform.is_null()).then(|| Box::new(unsafe { *transform }));
    TRANSFORMS.set(this, copied);
}

/// How destination places map back to the source: `source = place * step + first`.
fn mapping(kept: Option<ScaleTransform>, source: &Picture, frame: &Frame) -> ([f32; 2], [f32; 2]) {
    let sizes = [source.width, source.height];
    let mut step = [1.0; 2];
    let mut first = [0.0; 2];
    for axis in 0..2 {
        let (scale, translate) = match kept {
            Some(transform) => (transform.scale[axis] as f32, transform.translate[axis] as f32),
            None => (frame.destination[axis] as f32 / sizes[axis].max(1) as f32, 0.0),
        };
        step[axis] = if scale.abs() > f32::EPSILON { 1.0 / scale } else { 1.0 };
        first[axis] = (frame.corner[axis] as f32 + 0.5 - translate) * step[axis] - 0.5 + frame.offset[0][axis] as f32;
    }
    (step, first)
}

fn kept_transform(kernel: Id) -> Option<ScaleTransform> {
    TRANSFORMS.read(kernel, |kept| kept.as_deref().copied()).flatten()
}

fn bilinear_filter(kernel: Id) -> Filter {
    let kept = kept_transform(kernel);
    Box::new(move |sources, output, frame| {
        let source = &sources[0];
        let (step, first) = mapping(kept, source, frame);
        output.fill(|image, x, y, pixel| {
            let at_x = first[0] + x as f32 * step[0];
            let at_y = first[1] + y as f32 * step[1];
            for (channel, value) in pixel.iter_mut().enumerate() {
                *value = source.between(image, at_x, at_y, channel, frame.edge[0]);
            }
        });
    })
}

fn sinc(value: f32) -> f32 {
    if value.abs() < 1e-5 {
        return 1.0;
    }
    let turned = std::f32::consts::PI * value;
    turned.sin() / turned
}

/// The source pixels and their weights for one place along an axis; a shrinking scale widens them.
fn lanczos_taps(center: f32, step: f32) -> (isize, Vec<f32>) {
    let stretch = step.abs().max(1.0);
    let reach = LANCZOS_LOBES * stretch;
    let first = (center - reach).ceil() as isize;
    let last = (center + reach).floor() as isize;
    let mut weights: Vec<f32> = (first..=last)
        .map(|at| {
            let apart = (at as f32 - center) / stretch;
            sinc(apart) * sinc(apart / LANCZOS_LOBES)
        })
        .collect();
    let total: f32 = weights.iter().sum();
    if total.abs() > f32::EPSILON {
        weights.iter_mut().for_each(|weight| *weight /= total);
    }
    (first, weights)
}

fn lanczos_filter(kernel: Id) -> Filter {
    let kept = kept_transform(kernel);
    Box::new(move |sources, output, frame| {
        let source = &sources[0];
        let edge = frame.edge[0];
        let (step, first) = mapping(kept, source, frame);
        let columns: Vec<_> = (0..output.width)
            .map(|x| lanczos_taps(first[0] + x as f32 * step[0], step[0]))
            .collect();
        let rows: Vec<_> = (0..output.height)
            .map(|y| lanczos_taps(first[1] + y as f32 * step[1], step[1]))
            .collect();
        output.fill(|image, x, y, pixel| {
            let (left, across) = &columns[x];
            let (top, down) = &rows[y];
            for (channel, value) in pixel.iter_mut().enumerate() {
                let mut sum = 0.0;
                for (row, vertical) in down.iter().enumerate() {
                    for (column, horizontal) in across.iter().enumerate() {
                        let found = source.sample(image, left + column as isize, top + row as isize, channel, edge);
                        sum += found * vertical * horizontal;
                    }
                }
                *value = sum;
            }
        });
    })
}

fn transpose_filter(_kernel: Id) -> Filter {
    Box::new(|sources, output, frame| {
        let (source, offset, edge) = (&sources[0], frame.offset[0], frame.edge[0]);
        output.fill(|image, x, y, pixel| {
            for (channel, value) in pixel.iter_mut().enumerate() {
                *value = source.sample(image, y as isize + offset[0], x as isize + offset[1], channel, edge);
            }
        });
    })
}

extern "C" fn init_pyramid(this: Id, selector: Sel, device: Id) -> Id {
    init_pyramid_center(this, selector, device, PYRAMID_WEIGHTS[2])
}

/// Burt's five weights with this one in the middle.
extern "C" fn init_pyramid_center(this: Id, _: Sel, device: Id, center: f32) -> Id {
    start(this, device);
    set_reach(this, 2, 2);
    let outer = 0.25 - center / 2.0;
    keep_numbers(this, "weights", vec![outer, 0.25, center, 0.25, outer]);
    this
}

extern "C" fn init_pyramid_weights(
    this: Id,
    _: Sel,
    device: Id,
    width: usize,
    height: usize,
    weights: *const f32,
) -> Id {
    start(this, device);
    set_reach(this, width / 2, height / 2);
    let all = super::kernel::floats_at(weights, width * height);
    keep_numbers(this, "square", all);
    property_set(this, "kernelWidth", width as u64);
    property_set(this, "kernelHeight", height as u64);
    this
}

/// The level `level` of a texture, or `None` past its last.
fn level_surface(texture: Id, level: usize) -> Option<Surface> {
    let mut surface = Surface::of_texture(texture)?;
    if level >= runtime::send(texture, "mipmapLevelCount", &[]).max(1) {
        return None;
    }
    surface.level = level;
    surface.width = (surface.width >> level).max(1);
    surface.height = (surface.height >> level).max(1);
    Some(surface)
}

/// The pyramid's weights as a square window: its own, or its row times itself.
#[derive(Clone)]
struct Weights {
    width: usize,
    height: usize,
    values: Vec<f32>,
}

fn weights_of(kernel: Id) -> Weights {
    let square = numbers(kernel, "square");
    if !square.is_empty() {
        return Weights {
            width: whole(kernel, "kernelWidth", 1),
            height: whole(kernel, "kernelHeight", 1),
            values: square.to_vec(),
        };
    }
    let kept = numbers(kernel, "weights");
    let row: &[f32] = if kept.is_empty() { &PYRAMID_WEIGHTS } else { &kept };
    Weights {
        width: row.len(),
        height: row.len(),
        values: row
            .iter()
            .flat_map(|&down| row.iter().map(move |&across| down * across))
            .collect(),
    }
}

/// The next smaller level: smoothed, then every other pixel.
fn shrink(source: &Picture, width: usize, height: usize, weights: &Weights) -> Picture {
    let mut smaller = Picture::new(width, height, source.channels, 1);
    let (left, top) = (weights.width as isize / 2, weights.height as isize / 2);
    smaller.fill(|_, x, y, pixel| {
        for (channel, value) in pixel.iter_mut().enumerate() {
            let mut sum = 0.0;
            for (index, weight) in weights.values.iter().enumerate() {
                let at_x = 2 * x as isize - left + (index % weights.width) as isize;
                let at_y = 2 * y as isize - top + (index / weights.width) as isize;
                sum += weight * source.sample(0, at_x, at_y, channel, Edge::Clamp);
            }
            *value = sum;
        }
    });
    smaller
}

/// The level above brought to twice its size: zeros between its pixels, then four times the smoothing.
fn expand(source: &Picture, width: usize, height: usize, weights: &Weights) -> Picture {
    let mut larger = Picture::new(width, height, source.channels, 1);
    let (left, top) = (weights.width as isize / 2, weights.height as isize / 2);
    larger.fill(|_, x, y, pixel| {
        for (channel, value) in pixel.iter_mut().enumerate() {
            let mut sum = 0.0;
            for (index, weight) in weights.values.iter().enumerate() {
                let at_x = x as isize - left + (index % weights.width) as isize;
                let at_y = y as isize - top + (index / weights.width) as isize;
                if at_x.rem_euclid(2) == 0 && at_y.rem_euclid(2) == 0 {
                    sum += weight * source.sample(0, at_x / 2, at_y / 2, channel, Edge::Clamp);
                }
            }
            *value = 4.0 * sum;
        }
    });
    larger
}

fn build_pyramid(command_buffer: Id, source: Id, destination: Id, weights: Weights) {
    states::record(command_buffer, &[], &[], &[source, destination], move || {
        let Some(base) = level_surface(source, 0) else {
            return;
        };
        let mut picture = base.read();
        if source != destination {
            if let Some(first) = level_surface(destination, 0) {
                first.write(&picture, 0, 0);
            }
        }
        for level in 1.. {
            let Some(surface) = level_surface(destination, level) else {
                break;
            };
            picture = shrink(&picture, surface.width, surface.height, &weights);
            surface.write(&picture, 0, 0);
        }
    });
}

extern "C" fn pyramid_textures(this: Id, _: Sel, command_buffer: Id, source: Id, destination: Id) {
    build_pyramid(command_buffer, source, destination, weights_of(this));
}

extern "C" fn pyramid_in_place(this: Id, _: Sel, command_buffer: Id, texture: *mut Id, _allocator: usize) -> bool {
    if texture.is_null() {
        return false;
    }
    // SAFETY: the caller passes where its texture is.
    let texture = unsafe { *texture };
    build_pyramid(command_buffer, texture, texture, weights_of(this));
    true
}

/// Each level less its smaller neighbor brought to its size.
extern "C" fn laplacian_textures(this: Id, _: Sel, command_buffer: Id, source: Id, destination: Id) {
    let weights = weights_of(this);
    let bias = real(this, "laplacianBias", 0.0);
    let scale = real(this, "laplacianScale", 1.0);
    states::record(command_buffer, &[], &[], &[source, destination], move || {
        for level in 0.. {
            let (Some(fine), Some(target)) = (level_surface(source, level), level_surface(destination, level)) else {
                break;
            };
            let mut picture = fine.read();
            if let Some(coarse) = level_surface(source, level + 1) {
                let larger = expand(&coarse.read(), picture.width, picture.height, &weights);
                for (value, smooth) in picture.values.iter_mut().zip(&larger.values) {
                    *value = (*value - smooth) * scale + bias;
                }
            }
            target.write(&picture, 0, 0);
        }
    });
}

/// From the smallest level down: each level plus the finished smaller one brought to its size.
extern "C" fn add_textures(this: Id, _: Sel, command_buffer: Id, source: Id, destination: Id) {
    let weights = weights_of(this);
    let bias = real(this, "laplacianBias", 0.0);
    let scale = real(this, "laplacianScale", 1.0);
    states::record(command_buffer, &[], &[], &[source, destination], move || {
        let levels = (0..)
            .take_while(|&level| level_surface(destination, level).is_some())
            .count();
        for level in (0..levels.saturating_sub(1)).rev() {
            let (Some(detail), Some(target), Some(below)) = (
                level_surface(source, level),
                level_surface(destination, level),
                level_surface(destination, level + 1),
            ) else {
                continue;
            };
            let mut picture = detail.read();
            let larger = expand(&below.read(), picture.width, picture.height, &weights);
            for (value, smooth) in picture.values.iter_mut().zip(&larger.values) {
                *value = *value * scale + bias + smooth;
            }
            target.write(&picture, 0, 0);
        }
    });
}

extern "C" fn init_guided(this: Id, _: Sel, device: Id, diameter: usize) -> Id {
    start(this, device);
    property_set(this, "kernelDiameter", (diameter | 1) as u64);
    set_reach(this, diameter / 2, diameter / 2);
    set_real(this, "epsilon", 1e-4);
    this
}

/// The mean of each channel over a square window.
fn window_mean(values: &Picture, diameter: usize) -> Picture {
    let weights = vec![1.0 / diameter as f32; diameter];
    let mut mean = Picture::new(values.width, values.height, values.channels, 1);
    convolve_apart(values, &mut mean, [0, 0], Edge::Clamp, &weights, &weights);
    mean
}

/// Solves three equations in three unknowns; zeros when they do not decide them.
fn solve_three(matrix: [[f32; 3]; 3], values: [f32; 3]) -> [f32; 3] {
    let determinant = |matrix: &[[f32; 3]; 3]| {
        matrix[0][0] * (matrix[1][1] * matrix[2][2] - matrix[1][2] * matrix[2][1])
            - matrix[0][1] * (matrix[1][0] * matrix[2][2] - matrix[1][2] * matrix[2][0])
            + matrix[0][2] * (matrix[1][0] * matrix[2][1] - matrix[1][1] * matrix[2][0])
    };
    let whole = determinant(&matrix);
    if whole.abs() < 1e-12 {
        return [0.0; 3];
    }
    let mut solved = [0.0; 3];
    for (column, answer) in solved.iter_mut().enumerate() {
        let mut replaced = matrix;
        for row in 0..3 {
            replaced[row][column] = values[row];
        }
        *answer = determinant(&replaced) / whole;
    }
    solved
}

/// Fits `source = a · guidance + b` in each window and smooths `a` and `b`.
fn regression(source: &Picture, guide: &Picture, weights: Option<&Picture>, diameter: usize, epsilon: f32) -> Picture {
    let (width, height) = (guide.width, guide.height);
    // Weight, guidance (3), source, guidance products (6), guidance times source (3).
    let mut sums = Picture::new(width, height, 14, 1);
    sums.fill(|_, x, y, pixel| {
        let at = |picture: &Picture, channel| {
            let x = x * picture.width / width;
            let y = y * picture.height / height;
            picture.sample(0, x as isize, y as isize, channel, Edge::Clamp)
        };
        let weight = weights.map_or(1.0, |weights| at(weights, 0));
        let color = [at(guide, 0), at(guide, 1), at(guide, 2)];
        let value = at(source, 0);
        pixel[0] = weight;
        for channel in 0..3 {
            pixel[1 + channel] = weight * color[channel];
            pixel[11 + channel] = weight * color[channel] * value;
        }
        pixel[4] = weight * value;
        let pairs = [(0, 0), (0, 1), (0, 2), (1, 1), (1, 2), (2, 2)];
        for (slot, (first, second)) in pairs.into_iter().enumerate() {
            pixel[5 + slot] = weight * color[first] * color[second];
        }
    });
    let means = window_mean(&sums, diameter);
    let mut fitted = Picture::new(width, height, 4, 1);
    fitted.fill(|_, x, y, pixel| {
        let found = means.pixel(0, x, y);
        let weight = found[0].max(1e-12);
        let color = [found[1] / weight, found[2] / weight, found[3] / weight];
        let value = found[4] / weight;
        let product = |slot: usize, first: usize, second: usize| found[slot] / weight - color[first] * color[second];
        let [rr, rg, rb] = [product(5, 0, 0), product(6, 0, 1), product(7, 0, 2)];
        let [gg, gb, bb] = [product(8, 1, 1), product(9, 1, 2), product(10, 2, 2)];
        let matrix = [[rr + epsilon, rg, rb], [rg, gg + epsilon, gb], [rb, gb, bb + epsilon]];
        let mixed = [0, 1, 2].map(|channel| found[11 + channel] / weight - color[channel] * value);
        let slope = solve_three(matrix, mixed);
        pixel[..3].copy_from_slice(&slope);
        pixel[3] = value - (slope[0] * color[0] + slope[1] * color[1] + slope[2] * color[2]);
    });
    window_mean(&fitted, diameter)
}

#[allow(clippy::too_many_arguments)]
extern "C" fn guided_regression(
    this: Id,
    _: Sel,
    command_buffer: Id,
    source: Id,
    guide: Id,
    weights: Id,
    destination: Id,
) {
    let diameter = whole(this, "kernelDiameter", 3);
    let epsilon = real(this, "epsilon", 1e-4);
    let held = [source, guide, weights, destination];
    states::record(command_buffer, &[], &[], &held, move || {
        let (Some(source), Some(guide), Some(target)) = (
            Surface::of_texture(source),
            Surface::of_texture(guide),
            Surface::of_texture(destination),
        ) else {
            return;
        };
        let weights = Surface::of_texture(weights).map(|surface| surface.read());
        let fitted = regression(&source.read(), &guide.read(), weights.as_ref(), diameter, epsilon);
        let mut output = Picture::new(target.width, target.height, 4, 1);
        output.fill(|_, x, y, pixel| {
            let at_x = (x as f32 + 0.5) * fitted.width as f32 / target.width as f32 - 0.5;
            let at_y = (y as f32 + 0.5) * fitted.height as f32 / target.height as f32 - 0.5;
            for (channel, value) in pixel.iter_mut().enumerate() {
                *value = fitted.between(0, at_x, at_y, channel, Edge::Clamp);
            }
        });
        target.write(&output, 0, 0);
    });
}

extern "C" fn guided_reconstruction(
    this: Id,
    _: Sel,
    command_buffer: Id,
    guide: Id,
    coefficients: Id,
    destination: Id,
) {
    let scale = real(this, "reconstructScale", 1.0);
    let shift = real(this, "reconstructOffset", 0.0);
    let held = [guide, coefficients, destination];
    states::record(command_buffer, &[], &[], &held, move || {
        let (Some(guide), Some(coefficients), Some(target)) = (
            Surface::of_texture(guide),
            Surface::of_texture(coefficients),
            Surface::of_texture(destination),
        ) else {
            return;
        };
        let (guide, fitted) = (guide.read(), coefficients.read());
        let mut output = Picture::new(target.width, target.height, 4, 1);
        output.fill(|_, x, y, pixel| {
            let at_x = (x as f32 + 0.5) * fitted.width as f32 / target.width as f32 - 0.5;
            let at_y = (y as f32 + 0.5) * fitted.height as f32 / target.height as f32 - 0.5;
            let found = [0, 1, 2, 3].map(|channel| fitted.between(0, at_x, at_y, channel, Edge::Clamp));
            let color = |channel| guide.sample(0, x as isize, y as isize, channel, Edge::Clamp);
            let value = found[0] * color(0) + found[1] * color(1) + found[2] * color(2) + found[3];
            pixel.fill(value * scale + shift);
        });
        target.write(&output, 0, 0);
    });
}
