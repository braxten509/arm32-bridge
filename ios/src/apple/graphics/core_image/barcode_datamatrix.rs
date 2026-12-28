//! ISO/IEC 16022 Data Matrix ECC 200 descriptor renderer for all 30 standard sizes.
//!
//! Used by `super::barcode_linear` for `CIBarcodeGenerator` when given a
//! `CIDataMatrixCodeDescriptor`. Uses no other modules.
//!
//! Main parts, in order: the 30-entry square and rectangular ECC 200 geometry table,
//! `render_datamatrix_descriptor`, interleaved GF(256) Reed-Solomon coding, and Utah placement
//! with all four ISO/IEC 16022 Annex F corner cases.

/// Geometry of one ISO/IEC 16022 ECC 200 symbol size.
pub(super) struct MatrixSpec {
    pub(super) rows: usize,
    pub(super) columns: usize,
    pub(super) region_rows: usize,
    pub(super) region_columns: usize,
    pub(super) data_codewords: usize,
    pub(super) ecc_codewords: usize,
    pub(super) blocks: usize,
}

/// All 24 square and 6 rectangular ECC 200 Data Matrix specifications.
pub(super) const DATAMATRIX_SPECS: &[MatrixSpec] = &[
    MatrixSpec {
        rows: 10,
        columns: 10,
        region_rows: 1,
        region_columns: 1,
        data_codewords: 3,
        ecc_codewords: 5,
        blocks: 1,
    },
    MatrixSpec {
        rows: 12,
        columns: 12,
        region_rows: 1,
        region_columns: 1,
        data_codewords: 5,
        ecc_codewords: 7,
        blocks: 1,
    },
    MatrixSpec {
        rows: 14,
        columns: 14,
        region_rows: 1,
        region_columns: 1,
        data_codewords: 8,
        ecc_codewords: 10,
        blocks: 1,
    },
    MatrixSpec {
        rows: 16,
        columns: 16,
        region_rows: 1,
        region_columns: 1,
        data_codewords: 12,
        ecc_codewords: 12,
        blocks: 1,
    },
    MatrixSpec {
        rows: 18,
        columns: 18,
        region_rows: 1,
        region_columns: 1,
        data_codewords: 18,
        ecc_codewords: 14,
        blocks: 1,
    },
    MatrixSpec {
        rows: 20,
        columns: 20,
        region_rows: 1,
        region_columns: 1,
        data_codewords: 22,
        ecc_codewords: 18,
        blocks: 1,
    },
    MatrixSpec {
        rows: 22,
        columns: 22,
        region_rows: 1,
        region_columns: 1,
        data_codewords: 30,
        ecc_codewords: 20,
        blocks: 1,
    },
    MatrixSpec {
        rows: 24,
        columns: 24,
        region_rows: 1,
        region_columns: 1,
        data_codewords: 36,
        ecc_codewords: 24,
        blocks: 1,
    },
    MatrixSpec {
        rows: 26,
        columns: 26,
        region_rows: 1,
        region_columns: 1,
        data_codewords: 44,
        ecc_codewords: 28,
        blocks: 1,
    },
    MatrixSpec {
        rows: 32,
        columns: 32,
        region_rows: 2,
        region_columns: 2,
        data_codewords: 62,
        ecc_codewords: 36,
        blocks: 1,
    },
    MatrixSpec {
        rows: 36,
        columns: 36,
        region_rows: 2,
        region_columns: 2,
        data_codewords: 86,
        ecc_codewords: 42,
        blocks: 1,
    },
    MatrixSpec {
        rows: 40,
        columns: 40,
        region_rows: 2,
        region_columns: 2,
        data_codewords: 114,
        ecc_codewords: 48,
        blocks: 1,
    },
    MatrixSpec {
        rows: 44,
        columns: 44,
        region_rows: 2,
        region_columns: 2,
        data_codewords: 144,
        ecc_codewords: 56,
        blocks: 1,
    },
    MatrixSpec {
        rows: 48,
        columns: 48,
        region_rows: 2,
        region_columns: 2,
        data_codewords: 174,
        ecc_codewords: 68,
        blocks: 1,
    },
    MatrixSpec {
        rows: 52,
        columns: 52,
        region_rows: 2,
        region_columns: 2,
        data_codewords: 204,
        ecc_codewords: 84,
        blocks: 2,
    },
    MatrixSpec {
        rows: 64,
        columns: 64,
        region_rows: 4,
        region_columns: 4,
        data_codewords: 280,
        ecc_codewords: 112,
        blocks: 2,
    },
    MatrixSpec {
        rows: 72,
        columns: 72,
        region_rows: 4,
        region_columns: 4,
        data_codewords: 368,
        ecc_codewords: 144,
        blocks: 4,
    },
    MatrixSpec {
        rows: 80,
        columns: 80,
        region_rows: 4,
        region_columns: 4,
        data_codewords: 456,
        ecc_codewords: 192,
        blocks: 4,
    },
    MatrixSpec {
        rows: 88,
        columns: 88,
        region_rows: 4,
        region_columns: 4,
        data_codewords: 576,
        ecc_codewords: 224,
        blocks: 4,
    },
    MatrixSpec {
        rows: 96,
        columns: 96,
        region_rows: 4,
        region_columns: 4,
        data_codewords: 696,
        ecc_codewords: 272,
        blocks: 4,
    },
    MatrixSpec {
        rows: 104,
        columns: 104,
        region_rows: 4,
        region_columns: 4,
        data_codewords: 816,
        ecc_codewords: 336,
        blocks: 6,
    },
    MatrixSpec {
        rows: 120,
        columns: 120,
        region_rows: 6,
        region_columns: 6,
        data_codewords: 1050,
        ecc_codewords: 408,
        blocks: 6,
    },
    MatrixSpec {
        rows: 132,
        columns: 132,
        region_rows: 6,
        region_columns: 6,
        data_codewords: 1304,
        ecc_codewords: 496,
        blocks: 8,
    },
    MatrixSpec {
        rows: 144,
        columns: 144,
        region_rows: 6,
        region_columns: 6,
        data_codewords: 1558,
        ecc_codewords: 620,
        blocks: 10,
    },
    MatrixSpec {
        rows: 8,
        columns: 18,
        region_rows: 1,
        region_columns: 1,
        data_codewords: 5,
        ecc_codewords: 7,
        blocks: 1,
    },
    MatrixSpec {
        rows: 8,
        columns: 32,
        region_rows: 1,
        region_columns: 2,
        data_codewords: 10,
        ecc_codewords: 11,
        blocks: 1,
    },
    MatrixSpec {
        rows: 12,
        columns: 26,
        region_rows: 1,
        region_columns: 1,
        data_codewords: 16,
        ecc_codewords: 14,
        blocks: 1,
    },
    MatrixSpec {
        rows: 12,
        columns: 36,
        region_rows: 1,
        region_columns: 2,
        data_codewords: 22,
        ecc_codewords: 18,
        blocks: 1,
    },
    MatrixSpec {
        rows: 16,
        columns: 36,
        region_rows: 1,
        region_columns: 2,
        data_codewords: 32,
        ecc_codewords: 24,
        blocks: 1,
    },
    MatrixSpec {
        rows: 16,
        columns: 48,
        region_rows: 1,
        region_columns: 2,
        data_codewords: 49,
        ecc_codewords: 28,
        blocks: 1,
    },
];

/// Renders a `CIDataMatrixCodeDescriptor` (ECC 200) with regional borders and 1-module quiet zone.
pub(super) fn render_datamatrix_descriptor(
    payload: &[u8],
    rows: isize,
    columns: isize,
    ecc_version: isize,
) -> Option<(usize, usize, Vec<bool>)> {
    if ecc_version != 200 || rows <= 0 || columns <= 0 {
        return None;
    }
    let rows = rows as usize;
    let columns = columns as usize;
    let spec = DATAMATRIX_SPECS
        .iter()
        .find(|entry| entry.rows == rows && entry.columns == columns)?;
    if payload.len() > spec.data_codewords {
        return None;
    }

    let mut data_words = Vec::with_capacity(spec.data_codewords);
    data_words.extend_from_slice(payload);
    while data_words.len() < spec.data_codewords {
        let next_position = data_words.len() + 1;
        let pad = if next_position == payload.len() + 1 {
            129u8
        } else {
            let pseudo = ((149 * next_position) % 253) + 1;
            let value = 129 + pseudo;
            (if value <= 254 { value } else { value - 254 }) as u8
        };
        data_words.push(pad);
    }

    let full_codewords = interleave_datamatrix_ecc(&data_words, spec);
    let data_rows = rows - spec.region_rows * 2;
    let data_columns = columns - spec.region_columns * 2;
    let placed = place_datamatrix_utah(&full_codewords, data_rows, data_columns);

    let cell_rows = rows / spec.region_rows;
    let cell_columns = columns / spec.region_columns;
    let region_data_rows = cell_rows - 2;
    let region_data_columns = cell_columns - 2;

    let quiet = 1usize;
    let total_width = columns + quiet * 2;
    let total_height = rows + quiet * 2;
    let mut grid = vec![false; total_width * total_height];

    for region_row in 0..spec.region_rows {
        for region_column in 0..spec.region_columns {
            let top_row = region_row * cell_rows;
            let left_column = region_column * cell_columns;
            for local_row in 0..cell_rows {
                for local_column in 0..cell_columns {
                    let dark = if local_row == cell_rows - 1 || local_column == 0 {
                        true
                    } else if local_row == 0 {
                        local_column.is_multiple_of(2)
                    } else if local_column == cell_columns - 1 {
                        local_row % 2 == 1
                    } else {
                        let mapped_row = region_row * region_data_rows + (local_row - 1);
                        let mapped_column = region_column * region_data_columns + (local_column - 1);
                        placed[mapped_row * data_columns + mapped_column]
                    };
                    grid[(top_row + local_row + quiet) * total_width + (left_column + local_column + quiet)] = dark;
                }
            }
        }
    }
    Some((total_width, total_height, grid))
}

fn interleave_datamatrix_ecc(data_words: &[u8], spec: &MatrixSpec) -> Vec<u8> {
    let ecc_per_block = spec.ecc_codewords / spec.blocks;
    let mut output = vec![0u8; spec.data_codewords + spec.ecc_codewords];
    output[..spec.data_codewords].copy_from_slice(data_words);
    for block in 0..spec.blocks {
        let mut block_data = Vec::new();
        let mut index = block;
        while index < spec.data_codewords {
            block_data.push(data_words[index]);
            index += spec.blocks;
        }
        let ecc = rs_datamatrix(&block_data, ecc_per_block);
        for (step, &byte) in ecc.iter().enumerate() {
            output[spec.data_codewords + step * spec.blocks + block] = byte;
        }
    }
    output
}

fn gf301_multiply(first: u8, second: u8) -> u8 {
    let mut left = u16::from(first);
    let mut right = second;
    let mut product = 0u16;
    for _ in 0..8 {
        if (right & 1) != 0 {
            product ^= left;
        }
        left <<= 1;
        if (left & 0x100) != 0 {
            left ^= 0x12D;
        }
        right >>= 1;
    }
    product as u8
}

fn rs_datamatrix(data: &[u8], ecc_count: usize) -> Vec<u8> {
    let mut generator = vec![0u8; ecc_count + 1];
    generator[0] = 1;
    let mut root = 2u8;
    for degree in 0..ecc_count {
        for index in (0..=degree).rev() {
            generator[index + 1] ^= gf301_multiply(generator[index], root);
        }
        root = gf301_multiply(root, 2);
    }
    let mut remainder = vec![0u8; ecc_count];
    for &byte in data {
        let factor = byte ^ remainder[0];
        remainder.rotate_left(1);
        remainder[ecc_count - 1] = 0;
        for index in 0..ecc_count {
            remainder[index] ^= gf301_multiply(generator[index + 1], factor);
        }
    }
    remainder
}

fn place_datamatrix_utah(codewords: &[u8], rows: usize, columns: usize) -> Vec<bool> {
    let mut grid = vec![false; rows * columns];
    let mut assigned = vec![false; rows * columns];
    let total_rows = rows as isize;
    let total_columns = columns as isize;

    let set_module = |grid: &mut [bool], assigned: &mut [bool], row: isize, column: isize, byte: u8, bit: u8| {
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
        grid[target_row * columns + target_column] = ((byte >> (7 - bit)) & 1) != 0;
        assigned[target_row * columns + target_column] = true;
    };

    let place_points = |grid: &mut [bool], assigned: &mut [bool], points: &[(isize, isize); 8], byte: u8| {
        for (bit, &(target_row, target_column)) in points.iter().enumerate() {
            set_module(grid, assigned, target_row, target_column, byte, bit as u8);
        }
    };

    let utah = |grid: &mut [bool], assigned: &mut [bool], row: isize, column: isize, byte: u8| {
        let offsets = [
            (row - 2, column - 2),
            (row - 2, column - 1),
            (row - 1, column - 2),
            (row - 1, column - 1),
            (row - 1, column),
            (row, column - 2),
            (row, column - 1),
            (row, column),
        ];
        place_points(grid, assigned, &offsets, byte);
    };

    let mut word_index = 0usize;
    let mut row = 4isize;
    let mut column = 0isize;
    let next_word = |index: &mut usize| -> u8 {
        let byte = codewords.get(*index).copied().unwrap_or(0);
        *index += 1;
        byte
    };

    while row < total_rows || column < total_columns {
        if row == total_rows && column == 0 {
            let byte = next_word(&mut word_index);
            place_points(
                &mut grid,
                &mut assigned,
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
                byte,
            );
        } else if row == total_rows - 2 && column == 0 && (total_columns % 4) != 0 {
            let byte = next_word(&mut word_index);
            place_points(
                &mut grid,
                &mut assigned,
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
                byte,
            );
        } else if row == total_rows - 2 && column == 0 && (total_columns % 8) == 4 {
            let byte = next_word(&mut word_index);
            place_points(
                &mut grid,
                &mut assigned,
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
                byte,
            );
        } else if row == total_rows + 4 && column == 2 && (total_columns % 8) == 0 {
            let byte = next_word(&mut word_index);
            place_points(
                &mut grid,
                &mut assigned,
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
                byte,
            );
        }

        while row >= 0 && column < total_columns {
            if row < total_rows && column >= 0 && !assigned[row as usize * columns + column as usize] {
                let byte = next_word(&mut word_index);
                utah(&mut grid, &mut assigned, row, column, byte);
            }
            row -= 2;
            column += 2;
        }
        row += 1;
        column += 3;

        while row < total_rows && column >= 0 {
            if row >= 0 && column < total_columns && !assigned[row as usize * columns + column as usize] {
                let byte = next_word(&mut word_index);
                utah(&mut grid, &mut assigned, row, column, byte);
            }
            row += 2;
            column -= 2;
        }
        row += 3;
        column += 1;
    }

    // Fill untouched bottom-right 2x2 corner cells with the fixed ECC 200 pattern.
    for row_index in 0..rows {
        for column_index in 0..columns {
            if !assigned[row_index * columns + column_index] {
                grid[row_index * columns + column_index] = (row_index + column_index).is_multiple_of(2);
            }
        }
    }
    grid
}
