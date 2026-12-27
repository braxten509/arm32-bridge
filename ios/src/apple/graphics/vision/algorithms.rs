//! Pure-Rust CPU computer-vision algorithms backing Vision requests: contours, horizon angle, translational and homographic image registration, feature prints, and saliency heat maps.
//!
//! Used by `super::handlers`. Uses `graphics::core_image::{barcodes, detector}` and
//! `graphics::geometry`. All input images are top-down 8-bit grayscale (`width * height`) or RGB.
//!
//! Main parts, in order: `GrayImage`, contour tracing, horizon detection, translational and
//! homographic registration, 64-float feature-print descriptors, and saliency heat maps.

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

/// Extracts closed boundary contours from a grayscale image in Vision normalized coordinates (0..1, y-up).
pub(super) fn detect_contours(image: &GrayImage, dark_on_light: bool, pivot: f32) -> Vec<Vec<[f32; 2]>> {
    if image.width < 4 || image.height < 4 {
        return Vec::new();
    }
    let threshold = (pivot.clamp(0.05, 0.95) * 255.0) as u8;
    let width = image.width;
    let height = image.height;
    let binary: Vec<bool> = image
        .pixels
        .iter()
        .map(|&value| {
            if dark_on_light {
                value < threshold
            } else {
                value >= threshold
            }
        })
        .collect();
    let mut visited = vec![false; width * height];
    let mut contours = Vec::new();
    for start_y in 1..height - 1 {
        for start_x in 1..width - 1 {
            let index = start_y * width + start_x;
            if !binary[index] || visited[index] {
                continue;
            }
            let is_edge = !binary[(start_y - 1) * width + start_x]
                || !binary[(start_y + 1) * width + start_x]
                || !binary[start_y * width + start_x - 1]
                || !binary[start_y * width + start_x + 1];
            if !is_edge {
                continue;
            }
            let mut stack = vec![(start_x, start_y)];
            let mut boundary = Vec::new();
            visited[index] = true;
            while let Some((px, py)) = stack.pop() {
                let on_border = !binary[(py - 1) * width + px]
                    || !binary[(py + 1) * width + px]
                    || !binary[py * width + px - 1]
                    || !binary[py * width + px + 1];
                if on_border {
                    boundary.push((px, py));
                }
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        let nx = px as isize + dx;
                        let ny = py as isize + dy;
                        if nx >= 1 && ny >= 1 && (nx as usize) < width - 1 && (ny as usize) < height - 1 {
                            let next = ny as usize * width + nx as usize;
                            if binary[next] && !visited[next] {
                                visited[next] = true;
                                stack.push((nx as usize, ny as usize));
                            }
                        }
                    }
                }
            }
            if boundary.len() >= 8 {
                let ordered = order_boundary_points(&boundary, width, height);
                contours.push(ordered);
                if contours.len() >= 64 {
                    return contours;
                }
            }
        }
    }
    contours
}

fn order_boundary_points(points: &[(usize, usize)], width: usize, height: usize) -> Vec<[f32; 2]> {
    let mean_x = points.iter().map(|point| point.0 as f64).sum::<f64>() / points.len() as f64;
    let mean_y = points.iter().map(|point| point.1 as f64).sum::<f64>() / points.len() as f64;
    let mut with_angle: Vec<(f64, usize, usize)> = points
        .iter()
        .map(|&(px, py)| ((py as f64 - mean_y).atan2(px as f64 - mean_x), px, py))
        .collect();
    with_angle.sort_by(|left, right| left.0.total_cmp(&right.0));
    let step = (with_angle.len() / 128).max(1);
    with_angle
        .into_iter()
        .step_by(step)
        .map(|(_, px, py)| [px as f32 / width as f32, 1.0 - py as f32 / height as f32])
        .collect()
}

/// Estimates the dominant horizon tilt angle (radians in `-pi/4..pi/4`) using gradient orientations.
pub(super) fn detect_horizon_angle(image: &GrayImage) -> Option<(f64, f32)> {
    if image.width < 8 || image.height < 8 {
        return None;
    }
    let bins = 180usize;
    let mut histogram = vec![0.0f64; bins];
    let mut total_energy = 0.0f64;
    let width = image.width;
    let height = image.height;
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let at = |col: usize, row: usize| image.pixels[row * width + col] as f64;
            let gx = -at(x - 1, y - 1) + at(x + 1, y - 1) - 2.0 * at(x - 1, y) + 2.0 * at(x + 1, y) - at(x - 1, y + 1)
                + at(x + 1, y + 1);
            let gy = -at(x - 1, y - 1) - 2.0 * at(x, y - 1) - at(x + 1, y - 1)
                + at(x - 1, y + 1)
                + 2.0 * at(x, y + 1)
                + at(x + 1, y + 1);
            let magnitude = gx.hypot(gy);
            if magnitude < 30.0 {
                continue;
            }
            // Edge tangent is perpendicular to gradient; fold into [-45deg, +45deg].
            let mut angle_deg = gy.atan2(gx).to_degrees();
            angle_deg = ((angle_deg + 45.0).rem_euclid(90.0)) - 45.0;
            let bin = (((angle_deg + 45.0) / 90.0) * bins as f64).floor() as usize;
            histogram[bin.min(bins - 1)] += magnitude;
            total_energy += magnitude;
        }
    }
    if total_energy < 1.0 {
        return Some((0.0, 0.5));
    }
    let (best_bin, &peak) = histogram
        .iter()
        .enumerate()
        .max_by(|left, right| left.1.total_cmp(right.1))?;
    let angle_deg = (best_bin as f64 + 0.5) / bins as f64 * 90.0 - 45.0;
    let confidence = (peak / (total_energy / bins as f64 * 4.0)).clamp(0.1, 1.0) as f32;
    Some((angle_deg.to_radians(), confidence))
}

/// Estimates `(dx, dy)` translation aligning `floating` onto `reference` by coarse-to-fine SAD search.
pub(super) fn register_translation(reference: &GrayImage, floating: &GrayImage) -> Transform {
    let small_side = 64usize;
    let ref_small = downsample(reference, small_side, small_side);
    let flt_small = downsample(floating, small_side, small_side);
    let max_shift = 20isize;
    let mut best_dx = 0isize;
    let mut best_dy = 0isize;
    let mut best_score = f64::MAX;
    for dy in -max_shift..=max_shift {
        for dx in -max_shift..=max_shift {
            let mut sum_error = 0.0f64;
            let mut samples = 0usize;
            for y in 0..small_side as isize {
                let sy = y + dy;
                if sy < 0 || sy >= small_side as isize {
                    continue;
                }
                for x in 0..small_side as isize {
                    let sx = x + dx;
                    if sx < 0 || sx >= small_side as isize {
                        continue;
                    }
                    let diff = ref_small[y as usize * small_side + x as usize] as f64
                        - flt_small[sy as usize * small_side + sx as usize] as f64;
                    sum_error += diff.abs();
                    samples += 1;
                }
            }
            if samples > 100 {
                let mean = sum_error / samples as f64;
                if mean < best_score {
                    best_score = mean;
                    best_dx = dx;
                    best_dy = dy;
                }
            }
        }
    }
    let scale_x = reference.width as f64 / small_side as f64;
    let scale_y = reference.height as f64 / small_side as f64;
    Transform {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: -best_dx as f64 * scale_x,
        ty: best_dy as f64 * scale_y,
    }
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

fn downsample(image: &GrayImage, target_w: usize, target_h: usize) -> Vec<u8> {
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
