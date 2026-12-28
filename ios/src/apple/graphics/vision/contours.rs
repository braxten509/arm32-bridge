//! Bounded-memory Vision contour detection and nesting hierarchy (`VNDetectContoursRequest`).
//!
//! Used by `super::algorithms` and `super::execution`. Uses `super::algorithms::{downsample, GrayImage}`.
//!
//! Main parts, in order: `ContourTree`, contrast adjustment with Otsu thresholding, flat-array
//! on-the-fly marching-squares loop tracing, and polygon nesting hierarchy construction.

use super::algorithms::{downsample, GrayImage};

const MAX_CONTOUR_SIDE: usize = 4096;
const MAX_CONTOURS: usize = 512;
const MAX_POINTS_PER_CONTOUR: usize = 16_384;

/// Contour tree node produced by marching-squares extraction.
#[derive(Clone)]
pub(super) struct ContourTree {
    pub(super) points: Vec<[f32; 2]>,
    pub(super) children: Vec<ContourTree>,
}

/// Extracts closed boundary contours and their nesting hierarchy in Vision normalized coordinates.
pub(super) fn detect_contours(
    image: &GrayImage,
    dark_on_light: bool,
    pivot: f32,
    contrast_adjustment: f32,
    max_dimension: usize,
) -> Vec<ContourTree> {
    if image.width < 2 || image.height < 2 {
        return Vec::new();
    }
    let limit = if max_dimension >= 4 {
        max_dimension.min(MAX_CONTOUR_SIDE)
    } else {
        MAX_CONTOUR_SIDE
    };
    let (pixels, width, height) = if image.width.max(image.height) > limit {
        let scale = limit as f64 / image.width.max(image.height) as f64;
        let scaled_width = ((image.width as f64 * scale).round() as usize).clamp(2, limit);
        let scaled_height = ((image.height as f64 * scale).round() as usize).clamp(2, limit);
        (
            downsample(image, scaled_width, scaled_height),
            scaled_width,
            scaled_height,
        )
    } else {
        (image.pixels.clone(), image.width, image.height)
    };
    let pivot_value = if pivot.is_finite() {
        pivot.clamp(0.05, 0.95)
    } else {
        0.5
    };
    let contrast = if contrast_adjustment.is_finite() {
        contrast_adjustment.clamp(0.0, 3.0)
    } else {
        2.0
    };
    if contrast <= 0.0 {
        return Vec::new();
    }
    let mut histogram = [0u32; 256];
    let mut min_level = 255u8;
    let mut max_level = 0u8;
    let mut adjusted = vec![0u8; pixels.len()];
    for (slot, &sample) in adjusted.iter_mut().zip(pixels.iter()) {
        let normalized = sample as f32 / 255.0;
        let shifted = ((normalized - pivot_value) * contrast + pivot_value).clamp(0.0, 1.0);
        let level = (shifted * 255.0 + 0.5) as u8;
        *slot = level;
        histogram[level as usize] += 1;
        min_level = min_level.min(level);
        max_level = max_level.max(level);
    }
    if min_level == max_level {
        return Vec::new();
    }
    let threshold = otsu_threshold(&histogram, adjusted.len());
    let mut binary = vec![0u8; adjusted.len().div_ceil(8)];
    for (index, &level) in adjusted.iter().enumerate() {
        let foreground = if dark_on_light {
            level <= threshold
        } else {
            level > threshold
        };
        if foreground {
            binary[index >> 3] |= 1u8 << (index & 7);
        }
    }
    let loops = trace_marching_squares(&binary, width, height);
    build_contour_hierarchy(loops)
}

fn otsu_threshold(histogram: &[u32; 256], pixel_count: usize) -> u8 {
    let total = pixel_count as f64;
    let mut total_sum = 0.0f64;
    for (level, &count) in histogram.iter().enumerate() {
        total_sum += level as f64 * count as f64;
    }
    let mut weight_back = 0.0f64;
    let mut sum_back = 0.0f64;
    let mut best_variance = -1.0f64;
    let mut best_split = 0u8;
    for (level, &count) in histogram.iter().enumerate().take(255) {
        weight_back += count as f64;
        if weight_back == 0.0 {
            continue;
        }
        let weight_front = total - weight_back;
        if weight_front == 0.0 {
            break;
        }
        sum_back += level as f64 * count as f64;
        let mean_back = sum_back / weight_back;
        let mean_front = (total_sum - sum_back) / weight_front;
        let delta = mean_back - mean_front;
        let variance = weight_back * weight_front * delta * delta;
        if variance > best_variance {
            best_variance = variance;
            best_split = level as u8;
        }
    }
    best_split
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct EdgeKey {
    vertical: bool,
    column: usize,
    row: usize,
}

fn binary_pixel(binary: &[u8], width: usize, height: usize, column: isize, row: isize) -> bool {
    if column < 0 || row < 0 || column as usize >= width || row as usize >= height {
        return false;
    }
    let flat = row as usize * width + column as usize;
    (binary[flat >> 3] >> (flat & 7)) & 1 != 0
}

fn edge_visited_slot(edge: EdgeKey, width: usize) -> (usize, u8) {
    let slot = edge.row * (width + 1) + edge.column;
    let shift = ((slot & 3) << 1) + usize::from(!edge.vertical);
    (slot >> 2, 1u8 << shift)
}

fn edge_is_visited(visited: &[u8], edge: EdgeKey, width: usize) -> bool {
    let (byte_index, mask) = edge_visited_slot(edge, width);
    visited[byte_index] & mask != 0
}

fn mark_edge_visited(visited: &mut [u8], edge: EdgeKey, width: usize) {
    let (byte_index, mask) = edge_visited_slot(edge, width);
    visited[byte_index] |= mask;
}

// The middle of the background pixel across `key` from the shape: outlines run just outside it.
fn outline_point(binary: &[u8], width: usize, height: usize, key: EdgeKey) -> [f32; 2] {
    let (column, row) = (key.column as isize, key.row as isize);
    let before = if key.vertical {
        (column - 1, row)
    } else {
        (column, row - 1)
    };
    let (column, row) = if binary_pixel(binary, width, height, before.0, before.1) {
        (column, row)
    } else {
        before
    };
    [
        ((column as f32 + 0.5) / width as f32).clamp(0.0, 1.0),
        (1.0 - (row as f32 + 0.5) / height as f32).clamp(0.0, 1.0),
    ]
}

fn next_marching_edge(binary: &[u8], width: usize, height: usize, edge: EdgeKey) -> Option<EdgeKey> {
    let (cell_column, cell_row, entry_side) = if edge.vertical {
        let left = binary_pixel(binary, width, height, edge.column as isize - 1, edge.row as isize);
        let right = binary_pixel(binary, width, height, edge.column as isize, edge.row as isize);
        if !left && right {
            (edge.column, edge.row + 1, 0u8)
        } else if left && !right {
            (edge.column, edge.row, 2u8)
        } else {
            return None;
        }
    } else {
        let above = binary_pixel(binary, width, height, edge.column as isize, edge.row as isize - 1);
        let below = binary_pixel(binary, width, height, edge.column as isize, edge.row as isize);
        if above && !below {
            (edge.column + 1, edge.row, 3u8)
        } else if !above && below {
            (edge.column, edge.row, 1u8)
        } else {
            return None;
        }
    };
    let top_left = binary_pixel(binary, width, height, cell_column as isize - 1, cell_row as isize - 1);
    let top_right = binary_pixel(binary, width, height, cell_column as isize, cell_row as isize - 1);
    let bottom_right = binary_pixel(binary, width, height, cell_column as isize, cell_row as isize);
    let bottom_left = binary_pixel(binary, width, height, cell_column as isize - 1, cell_row as isize);
    let mask = ((top_left as u8) << 3) | ((top_right as u8) << 2) | ((bottom_right as u8) << 1) | (bottom_left as u8);
    let exit_side = match (mask, entry_side) {
        (1, 2) | (3, 1) | (5, 2) | (7, 0) => 3u8,
        (2, 1) | (6, 0) | (10, 1) | (14, 3) => 2u8,
        (4, 0) | (5, 0) | (12, 3) | (13, 2) => 1u8,
        (8, 3) | (9, 2) | (10, 3) | (11, 1) => 0u8,
        _ => return None,
    };
    let next = match exit_side {
        0 => EdgeKey {
            vertical: true,
            column: cell_column,
            row: cell_row.checked_sub(1)?,
        },
        1 => EdgeKey {
            vertical: false,
            column: cell_column,
            row: cell_row,
        },
        2 => EdgeKey {
            vertical: true,
            column: cell_column,
            row: cell_row,
        },
        _ => EdgeKey {
            vertical: false,
            column: cell_column.checked_sub(1)?,
            row: cell_row,
        },
    };
    Some(next)
}

fn trace_single_loop(
    binary: &[u8],
    visited: &mut [u8],
    width: usize,
    height: usize,
    start: EdgeKey,
    scratch: &mut Vec<[f32; 2]>,
) -> f64 {
    scratch.clear();
    let max_steps = (width + 1).saturating_mul(height + 1).saturating_mul(2).max(1);
    let mut current = start;
    let mut keep_stride = 1usize;
    let mut step = 0usize;
    let mut first_point = [0.0f32; 2];
    let mut previous_point = [0.0f32; 2];
    let mut twice_area = 0.0f64;
    for _ in 0..max_steps {
        if edge_is_visited(visited, current, width) {
            break;
        }
        mark_edge_visited(visited, current, width);
        let point = outline_point(binary, width, height, current);
        // One pixel can lie across two edges in a row; it is one point of the outline.
        if step == 0 || point != previous_point {
            if step == 0 {
                first_point = point;
            } else {
                twice_area += previous_point[0] as f64 * point[1] as f64 - point[0] as f64 * previous_point[1] as f64;
            }
            previous_point = point;
            if step.is_multiple_of(keep_stride) {
                if scratch.len() >= MAX_POINTS_PER_CONTOUR {
                    let mut write_index = 0usize;
                    for read_index in (0..scratch.len()).step_by(2) {
                        scratch[write_index] = scratch[read_index];
                        write_index += 1;
                    }
                    scratch.truncate(write_index);
                    keep_stride = keep_stride.saturating_mul(2);
                    if step.is_multiple_of(keep_stride) {
                        scratch.push(point);
                    }
                } else {
                    scratch.push(point);
                }
            }
            step += 1;
        }
        match next_marching_edge(binary, width, height, current) {
            Some(next_edge) => current = next_edge,
            None => break,
        }
    }
    if scratch.len() > 1 && scratch.last() == scratch.first() {
        scratch.pop();
    }
    if step >= 3 {
        twice_area +=
            previous_point[0] as f64 * first_point[1] as f64 - first_point[0] as f64 * previous_point[1] as f64;
    }
    (twice_area * 0.5).abs()
}

fn keep_contour_loop(kept: &mut Vec<(f64, Vec<[f32; 2]>)>, area: f64, scratch: &[[f32; 2]]) {
    if scratch.len() < 3 {
        return;
    }
    if kept.len() < MAX_CONTOURS {
        kept.push((area, scratch.to_vec()));
        return;
    }
    let mut smallest_index = 0usize;
    let mut smallest_area = kept[0].0;
    for (index, &(entry_area, _)) in kept.iter().enumerate().skip(1) {
        if entry_area < smallest_area {
            smallest_area = entry_area;
            smallest_index = index;
        }
    }
    if area > smallest_area {
        kept[smallest_index] = (area, scratch.to_vec());
    }
}

fn trace_marching_squares(binary: &[u8], width: usize, height: usize) -> Vec<Vec<[f32; 2]>> {
    let slot_count = (width + 1).saturating_mul(height + 1);
    let mut visited = vec![0u8; slot_count.div_ceil(4)];
    let mut kept: Vec<(f64, Vec<[f32; 2]>)> = Vec::new();
    let mut scratch: Vec<[f32; 2]> = Vec::new();
    for row in 0..height {
        for column in 0..=width {
            let left = binary_pixel(binary, width, height, column as isize - 1, row as isize);
            let right = binary_pixel(binary, width, height, column as isize, row as isize);
            if left == right {
                continue;
            }
            let start = EdgeKey {
                vertical: true,
                column,
                row,
            };
            if edge_is_visited(&visited, start, width) {
                continue;
            }
            let area = trace_single_loop(binary, &mut visited, width, height, start, &mut scratch);
            keep_contour_loop(&mut kept, area, &scratch);
        }
    }
    for row in 0..=height {
        for column in 0..width {
            let above = binary_pixel(binary, width, height, column as isize, row as isize - 1);
            let below = binary_pixel(binary, width, height, column as isize, row as isize);
            if above == below {
                continue;
            }
            let start = EdgeKey {
                vertical: false,
                column,
                row,
            };
            if edge_is_visited(&visited, start, width) {
                continue;
            }
            let area = trace_single_loop(binary, &mut visited, width, height, start, &mut scratch);
            keep_contour_loop(&mut kept, area, &scratch);
        }
    }
    kept.into_iter().map(|(_, points)| points).collect()
}

fn signed_polygon_area(points: &[[f32; 2]]) -> f64 {
    if points.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0f64;
    for index in 0..points.len() {
        let current = points[index];
        let next = points[(index + 1) % points.len()];
        sum += current[0] as f64 * next[1] as f64 - next[0] as f64 * current[1] as f64;
    }
    sum * 0.5
}

fn point_inside_polygon(probe: [f32; 2], polygon: &[[f32; 2]]) -> bool {
    let mut inside = false;
    let count = polygon.len();
    if count < 3 {
        return false;
    }
    let probe_x = probe[0] as f64;
    let probe_y = probe[1] as f64;
    let mut previous = count - 1;
    for index in 0..count {
        let start_x = polygon[index][0] as f64;
        let start_y = polygon[index][1] as f64;
        let end_x = polygon[previous][0] as f64;
        let end_y = polygon[previous][1] as f64;
        let crosses = (start_y > probe_y) != (end_y > probe_y);
        if crosses {
            let intersection_x = (end_x - start_x) * (probe_y - start_y) / (end_y - start_y) + start_x;
            if probe_x < intersection_x {
                inside = !inside;
            }
        }
        previous = index;
    }
    inside
}

fn build_contour_hierarchy(loops: Vec<Vec<[f32; 2]>>) -> Vec<ContourTree> {
    let areas: Vec<f64> = loops
        .iter()
        .map(|loop_points| signed_polygon_area(loop_points).abs())
        .collect();
    let count = loops.len();
    let mut parent_of: Vec<Option<usize>> = vec![None; count];
    for child_index in 0..count {
        let probe = loops[child_index][0];
        let mut best_parent: Option<(usize, f64)> = None;
        for candidate_index in 0..count {
            if candidate_index == child_index || areas[candidate_index] <= areas[child_index] {
                continue;
            }
            let is_closer = best_parent.is_none_or(|(_, best_area)| areas[candidate_index] < best_area);
            if is_closer && point_inside_polygon(probe, &loops[candidate_index]) {
                best_parent = Some((candidate_index, areas[candidate_index]));
            }
        }
        parent_of[child_index] = best_parent.map(|(index, _)| index);
    }
    let mut child_lists: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut roots = Vec::new();
    for (index, parent) in parent_of.iter().copied().enumerate() {
        match parent {
            Some(parent_index) => child_lists[parent_index].push(index),
            None => roots.push(index),
        }
    }
    fn assemble(index: usize, loops: &[Vec<[f32; 2]>], child_lists: &[Vec<usize>]) -> ContourTree {
        let children = child_lists[index]
            .iter()
            .map(|&child_index| assemble(child_index, loops, child_lists))
            .collect();
        ContourTree {
            points: loops[index].clone(),
            children,
        }
    }
    roots
        .into_iter()
        .map(|root_index| assemble(root_index, &loops, &child_lists))
        .collect()
}
