//! Bounded-memory Vision contour detection and nesting hierarchy (`VNDetectContoursRequest`).
//!
//! Used by `super::algorithms` and `super::execution`. Uses `super::algorithms::GrayImage`.
//!
//! Main parts, in order: `ContourTree`, the picture as it is traced (resized, contrast adjusted),
//! marching-squares tracing, and the nesting hierarchy with the order outlines are listed in.
//!
//! How outlines run was read off Apple's answers for pictures of our own: through the points between
//! a dark and a light pixel's middles, where the adjusted gray is one half, with the shape on the
//! left (so outer outlines run anticlockwise and holes clockwise), starting in the lowest row, as far
//! right as the outline reaches there.

use super::algorithms::GrayImage;

const MAX_CONTOUR_SIDE: usize = 4096;
const MAX_CONTOURS: usize = 512;
const MAX_POINTS_PER_CONTOUR: usize = 16_384;
/// Crossings nearer than this to the one before, in traced pixels, are not listed again.
const NEAREST_POINTS: f32 = 0.2;
/// Outlines whose tops fall in the same sixteenth of the picture's height are listed left to right.
const ROWS_OF_THE_ORDER: f32 = 16.0;

/// Contour tree node produced by marching-squares extraction.
#[derive(Clone)]
pub(super) struct ContourTree {
    pub(super) points: Vec<[f32; 2]>,
    pub(super) children: Vec<ContourTree>,
}

// The picture as it is traced: gray levels after the contrast adjustment, rows from the top.
struct Grid {
    levels: Vec<u8>,
    width: usize,
    height: usize,
    dark_on_light: bool,
}

impl Grid {
    // How far inside a shape a pixel is: above zero inside, below zero outside, and past the edge of
    // the picture as far outside as can be.
    fn depth(&self, column: isize, row: isize) -> f32 {
        if column < 0 || row < 0 || column as usize >= self.width || row as usize >= self.height {
            return -127.5;
        }
        let level = f32::from(self.levels[row as usize * self.width + column as usize]);
        if self.dark_on_light {
            127.5 - level
        } else {
            level - 127.5
        }
    }

    fn inside(&self, column: isize, row: isize) -> bool {
        self.depth(column, row) > 0.0
    }
}

/// Extracts closed boundary contours and their nesting hierarchy in Vision normalized coordinates.
/// `pivot` is `None` where the program asked Vision to choose it.
pub(super) fn detect_contours(
    image: &GrayImage,
    dark_on_light: bool,
    pivot: Option<f32>,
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
    let (mut levels, width, height) = if image.width.max(image.height) > limit {
        let scale = limit as f64 / image.width.max(image.height) as f64;
        let scaled_width = ((image.width as f64 * scale).round() as usize).clamp(2, limit);
        let scaled_height = ((image.height as f64 * scale).round() as usize).clamp(2, limit);
        (
            resample(image, scaled_width, scaled_height),
            scaled_width,
            scaled_height,
        )
    } else {
        (image.pixels.clone(), image.width, image.height)
    };
    let pivot = match pivot {
        Some(value) if value.is_finite() => value.clamp(0.0, 1.0),
        Some(_) => 0.5,
        None => f32::from(otsu_threshold(&levels)) / 255.0,
    };
    let contrast = if contrast_adjustment.is_finite() {
        contrast_adjustment.clamp(0.0, 3.0)
    } else {
        2.0
    };
    if contrast <= 0.0 {
        return Vec::new();
    }
    for level in &mut levels {
        let shifted = ((f32::from(*level) / 255.0 - pivot) * contrast + pivot).clamp(0.0, 1.0);
        *level = (shifted * 255.0 + 0.5) as u8;
    }
    let grid = Grid {
        levels,
        width,
        height,
        dark_on_light,
    };
    build_contour_hierarchy(trace_marching_squares(&grid))
}

// Smaller copies take every source pixel by the share of it that falls in the new one.
fn resample(image: &GrayImage, width: usize, height: usize) -> Vec<u8> {
    let spans = |from: usize, to: usize| -> Vec<Vec<(usize, f32)>> {
        let step = from as f64 / to as f64;
        (0..to)
            .map(|index| {
                let (start, end) = (index as f64 * step, (index + 1) as f64 * step);
                (start as usize..(end.ceil() as usize).min(from))
                    .map(|source| {
                        let share = (end.min(source as f64 + 1.0) - start.max(source as f64)) / step;
                        (source, share as f32)
                    })
                    .collect()
            })
            .collect()
    };
    let (columns, rows) = (spans(image.width, width), spans(image.height, height));
    let mut output = Vec::with_capacity(width * height);
    let mut sums = vec![0.0f32; width];
    for row in rows {
        sums.fill(0.0);
        for (source_row, row_share) in row {
            let line = &image.pixels[source_row * image.width..][..image.width];
            for (sum, column) in sums.iter_mut().zip(&columns) {
                *sum += row_share
                    * column
                        .iter()
                        .map(|&(source, share)| share * f32::from(line[source]))
                        .sum::<f32>();
            }
        }
        output.extend(sums.iter().map(|&sum| (sum + 0.5).clamp(0.0, 255.0) as u8));
    }
    output
}

fn otsu_threshold(levels: &[u8]) -> u8 {
    let mut histogram = [0u32; 256];
    for &level in levels {
        histogram[level as usize] += 1;
    }
    let total = levels.len() as f64;
    let mut total_sum = 0.0f64;
    for (level, &count) in histogram.iter().enumerate() {
        total_sum += level as f64 * count as f64;
    }
    let mut weight_back = 0.0f64;
    let mut sum_back = 0.0f64;
    let mut best_variance = -1.0f64;
    // The first and last level of the gap between the two groups; the pivot lies between them.
    let (mut first_split, mut last_split) = (0usize, 0usize);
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
        let delta = sum_back / weight_back - (total_sum - sum_back) / weight_front;
        let variance = weight_back * weight_front * delta * delta;
        if variance > best_variance {
            best_variance = variance;
            (first_split, last_split) = (level, level);
        } else if variance == best_variance {
            last_split = level;
        }
    }
    (first_split + last_split).div_ceil(2) as u8
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct EdgeKey {
    vertical: bool,
    column: usize,
    row: usize,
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

// Where the outline crosses between the middles of the two pixels beside `key`, in traced pixels.
fn crossing(grid: &Grid, key: EdgeKey) -> [f32; 2] {
    let (column, row) = (key.column as isize, key.row as isize);
    let before = if key.vertical {
        (column - 1, row)
    } else {
        (column, row - 1)
    };
    let near = grid.depth(before.0, before.1);
    let far = grid.depth(column, row);
    let share = (near / (near - far)).clamp(0.0, 1.0);
    let point = if key.vertical {
        [column as f32 - 0.5 + share, row as f32 + 0.5]
    } else {
        [column as f32 + 0.5, row as f32 - 0.5 + share]
    };
    [
        point[0].clamp(0.0, grid.width as f32),
        point[1].clamp(0.0, grid.height as f32),
    ]
}

// The four pixels around the corner at `column`, `row`, one bit each: top left 8, top right 4,
// bottom right 2, bottom left 1.
fn cell_mask(grid: &Grid, column: usize, row: usize) -> u8 {
    let (column, row) = (column as isize, row as isize);
    (u8::from(grid.inside(column - 1, row - 1)) << 3)
        | (u8::from(grid.inside(column, row - 1)) << 2)
        | (u8::from(grid.inside(column, row)) << 1)
        | u8::from(grid.inside(column - 1, row))
}

// The side the outline leaves a cell by, entering it by `entry_side` with the shape on its left.
// Sides: 0 top, 1 right, 2 bottom, 3 left.
fn exit_side(mask: u8, entry_side: u8) -> Option<u8> {
    Some(match (mask, entry_side) {
        (1, 2) | (3, 1) | (5, 2) | (7, 0) => 3,
        (2, 1) | (6, 0) | (10, 1) | (14, 3) => 2,
        (4, 0) | (5, 0) | (12, 3) | (13, 2) => 1,
        (8, 3) | (9, 2) | (10, 3) | (11, 1) => 0,
        _ => return None,
    })
}

fn side_edge(column: usize, row: usize, side: u8) -> Option<EdgeKey> {
    let edge = |vertical, column, row| Some(EdgeKey { vertical, column, row });
    match side {
        0 => edge(true, column, row.checked_sub(1)?),
        1 => edge(false, column, row),
        2 => edge(true, column, row),
        _ => edge(false, column.checked_sub(1)?, row),
    }
}

fn next_marching_edge(grid: &Grid, edge: EdgeKey) -> Option<EdgeKey> {
    let (column, row) = (edge.column as isize, edge.row as isize);
    let (cell_column, cell_row, entry_side) = if edge.vertical {
        match (grid.inside(column - 1, row), grid.inside(column, row)) {
            (false, true) => (edge.column, edge.row + 1, 0u8),
            (true, false) => (edge.column, edge.row, 2u8),
            _ => return None,
        }
    } else {
        match (grid.inside(column, row - 1), grid.inside(column, row)) {
            (true, false) => (edge.column + 1, edge.row, 3u8),
            (false, true) => (edge.column, edge.row, 1u8),
            _ => return None,
        }
    };
    let exit = exit_side(cell_mask(grid, cell_column, cell_row), entry_side)?;
    side_edge(cell_column, cell_row, exit)
}

// Follows one outline from `start`, leaving its points in `scratch`, in traced pixels.
fn trace_single_loop(grid: &Grid, visited: &mut [u8], start: EdgeKey, scratch: &mut Vec<[f32; 2]>) {
    scratch.clear();
    let apart = |one: [f32; 2], two: [f32; 2]| (one[0] - two[0]).hypot(one[1] - two[1]) >= NEAREST_POINTS;
    let mut current = start;
    let mut keep_stride = 1usize;
    let mut step = 0usize;
    let mut previous_point = [0.0f32; 2];
    while !edge_is_visited(visited, current, grid.width) {
        mark_edge_visited(visited, current, grid.width);
        let point = crossing(grid, current);
        if step == 0 || apart(previous_point, point) {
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
                }
                if step.is_multiple_of(keep_stride) {
                    scratch.push(point);
                }
            }
            step += 1;
        }
        match next_marching_edge(grid, current) {
            Some(next_edge) => current = next_edge,
            None => break,
        }
    }
    if scratch.len() > 1 && !apart(scratch[scratch.len() - 1], scratch[0]) {
        scratch.pop();
    }
}

fn keep_contour_loop(kept: &mut Vec<(f64, Vec<[f32; 2]>)>, points: Vec<[f32; 2]>) {
    if points.len() < 3 {
        return;
    }
    let area = signed_polygon_area(&points).abs();
    if kept.len() < MAX_CONTOURS {
        kept.push((area, points));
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
        kept[smallest_index] = (area, points);
    }
}

// Every outline, in Vision's coordinates. Cells are searched from the bottom row up, each from the
// right, and an outline starts where it leaves the first cell that shows it.
fn trace_marching_squares(grid: &Grid) -> Vec<Vec<[f32; 2]>> {
    let (width, height) = (grid.width, grid.height);
    let slot_count = (width + 1).saturating_mul(height + 1);
    let mut visited = vec![0u8; slot_count.div_ceil(4)];
    let mut kept: Vec<(f64, Vec<[f32; 2]>)> = Vec::new();
    let mut scratch: Vec<[f32; 2]> = Vec::new();
    for row in (0..=height).rev() {
        for column in (0..=width).rev() {
            let mask = cell_mask(grid, column, row);
            for entry_side in 0..4u8 {
                let Some(start) = exit_side(mask, entry_side).and_then(|side| side_edge(column, row, side)) else {
                    continue;
                };
                if edge_is_visited(&visited, start, width) {
                    continue;
                }
                trace_single_loop(grid, &mut visited, start, &mut scratch);
                let points = scratch
                    .iter()
                    .map(|point| [point[0] / width as f32, 1.0 - point[1] / height as f32])
                    .collect();
                keep_contour_loop(&mut kept, points);
            }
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

// Sorts outlines that lie side by side as Apple listed them: by the sixteenth of the picture their
// top is in, then from the left. Inside another outline the list runs the other way round. This fits
// every answer Apple gave; the rule it really follows is not published.
fn order_siblings(siblings: &mut [usize], loops: &[Vec<[f32; 2]>], nested: bool) {
    let place = |index: usize| {
        let (mut top, mut left) = (0.0f32, 1.0f32);
        for point in &loops[index] {
            (left, top) = (left.min(point[0]), top.max(point[1]));
        }
        (((1.0 - top) * ROWS_OF_THE_ORDER).round(), left)
    };
    siblings.sort_by(|&one, &two| {
        let (one, two) = (place(one), place(two));
        one.0.total_cmp(&two.0).then(one.1.total_cmp(&two.1))
    });
    if nested {
        siblings.reverse();
    }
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
    order_siblings(&mut roots, &loops, false);
    for children in &mut child_lists {
        order_siblings(children, &loops, true);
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
