//! Pure-Rust CPU computer-vision algorithms backing Vision requests: contours, horizon angle, translational and homographic image registration, feature prints, and saliency heat maps.
//!
//! Used by `super::handlers`. Uses `graphics::core_image::{barcodes, detector}` and
//! `graphics::geometry`. All input images are top-down 8-bit grayscale (`width * height`) or RGB.
//!
//! Main parts, in order: `GrayImage`, contour tracing, horizon detection, translational and
//! homographic registration, 64-float feature-print descriptors, and saliency heat maps.

pub(super) use super::contours::{detect_contours, ContourTree};
use crate::apple::graphics::geometry::{Rect, Transform};

const FEATURE_PRINT_BINS: usize = 64;
const SALIENCY_SIDE: usize = 68;

/// Top-down 8-bit grayscale image buffer used across Vision algorithms.
#[derive(Clone)]
pub(super) struct GrayImage {
    pub(super) pixels: Vec<u8>,
    pub(super) width: usize,
    pub(super) height: usize,
}

/// 3x3 column-major homography matrix (`simd_float3x3` layout with 16-byte columns).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(super) struct Float3x3 {
    pub(super) columns: [[f32; 4]; 3],
}

impl Default for Float3x3 {
    fn default() -> Self {
        Self {
            columns: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
        }
    }
}

/// The angle (radians) that levels the dominant horizon, from gradient orientations.
///
/// As Apple answers: eighths of a degree, and nothing for a level picture or one tilted ten degrees
/// or so.
///
/// A slanted edge is a staircase of level and stepped runs, so no one pixel says its slope. The
/// gradients of all of them add up to one that stands square to the edge, however it was smoothed.
pub(super) fn detect_horizon_angle(image: &GrayImage) -> Option<(f64, f32)> {
    if image.width < 8 || image.height < 8 {
        return None;
    }
    // Half-degree directions, from -90 (bin 0) to 90: how strong, and the gradients added up.
    const BINS: usize = 360;
    // Apple found tilts of 5 degrees and none of 10; where it stops between them is not known.
    const STEEPEST_DEGREES: f64 = 9.5;
    let mut weights = [0.0f64; BINS];
    let mut sums = [(0.0f64, 0.0f64); BINS];
    let mut horizontal_energy = 0.0f64;
    let mut vertical_energy = 0.0f64;
    let width = image.width;
    let height = image.height;
    for row in 1..height - 1 {
        for column in 1..width - 1 {
            let at = |sample_column: usize, sample_row: usize| image.pixels[sample_row * width + sample_column] as f64;
            let grad_x = -at(column - 1, row - 1) + at(column + 1, row - 1) - 2.0 * at(column - 1, row)
                + 2.0 * at(column + 1, row)
                - at(column - 1, row + 1)
                + at(column + 1, row + 1);
            let grad_y = -at(column - 1, row - 1) - 2.0 * at(column, row - 1) - at(column + 1, row - 1)
                + at(column - 1, row + 1)
                + 2.0 * at(column, row + 1)
                + at(column + 1, row + 1);
            let magnitude = grad_x.hypot(grad_y);
            if magnitude < 30.0 {
                continue;
            }
            if grad_y.abs() > grad_x.abs() {
                horizontal_energy += magnitude;
            } else {
                vertical_energy += magnitude;
            }
            // An edge dark above and one dark below lie the same way: point both downwards.
            let (signed_x, signed_y) = if grad_y < 0.0 || (grad_y == 0.0 && grad_x < 0.0) {
                (-grad_x, -grad_y)
            } else {
                (grad_x, grad_y)
            };
            let angle_deg = (-signed_x).atan2(signed_y).to_degrees();
            let bin = (((angle_deg + 90.0) * 2.0).floor() as usize).min(BINS - 1);
            weights[bin] += magnitude;
            sums[bin] = (sums[bin].0 + signed_x, sums[bin].1 + signed_y);
        }
    }
    if horizontal_energy < 1.0 || horizontal_energy < vertical_energy * 2.0 {
        return None;
    }
    // The strongest two degrees of the level half, then everything within fifty degrees of them.
    let around = |middle: usize, reach: isize| {
        (-reach..=reach).map(move |step| (middle as isize + step).rem_euclid(BINS as isize) as usize)
    };
    let strength = |middle: usize| around(middle, 4).map(|bin| weights[bin]).sum::<f64>();
    let peak = (BINS / 4..BINS * 3 / 4).max_by(|&left, &right| strength(left).total_cmp(&strength(right)))?;
    let (mut sum_x, mut sum_y) = (0.0f64, 0.0f64);
    for bin in around(peak, 100) {
        // Past the upright, a direction comes round again pointing the other way.
        let way = if bin.abs_diff(peak) > BINS / 2 { -1.0 } else { 1.0 };
        sum_x += sums[bin].0 * way;
        sum_y += sums[bin].1 * way;
    }
    let degrees = (-sum_x).atan2(sum_y).to_degrees();
    if !(0.0625..=STEEPEST_DEGREES).contains(&degrees.abs()) {
        return None;
    }
    // Apple mostly answers the eighth of a degree just above the true angle, and is always sure.
    Some((((degrees * 8.0).ceil() / 8.0).to_radians(), 1.0))
}

/// Estimates `(dx, dy)` translation aligning `floating` onto `reference` by coarse-to-fine SAD search:
/// a wide search on a 64-pixel copy, then narrow ones on copies twice as large, up to full size.
pub(super) fn register_translation(reference: &GrayImage, floating: &GrayImage) -> Transform {
    let (full_width, full_height) = (reference.width.max(1), reference.height.max(1));
    let mut side = 64usize;
    let (mut width, mut height) = (side.min(full_width), side.min(full_height));
    let mut reach = 20isize;
    let (mut best_dx, mut best_dy) = (0isize, 0isize);
    loop {
        let fixed = shrink(reference, width, height);
        let moving = shrink(floating, width, height);
        (best_dx, best_dy) = best_shift(&fixed, &moving, (width, height), (best_dx, best_dy), reach);
        if width == full_width && height == full_height {
            break;
        }
        side = side.saturating_mul(2);
        let (next_width, next_height) = (side.min(full_width), side.min(full_height));
        best_dx = (best_dx as f64 * next_width as f64 / width as f64).round() as isize;
        best_dy = (best_dy as f64 * next_height as f64 / height as f64).round() as isize;
        (width, height, reach) = (next_width, next_height, 3);
    }
    Transform {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: -best_dx as f64,
        ty: best_dy as f64,
    }
}

// The shift within `reach` of `around` whose overlapping pixels differ least.
fn best_shift(
    fixed: &[u8],
    moving: &[u8],
    (width, height): (usize, usize),
    around: (isize, isize),
    reach: isize,
) -> (isize, isize) {
    // Large copies are compared at evenly spaced pixels, about 16,000 of them.
    let step = ((width * height) as f64 / 16_384.0).sqrt().ceil().max(1.0) as usize;
    let mut best = around;
    let mut best_score = f64::MAX;
    for dy in around.1 - reach..=around.1 + reach {
        for dx in around.0 - reach..=around.0 + reach {
            let mut sum_error = 0u64;
            let mut samples = 0usize;
            for y in (0..height).step_by(step) {
                let sy = y as isize + dy;
                if sy < 0 || sy >= height as isize {
                    continue;
                }
                for x in (0..width).step_by(step) {
                    let sx = x as isize + dx;
                    if sx < 0 || sx >= width as isize {
                        continue;
                    }
                    sum_error += u64::from(fixed[y * width + x].abs_diff(moving[sy as usize * width + sx as usize]));
                    samples += 1;
                }
            }
            if samples > 100 {
                let mean = sum_error as f64 / samples as f64;
                // Where several shifts fit alike, as between plain pictures, the smallest one.
                let size = |(x, y): (isize, isize)| x * x + y * y;
                if mean
                    .total_cmp(&best_score)
                    .then(size((dx, dy)).cmp(&size(best)))
                    .is_lt()
                {
                    best_score = mean;
                    best = (dx, dy);
                }
            }
        }
    }
    best
}

// Area averaging: every source pixel counts, so thin shapes survive the shrinking.
fn shrink(image: &GrayImage, target_w: usize, target_h: usize) -> Vec<u8> {
    if image.width == target_w && image.height == target_h {
        return image.pixels.clone();
    }
    if image.width < target_w || image.height < target_h {
        return downsample(image, target_w, target_h);
    }
    let mut output = vec![0u8; target_w * target_h];
    for y in 0..target_h {
        let rows = y * image.height / target_h..(y + 1) * image.height / target_h;
        for x in 0..target_w {
            let columns = x * image.width / target_w..(x + 1) * image.width / target_w;
            let mut sum = 0u64;
            for row in rows.clone() {
                let line = &image.pixels[row * image.width..][columns.clone()];
                sum += line.iter().map(|&byte| u64::from(byte)).sum::<u64>();
            }
            let count = (rows.len() * columns.len()).max(1) as u64;
            output[y * target_w + x] = ((sum + count / 2) / count) as u8;
        }
    }
    output
}

/// Builds a normalized 64-float visual feature print combining 4x4 spatial intensity, variance,
/// and 8-bin gradient orientation histograms.
pub(super) fn compute_feature_print(image: &GrayImage) -> Vec<f32> {
    let mut features = vec![0.0f32; FEATURE_PRINT_BINS];
    if image.width < 4 || image.height < 4 {
        return features;
    }
    let small = downsample(image, 32, 32);
    // 16 spatial block means + 16 spatial block standard deviations = 32 floats
    for block_y in 0..4 {
        for block_x in 0..4 {
            let mut sum = 0.0f64;
            let mut sum_sq = 0.0f64;
            for local_y in 0..8 {
                for local_x in 0..8 {
                    let value = small[(block_y * 8 + local_y) * 32 + (block_x * 8 + local_x)] as f64 / 255.0;
                    sum += value;
                    sum_sq += value * value;
                }
            }
            let mean = sum / 64.0;
            let variance = (sum_sq / 64.0 - mean * mean).max(0.0).sqrt();
            let slot = block_y * 4 + block_x;
            features[slot] = mean as f32;
            features[16 + slot] = variance as f32;
        }
    }
    // 4 quadrants x 8 gradient orientation bins = 32 floats
    for y in 1..31 {
        for x in 1..31 {
            let gx = small[y * 32 + x + 1] as f64 - small[y * 32 + x - 1] as f64;
            let gy = small[(y + 1) * 32 + x] as f64 - small[(y - 1) * 32 + x] as f64;
            let mag = gx.hypot(gy) / 255.0;
            let angle = (gy.atan2(gx) + std::f64::consts::PI) / (2.0 * std::f64::consts::PI);
            let bin = ((angle * 8.0).floor() as usize).min(7);
            let quadrant = (y / 16) * 2 + (x / 16);
            features[32 + quadrant * 8 + bin] += mag as f32;
        }
    }
    let norm = features.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm > 1.0e-6 {
        for value in &mut features {
            *value /= norm;
        }
    }
    features
}

/// Computes an attention or objectness saliency heat map (`SALIENCY_SIDE x SALIENCY_SIDE` floats in 0..1)
/// and salient normalized bounding boxes.
pub(super) fn compute_saliency(image: &GrayImage, objectness: bool) -> (Vec<f32>, usize, usize, Vec<Rect>) {
    let side = SALIENCY_SIDE;
    let small = downsample(image, side, side);
    let mean = small.iter().map(|&byte| byte as f32).sum::<f32>() / (side * side) as f32;
    let mut map = vec![0.0f32; side * side];
    let mut peak = 1.0e-6f32;
    for y in 0..side {
        for x in 0..side {
            let value = small[y * side + x] as f32;
            let contrast = (value - mean).abs() / 255.0;
            let gx = if x + 1 < side && x > 0 {
                (small[y * side + x + 1] as f32 - small[y * side + x - 1] as f32).abs() / 255.0
            } else {
                0.0
            };
            let gy = if y + 1 < side && y > 0 {
                (small[(y + 1) * side + x] as f32 - small[(y - 1) * side + x] as f32).abs() / 255.0
            } else {
                0.0
            };
            let dx = (x as f32 / side as f32) - 0.5;
            let dy = (y as f32 / side as f32) - 0.5;
            let center_bias = (-4.0 * (dx * dx + dy * dy)).exp();
            let score = if objectness {
                (0.55 * (gx + gy) + 0.45 * contrast) * (0.4 + 0.6 * center_bias)
            } else {
                (0.35 * (gx + gy) + 0.65 * contrast) * (0.25 + 0.75 * center_bias)
            };
            map[y * side + x] = score;
            peak = peak.max(score);
        }
    }
    let mut min_x = side;
    let mut max_x = 0usize;
    let mut min_y = side;
    let mut max_y = 0usize;
    for y in 0..side {
        for x in 0..side {
            let normalized = (map[y * side + x] / peak).clamp(0.0, 1.0);
            map[y * side + x] = normalized;
            if normalized >= 0.45 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }
    let mut boxes = Vec::new();
    if max_x > min_x && max_y > min_y {
        let box_x = min_x as f64 / side as f64;
        let box_y = 1.0 - (max_y + 1) as f64 / side as f64;
        let box_w = (max_x - min_x + 1) as f64 / side as f64;
        let box_h = (max_y - min_y + 1) as f64 / side as f64;
        boxes.push(Rect::new(box_x, box_y, box_w, box_h));
    }
    (map, side, side, boxes)
}

pub(super) fn downsample(image: &GrayImage, target_w: usize, target_h: usize) -> Vec<u8> {
    let mut output = vec![0u8; target_w * target_h];
    if image.width == 0 || image.height == 0 {
        return output;
    }
    for y in 0..target_h {
        let source_y = (y * image.height / target_h).min(image.height - 1);
        for x in 0..target_w {
            let source_x = (x * image.width / target_w).min(image.width - 1);
            output[y * target_w + x] = image.pixels[source_y * image.width + source_x];
        }
    }
    output
}
