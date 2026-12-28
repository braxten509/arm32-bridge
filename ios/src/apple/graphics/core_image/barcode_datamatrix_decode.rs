//! Pure-Rust ISO/IEC 16022 Data Matrix ECC 200 detector and decoder for all 30 symbol sizes.
//!
//! Used by `super::barcodes`. Uses `super::barcode_datamatrix::{DATAMATRIX_SPECS, MatrixSpec}`,
//! `super::barcode_formats::bounds_of_corners`, `super::barcode_rs::rs_correct`,
//! `super::barcodes::{BarcodeSymbology, DecodedBarcode}`, and `graphics::geometry::Point`.
//!
//! Main parts, in order: connected-component candidate finder, convex hull and minimum-area
//! oriented bounding box, L-finder border matcher and grid sampler, inverse Utah de-placement,
//! interleaved Reed-Solomon correction, and ISO/IEC 16022 codeword decoding.

use super::barcode_datamatrix::{MatrixSpec, DATAMATRIX_SPECS};
use super::barcode_datamatrix_text::decode_datamatrix_codewords;
use super::barcode_formats::bounds_of_corners;
use super::barcode_rs::rs_correct;
use super::barcodes::{BarcodeSymbology, DecodedBarcode};
use crate::apple::graphics::geometry::Point;

const MAX_COMPONENTS: usize = 512;

/// Detects and decodes all ECC 200 Data Matrix barcodes in `binary` (top-down dark modules).
pub(super) fn detect_datamatrix_all(
    binary: &[bool],
    width: usize,
    height: usize,
    is_inverted: bool,
) -> Vec<DecodedBarcode> {
    if width < 10 || height < 10 || binary.len() < width * height {
        return Vec::new();
    }
    let candidates = find_candidate_boxes(binary, width, height);
    let mut results: Vec<DecodedBarcode> = Vec::new();
    for corners in candidates {
        if let Some(decoded) = decode_quad(binary, width, height, corners, is_inverted) {
            let duplicate = results.iter().any(|existing| {
                existing.message == decoded.message
                    && (existing.bounds.origin.x - decoded.bounds.origin.x).abs() < 12.0
                    && (existing.bounds.origin.y - decoded.bounds.origin.y).abs() < 12.0
            });
            if !duplicate {
                results.push(decoded);
            }
        }
    }
    results
}

fn find_candidate_boxes(binary: &[bool], width: usize, height: usize) -> Vec<[[f64; 2]; 4]> {
    let mut visited = vec![false; width * height];
    let mut queue: Vec<(usize, usize)> = Vec::new();
    let mut candidates = Vec::new();
    for start_y in 0..height {
        for start_x in 0..width {
            let flat = start_y * width + start_x;
            if !binary[flat] || visited[flat] {
                continue;
            }
            visited[flat] = true;
            queue.clear();
            queue.push((start_x, start_y));
            let mut head = 0usize;
            let mut min_x = start_x;
            let mut max_x = start_x;
            let mut min_y = start_y;
            let mut max_y = start_y;
            let mut boundary_points: Vec<[f64; 2]> = Vec::new();
            while head < queue.len() {
                let (x, y) = queue[head];
                head += 1;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                let mut edge_pixel = x == 0 || y == 0 || x + 1 == width || y + 1 == height;
                let neighbors = [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)];
                for (next_x, next_y) in neighbors {
                    if next_x < width && next_y < height {
                        let next_flat = next_y * width + next_x;
                        if binary[next_flat] {
                            if !visited[next_flat] {
                                visited[next_flat] = true;
                                queue.push((next_x, next_y));
                            }
                        } else {
                            edge_pixel = true;
                        }
                    }
                }
                if edge_pixel && boundary_points.len() < 4096 {
                    boundary_points.push([x as f64, y as f64]);
                }
            }
            let span_x = max_x - min_x + 1;
            let span_y = max_y - min_y + 1;
            if span_x < 8 || span_y < 8 {
                continue;
            }
            let aspect = span_x.max(span_y) as f64 / span_x.min(span_y) as f64;
            if aspect > 7.0 {
                continue;
            }
            let axis_box = [
                [min_x as f64, min_y as f64],
                [(max_x + 1) as f64, min_y as f64],
                [(max_x + 1) as f64, (max_y + 1) as f64],
                [min_x as f64, (max_y + 1) as f64],
            ];
            candidates.push(axis_box);
            if let Some(oriented) = minimum_bounding_quad(&boundary_points) {
                candidates.push(oriented);
            }
            if candidates.len() >= MAX_COMPONENTS {
                return candidates;
            }
        }
    }
    candidates
}

fn cross_product(origin: [f64; 2], first: [f64; 2], second: [f64; 2]) -> f64 {
    (first[0] - origin[0]) * (second[1] - origin[1]) - (first[1] - origin[1]) * (second[0] - origin[0])
}

fn convex_hull(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    if points.len() < 3 {
        return Vec::new();
    }
    let mut sorted = points.to_vec();
    sorted.sort_by(|left, right| left[0].total_cmp(&right[0]).then_with(|| left[1].total_cmp(&right[1])));
    let mut lower: Vec<[f64; 2]> = Vec::new();
    for &point in &sorted {
        while lower.len() >= 2 && cross_product(lower[lower.len() - 2], lower[lower.len() - 1], point) <= 0.0 {
            lower.pop();
        }
        lower.push(point);
    }
    let mut upper: Vec<[f64; 2]> = Vec::new();
    for &point in sorted.iter().rev() {
        while upper.len() >= 2 && cross_product(upper[upper.len() - 2], upper[upper.len() - 1], point) <= 0.0 {
            upper.pop();
        }
        upper.push(point);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn minimum_bounding_quad(points: &[[f64; 2]]) -> Option<[[f64; 2]; 4]> {
    let hull = convex_hull(points);
    if hull.len() < 3 {
        return None;
    }
    let mut best_area = f64::MAX;
    let mut best_quad = [[0.0; 2]; 4];
    for index in 0..hull.len() {
        let first = hull[index];
        let second = hull[(index + 1) % hull.len()];
        let edge_x = second[0] - first[0];
        let edge_y = second[1] - first[1];
        let length = edge_x.hypot(edge_y);
        if length < 1.0e-6 {
            continue;
        }
        let unit_x = edge_x / length;
        let unit_y = edge_y / length;
        let perp_x = -unit_y;
        let perp_y = unit_x;
        let mut min_along = f64::MAX;
        let mut max_along = f64::MIN;
        let mut min_perp = f64::MAX;
        let mut max_perp = f64::MIN;
        for &vertex in &hull {
            let along = vertex[0] * unit_x + vertex[1] * unit_y;
            let across = vertex[0] * perp_x + vertex[1] * perp_y;
            min_along = min_along.min(along);
            max_along = max_along.max(along);
            min_perp = min_perp.min(across);
            max_perp = max_perp.max(across);
        }
        let span_along = max_along - min_along + 1.0;
        let span_perp = max_perp - min_perp + 1.0;
        let area = span_along * span_perp;
        if area < best_area {
            best_area = area;
            let corner = |along: f64, across: f64| -> [f64; 2] {
                [along * unit_x + across * perp_x, along * unit_y + across * perp_y]
            };
            best_quad = [
                corner(min_along, min_perp),
                corner(max_along + 1.0, min_perp),
                corner(max_along + 1.0, max_perp + 1.0),
                corner(min_along, max_perp + 1.0),
            ];
        }
    }
    if best_area.is_finite() {
        Some(best_quad)
    } else {
        None
    }
}

fn sample_quad_cell(
    binary: &[bool],
    width: usize,
    height: usize,
    corners: [[f64; 2]; 4],
    row: usize,
    column: usize,
    total_rows: usize,
    total_columns: usize,
) -> bool {
    let horizontal = (column as f64 + 0.5) / total_columns as f64;
    let vertical = (row as f64 + 0.5) / total_rows as f64;
    let top_x = corners[0][0] + (corners[1][0] - corners[0][0]) * horizontal;
    let top_y = corners[0][1] + (corners[1][1] - corners[0][1]) * horizontal;
    let bottom_x = corners[3][0] + (corners[2][0] - corners[3][0]) * horizontal;
    let bottom_y = corners[3][1] + (corners[2][1] - corners[3][1]) * horizontal;
    let sample_x = (top_x + (bottom_x - top_x) * vertical).floor() as isize;
    let sample_y = (top_y + (bottom_y - top_y) * vertical).floor() as isize;
    if sample_x >= 0 && sample_y >= 0 && (sample_x as usize) < width && (sample_y as usize) < height {
        binary[sample_y as usize * width + sample_x as usize]
    } else {
        false
    }
}

fn border_match_score(binary: &[bool], width: usize, height: usize, corners: [[f64; 2]; 4], spec: &MatrixSpec) -> f64 {
    let mut matches = 0usize;
    let mut total = 0usize;
    for row in 0..spec.rows {
        if sample_quad_cell(binary, width, height, corners, row, 0, spec.rows, spec.columns) {
            matches += 1;
        }
        let expected_right = row % 2 == 1;
        if sample_quad_cell(
            binary,
            width,
            height,
            corners,
            row,
            spec.columns - 1,
            spec.rows,
            spec.columns,
        ) == expected_right
        {
            matches += 1;
        }
        total += 2;
    }
    for column in 0..spec.columns {
        if sample_quad_cell(
            binary,
            width,
            height,
            corners,
            spec.rows - 1,
            column,
            spec.rows,
            spec.columns,
        ) {
            matches += 1;
        }
        let expected_top = column.is_multiple_of(2);
        if sample_quad_cell(binary, width, height, corners, 0, column, spec.rows, spec.columns) == expected_top {
            matches += 1;
        }
        total += 2;
    }
    matches as f64 / total.max(1) as f64
}

fn decode_quad(
    binary: &[bool],
    width: usize,
    height: usize,
    raw_corners: [[f64; 2]; 4],
    is_inverted: bool,
) -> Option<DecodedBarcode> {
    let mut ranked: Vec<(f64, usize, [[f64; 2]; 4])> = Vec::new();
    for rotation in 0..4 {
        let rotated = [
            raw_corners[rotation],
            raw_corners[(rotation + 1) % 4],
            raw_corners[(rotation + 2) % 4],
            raw_corners[(rotation + 3) % 4],
        ];
        let top_length = (rotated[1][0] - rotated[0][0]).hypot(rotated[1][1] - rotated[0][1]);
        let left_length = (rotated[3][0] - rotated[0][0]).hypot(rotated[3][1] - rotated[0][1]);
        if top_length < 7.0 || left_length < 7.0 {
            continue;
        }
        let quad_ratio = top_length / left_length;
        for (spec_index, spec) in DATAMATRIX_SPECS.iter().enumerate() {
            let spec_ratio = spec.columns as f64 / spec.rows as f64;
            if (quad_ratio / spec_ratio - 1.0).abs() > 0.25 {
                continue;
            }
            if top_length < spec.columns as f64 * 0.75 || left_length < spec.rows as f64 * 0.75 {
                continue;
            }
            let score = border_match_score(binary, width, height, rotated, spec);
            if score >= 0.86 {
                ranked.push((score, spec_index, rotated));
            }
        }
    }
    ranked.sort_by(|left, right| right.0.total_cmp(&left.0));
    for (_, spec_index, corners) in ranked.into_iter().take(6) {
        let spec = &DATAMATRIX_SPECS[spec_index];
        let mut grid = vec![false; spec.rows * spec.columns];
        for row in 0..spec.rows {
            for column in 0..spec.columns {
                grid[row * spec.columns + column] =
                    sample_quad_cell(binary, width, height, corners, row, column, spec.rows, spec.columns);
            }
        }
        if let Some((payload, message)) = decode_datamatrix_grid(&grid, spec) {
            let image_corners = [
                Point {
                    x: corners[0][0],
                    y: height as f64 - corners[0][1],
                },
                Point {
                    x: corners[1][0],
                    y: height as f64 - corners[1][1],
                },
                Point {
                    x: corners[2][0],
                    y: height as f64 - corners[2][1],
                },
                Point {
                    x: corners[3][0],
                    y: height as f64 - corners[3][1],
                },
            ];
            let bounds = bounds_of_corners(&image_corners);
            return Some(DecodedBarcode {
                symbology: BarcodeSymbology::DataMatrix,
                message,
                payload,
                bounds,
                top_left: image_corners[0],
                top_right: image_corners[1],
                bottom_right: image_corners[2],
                bottom_left: image_corners[3],
                version: 200,
                mask_pattern: 0,
                correction_level: 200,
                is_compact: false,
                is_inverted,
                rows: spec.rows as isize,
                columns: spec.columns as isize,
            });
        }
    }
    None
}

fn decode_datamatrix_grid(grid: &[bool], spec: &MatrixSpec) -> Option<(Vec<u8>, String)> {
    let data_rows = spec.rows - spec.region_rows * 2;
    let data_columns = spec.columns - spec.region_columns * 2;
    let cell_rows = spec.rows / spec.region_rows;
    let cell_columns = spec.columns / spec.region_columns;
    let region_data_rows = cell_rows - 2;
    let region_data_columns = cell_columns - 2;

    let mut stripped = vec![false; data_rows * data_columns];
    for region_row in 0..spec.region_rows {
        for region_column in 0..spec.region_columns {
            let top_row = region_row * cell_rows;
            let left_column = region_column * cell_columns;
            for local_row in 0..region_data_rows {
                for local_column in 0..region_data_columns {
                    let source_row = top_row + local_row + 1;
                    let source_column = left_column + local_column + 1;
                    let target_row = region_row * region_data_rows + local_row;
                    let target_column = region_column * region_data_columns + local_column;
                    stripped[target_row * data_columns + target_column] =
                        grid[source_row * spec.columns + source_column];
                }
            }
        }
    }

    let raw_codewords = read_datamatrix_utah(&stripped, data_rows, data_columns);
    let expected_total = spec.data_codewords + spec.ecc_codewords;
    if raw_codewords.len() < expected_total {
        return None;
    }
    let corrected = correct_datamatrix_blocks(&raw_codewords[..expected_total], spec)?;
    let message = decode_datamatrix_codewords(&corrected)?;
    Some((corrected, message))
}

fn read_datamatrix_utah(grid: &[bool], rows: usize, columns: usize) -> Vec<u8> {
    let mut visited = vec![false; rows * columns];
    let total_rows = rows as isize;
    let total_columns = columns as isize;
    let mut output = Vec::new();

    let read_module = |visited: &mut [bool], row: isize, column: isize| -> u8 {
        let mut wrapped_row = row;
        let mut wrapped_column = column;
        if wrapped_row < 0 {
            wrapped_row += total_rows;
            wrapped_column += 4 - ((total_rows + 4) % 8);
        }
        if wrapped_column < 0 {
            wrapped_column += total_columns;
            wrapped_row += 4 - ((total_columns + 4) % 8);
        }
        let target_row = wrapped_row.rem_euclid(total_rows) as usize;
        let target_column = wrapped_column.rem_euclid(total_columns) as usize;
        visited[target_row * columns + target_column] = true;
        u8::from(grid[target_row * columns + target_column])
    };

    let read_points = |visited: &mut [bool], points: &[(isize, isize); 8]| -> u8 {
        let mut byte = 0u8;
        for &(target_row, target_column) in points {
            byte = (byte << 1) | read_module(visited, target_row, target_column);
        }
        byte
    };

    let read_utah = |visited: &mut [bool], row: isize, column: isize| -> u8 {
        read_points(
            visited,
            &[
                (row - 2, column - 2),
                (row - 2, column - 1),
                (row - 1, column - 2),
                (row - 1, column - 1),
                (row - 1, column),
                (row, column - 2),
                (row, column - 1),
                (row, column),
            ],
        )
    };

    let mut row = 4isize;
    let mut column = 0isize;
    while row < total_rows || column < total_columns {
        if row == total_rows && column == 0 {
            output.push(read_points(
                &mut visited,
                &[
                    (total_rows - 1, 0),
                    (total_rows - 1, 1),
                    (total_rows - 1, 2),
                    (0, total_columns - 2),
                    (0, total_columns - 1),
                    (1, total_columns - 1),
                    (2, total_columns - 1),
                    (3, total_columns - 1),
                ],
            ));
        } else if row == total_rows - 2 && column == 0 && (total_columns % 4) != 0 {
            output.push(read_points(
                &mut visited,
                &[
                    (total_rows - 3, 0),
                    (total_rows - 2, 0),
                    (total_rows - 1, 0),
                    (0, total_columns - 4),
                    (0, total_columns - 3),
                    (0, total_columns - 2),
                    (0, total_columns - 1),
                    (1, total_columns - 1),
                ],
            ));
        } else if row == total_rows - 2 && column == 0 && (total_columns % 8) == 4 {
            output.push(read_points(
                &mut visited,
                &[
                    (total_rows - 3, 0),
                    (total_rows - 2, 0),
                    (total_rows - 1, 0),
                    (0, total_columns - 2),
                    (0, total_columns - 1),
                    (1, total_columns - 1),
                    (2, total_columns - 1),
                    (3, total_columns - 1),
                ],
            ));
        } else if row == total_rows + 4 && column == 2 && (total_columns % 8) == 0 {
            output.push(read_points(
                &mut visited,
                &[
                    (total_rows - 1, 0),
                    (total_rows - 1, total_columns - 1),
                    (0, total_columns - 3),
                    (0, total_columns - 2),
                    (0, total_columns - 1),
                    (1, total_columns - 3),
                    (1, total_columns - 2),
                    (1, total_columns - 1),
                ],
            ));
        }
        while row >= 0 && column < total_columns {
            if row < total_rows && column >= 0 && !visited[row as usize * columns + column as usize] {
                output.push(read_utah(&mut visited, row, column));
            }
            row -= 2;
            column += 2;
        }
        row += 1;
        column += 3;
        while row < total_rows && column >= 0 {
            if row >= 0 && column < total_columns && !visited[row as usize * columns + column as usize] {
                output.push(read_utah(&mut visited, row, column));
            }
            row += 2;
            column -= 2;
        }
        row += 3;
        column += 1;
    }
    output
}

fn correct_datamatrix_blocks(raw_codewords: &[u8], spec: &MatrixSpec) -> Option<Vec<u8>> {
    let ecc_per_block = spec.ecc_codewords / spec.blocks;
    let mut data_out = vec![0u8; spec.data_codewords];
    for block in 0..spec.blocks {
        let mut block_indices = Vec::new();
        let mut index = block;
        while index < spec.data_codewords {
            block_indices.push(index);
            index += spec.blocks;
        }
        let mut words: Vec<u16> = block_indices
            .iter()
            .map(|&slot| u16::from(raw_codewords[slot]))
            .collect();
        for step in 0..ecc_per_block {
            let ecc_index = spec.data_codewords + step * spec.blocks + block;
            words.push(u16::from(*raw_codewords.get(ecc_index)?));
        }
        if !rs_correct(&mut words, ecc_per_block, 8, 0x12D, 1) {
            return None;
        }
        for (offset, &slot) in block_indices.iter().enumerate() {
            data_out[slot] = words[offset] as u8;
        }
    }
    Some(data_out)
}
