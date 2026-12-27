//! `MPSMatrix` decompositions and solvers: Cholesky, LU with row exchanges, and triangular solves.
//!
//! Used by `super::register`. Uses `super::{arrays, kernel, matrix_kernels, states}`.
//!
//! The work is done in `f64` and follows the textbook algorithms. A decomposition writes an
//! `MPSMatrixDecompositionStatus` into the status buffer when one is given.
//!
//! Main parts, in order: the classes, the decompositions, the triangular solve, and the solvers built
//! on it.

use super::arrays::{self, Table};
use super::kernel::{kernel_class, start};
use super::matrix_kernels::{batch, keep_settings, settings};
use super::states;
use crate::apple::graphics::metal;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Id, Sel};

/// `MPSMatrixDecompositionStatus`.
const SUCCESS: i32 = 0;
const SINGULAR: i32 = -2;
const NOT_POSITIVE_DEFINITE: i32 = -3;

pub(super) fn register() {
    let unary = "MPSMatrixUnaryKernel";
    let cholesky = kernel_class("MPSMatrixDecompositionCholesky", unary, &[]);
    methods(
        cholesky,
        &[
            ("initWithDevice:lower:order:", init_cholesky as usize),
            (
                "encodeToCommandBuffer:sourceMatrix:resultMatrix:status:",
                decompose_cholesky as usize,
            ),
        ],
    );
    let elimination = kernel_class("MPSMatrixDecompositionLU", unary, &[]);
    methods(
        elimination,
        &[
            ("initWithDevice:rows:columns:", init_elimination as usize),
            (
                "encodeToCommandBuffer:sourceMatrix:resultMatrix:pivotIndices:status:",
                decompose_elimination as usize,
            ),
        ],
    );
    let binary = "MPSMatrixBinaryKernel";
    let triangular = kernel_class("MPSMatrixSolveTriangular", binary, &[]);
    methods(
        triangular,
        &[
            (
                "initWithDevice:right:upper:transpose:unit:order:numberOfRightHandSides:alpha:",
                init_triangular as usize,
            ),
            (
                "encodeToCommandBuffer:sourceMatrix:rightHandSideMatrix:solutionMatrix:",
                solve_triangular as usize,
            ),
        ],
    );
    let after_elimination = kernel_class("MPSMatrixSolveLU", binary, &[]);
    methods(
        after_elimination,
        &[
            (
                "initWithDevice:transpose:order:numberOfRightHandSides:",
                init_solve_elimination as usize,
            ),
            (
                "encodeToCommandBuffer:sourceMatrix:rightHandSideMatrix:pivotIndices:solutionMatrix:",
                solve_elimination as usize,
            ),
        ],
    );
    let after_cholesky = kernel_class("MPSMatrixSolveCholesky", binary, &[]);
    methods(
        after_cholesky,
        &[
            (
                "initWithDevice:upper:order:numberOfRightHandSides:",
                init_solve_cholesky as usize,
            ),
            (
                "encodeToCommandBuffer:sourceMatrix:rightHandSideMatrix:solutionMatrix:",
                solve_cholesky as usize,
            ),
        ],
    );
}

/// A matrix of `f64` numbers, row by row.
#[derive(Clone)]
struct Square {
    values: Vec<f64>,
    rows: usize,
    columns: usize,
}

impl Square {
    /// The `rows` by `columns` block of a matrix at a kernel's origin; what lies outside reads 0.
    fn read(table: &Table, matrix: usize, origin: (usize, usize), rows: usize, columns: usize) -> Square {
        let all = table.read(matrix);
        let values = (0..rows * columns)
            .map(|place| {
                let row = place / columns + origin.0;
                let column = place % columns + origin.1;
                if row < table.rows && column < table.columns {
                    f64::from(all[row * table.columns + column])
                } else {
                    0.0
                }
            })
            .collect();
        Square { values, rows, columns }
    }

    fn at(&self, row: usize, column: usize) -> f64 {
        self.values[row * self.columns + column]
    }

    fn set(&mut self, row: usize, column: usize, value: f64) {
        self.values[row * self.columns + column] = value;
    }

    fn write(&self, table: &Table, matrix: usize, origin: (usize, usize)) {
        let values: Vec<f32> = self.values.iter().map(|&value| value as f32).collect();
        table.write_block(matrix, origin.0, origin.1, &values, self.rows, self.columns);
    }

    fn turned(&self) -> Square {
        let values = (0..self.rows * self.columns)
            .map(|place| self.at(place % self.rows, place / self.rows))
            .collect();
        Square {
            values,
            rows: self.columns,
            columns: self.rows,
        }
    }
}

fn origin_of(kernel: Id, which: usize) -> (usize, usize) {
    let origin = settings(kernel).origins[which];
    (origin.x, origin.y)
}

fn write_status(buffer: Id, status: i32) {
    if buffer != 0 {
        metal::write_buffer_bytes(buffer, 0, &status.to_le_bytes());
    }
}

extern "C" fn init_cholesky(this: Id, _: Sel, device: Id, lower: u8, order: usize) -> Id {
    start(this, device);
    keep_settings(this, |settings| {
        settings.flags[0] = lower != 0;
        settings.sizes = [order, order, 0];
    });
    this
}

/// The lower triangle `L` with `L · Lᵀ` the matrix, from its lower triangle.
fn cholesky(matrix: &Square) -> Result<Square, i32> {
    let order = matrix.rows;
    let mut lower = Square {
        values: vec![0.0; order * order],
        rows: order,
        columns: order,
    };
    for column in 0..order {
        let rest: f64 = (0..column).map(|index| lower.at(column, index).powi(2)).sum();
        let pivot = matrix.at(column, column) - rest;
        if pivot.is_nan() || pivot <= 0.0 {
            return Err(NOT_POSITIVE_DEFINITE);
        }
        lower.set(column, column, pivot.sqrt());
        for row in column + 1..order {
            let rest: f64 = (0..column)
                .map(|index| lower.at(row, index) * lower.at(column, index))
                .sum();
            lower.set(row, column, (matrix.at(row, column) - rest) / pivot.sqrt());
        }
    }
    Ok(lower)
}

extern "C" fn decompose_cholesky(this: Id, _: Sel, command_buffer: Id, source: Id, result: Id, status: Id) {
    let found = settings(this);
    let [from, target] = [source, result].map(Table::of_matrix);
    let [origin, target_origin] = [origin_of(this, 0), origin_of(this, 2)];
    let range = batch(this, from.matrices);
    let mut writes = vec![target.buffer];
    writes.extend((status != 0).then_some(status));
    states::record(command_buffer, &[from.buffer], &writes, &[], move || {
        let lower = found.flags[0];
        let order = found.sizes[0];
        let mut outcome = SUCCESS;
        for matrix in range.clone() {
            let mut read = Square::read(&from, matrix, origin, order, order);
            // Work on the lower triangle; an upper one is its mirror.
            if !lower {
                read = read.turned();
            }
            match cholesky(&read) {
                Ok(factor) => {
                    let factor = if lower { factor } else { factor.turned() };
                    factor.write(&target, matrix, target_origin);
                }
                Err(failure) => outcome = failure,
            }
        }
        write_status(status, outcome);
    });
    arrays::note_read(source);
}

extern "C" fn init_elimination(this: Id, _: Sel, device: Id, rows: usize, columns: usize) -> Id {
    start(this, device);
    keep_settings(this, |settings| settings.sizes = [rows, columns, 0]);
    this
}

/// Gaussian elimination with the largest pivot: leaves `U` on and above the diagonal, `L` below it.
fn eliminate(matrix: &mut Square) -> (Vec<u32>, i32) {
    let steps = matrix.rows.min(matrix.columns);
    let mut pivots = Vec::with_capacity(steps);
    let mut status = SUCCESS;
    for step in 0..steps {
        let pivot = (step..matrix.rows)
            .max_by(|&first, &second| matrix.at(first, step).abs().total_cmp(&matrix.at(second, step).abs()))
            .unwrap_or(step);
        pivots.push(pivot as u32);
        if pivot != step {
            for column in 0..matrix.columns {
                let held = matrix.at(step, column);
                matrix.set(step, column, matrix.at(pivot, column));
                matrix.set(pivot, column, held);
            }
        }
        let divisor = matrix.at(step, step);
        if divisor == 0.0 {
            status = SINGULAR;
            continue;
        }
        for row in step + 1..matrix.rows {
            let factor = matrix.at(row, step) / divisor;
            matrix.set(row, step, factor);
            for column in step + 1..matrix.columns {
                matrix.set(row, column, matrix.at(row, column) - factor * matrix.at(step, column));
            }
        }
    }
    (pivots, status)
}

extern "C" fn decompose_elimination(
    this: Id,
    _: Sel,
    command_buffer: Id,
    source: Id,
    result: Id,
    pivot_indices: Id,
    status: Id,
) {
    let found = settings(this);
    let [from, target, exchanges] = [source, result, pivot_indices].map(Table::of_matrix);
    let [origin, target_origin] = [origin_of(this, 0), origin_of(this, 2)];
    let range = batch(this, from.matrices);
    let mut writes = vec![target.buffer, exchanges.buffer];
    writes.extend((status != 0).then_some(status));
    states::record(command_buffer, &[from.buffer], &writes, &[], move || {
        let [rows, columns, _] = found.sizes;
        let mut outcome = SUCCESS;
        for matrix in range.clone() {
            let mut read = Square::read(&from, matrix, origin, rows, columns);
            let (pivots, status) = eliminate(&mut read);
            if status != SUCCESS {
                outcome = status;
            }
            read.write(&target, matrix, target_origin);
            // The indices are whole numbers, written as such whatever their count.
            let size = arrays::element_size(exchanges.data_type);
            let bytes: Vec<u8> = pivots
                .iter()
                .flat_map(|pivot| pivot.to_le_bytes().into_iter().take(size))
                .collect();
            let at = exchanges.offset + matrix * exchanges.matrix_bytes;
            metal::write_buffer_bytes(exchanges.buffer, at, &bytes);
        }
        write_status(status, outcome);
    });
    arrays::note_read(source);
}

/// Which triangular system to solve.
#[derive(Clone, Copy)]
struct Triangle {
    upper: bool,
    transpose: bool,
    unit: bool,
}

/// Solves `op(A) · X = B`, one column of `B` at a time.
fn substitute(matrix: &Square, triangle: Triangle, right: &Square) -> Square {
    let order = matrix.rows;
    let used = |row: usize, column: usize| {
        if triangle.transpose {
            matrix.at(column, row)
        } else {
            matrix.at(row, column)
        }
    };
    // Transposing turns an upper triangle into a lower one.
    let upper = triangle.upper != triangle.transpose;
    let mut solved = right.clone();
    for column in 0..right.columns {
        for step in 0..order {
            let row = if upper { order - 1 - step } else { step };
            let known = if upper { row + 1..order } else { 0..row };
            let rest: f64 = known.map(|index| used(row, index) * solved.at(index, column)).sum();
            let value = solved.at(row, column) - rest;
            let divisor = if triangle.unit { 1.0 } else { used(row, row) };
            solved.set(row, column, value / divisor);
        }
    }
    solved
}

#[allow(clippy::too_many_arguments)]
extern "C" fn init_triangular(
    this: Id,
    _: Sel,
    device: Id,
    right: u8,
    upper: u8,
    transpose: u8,
    unit: u8,
    order: usize,
    sides: usize,
    alpha: f64,
) -> Id {
    start(this, device);
    keep_settings(this, |settings| {
        settings.flags = [right != 0, upper != 0, transpose != 0, unit != 0];
        settings.sizes = [order, sides, 0];
        settings.alpha = alpha;
    });
    this
}

/// The tables and origins of a solve: matrix, right-hand sides and solution.
#[derive(Clone, Copy)]
struct Solve {
    tables: [Table; 3],
    origins: [(usize, usize); 3],
    order: usize,
    sides: usize,
}

fn solve_of(this: Id, matrices: [Id; 3]) -> Solve {
    let [order, sides, _] = settings(this).sizes;
    Solve {
        tables: matrices.map(Table::of_matrix),
        origins: [origin_of(this, 0), origin_of(this, 1), origin_of(this, 2)],
        order,
        sides,
    }
}

extern "C" fn solve_triangular(this: Id, _: Sel, command_buffer: Id, source: Id, right: Id, solution: Id) {
    let found = settings(this);
    let solve = solve_of(this, [source, right, solution]);
    let range = batch(this, solve.tables[1].matrices);
    let reads = [solve.tables[0].buffer, solve.tables[1].buffer];
    states::record(command_buffer, &reads, &[solve.tables[2].buffer], &[], move || {
        let [from_right, upper, transpose, unit] = found.flags;
        let Solve {
            tables: [matrix, sides_table, target],
            origins,
            order,
            sides,
        } = solve;
        for index in range.clone() {
            let shared = index.min(matrix.matrices.saturating_sub(1));
            let triangle_values = Square::read(&matrix, shared, origins[0], order, order);
            // `X · op(A) = B` is `op(A)ᵀ · Xᵀ = Bᵀ`.
            let mut right = if from_right {
                Square::read(&sides_table, index, origins[1], sides, order).turned()
            } else {
                Square::read(&sides_table, index, origins[1], order, sides)
            };
            right.values.iter_mut().for_each(|value| *value *= found.alpha);
            let triangle = Triangle {
                upper,
                transpose: transpose != from_right,
                unit,
            };
            let mut solved = substitute(&triangle_values, triangle, &right);
            if from_right {
                solved = solved.turned();
            }
            solved.write(&target, index, origins[2]);
        }
    });
    arrays::note_read(source);
}

extern "C" fn init_solve_elimination(this: Id, _: Sel, device: Id, transpose: u8, order: usize, sides: usize) -> Id {
    start(this, device);
    keep_settings(this, |settings| {
        settings.flags[0] = transpose != 0;
        settings.sizes = [order, sides, 0];
    });
    this
}

extern "C" fn solve_elimination(
    this: Id,
    _: Sel,
    command_buffer: Id,
    source: Id,
    right: Id,
    pivot_indices: Id,
    solution: Id,
) {
    let found = settings(this);
    let solve = solve_of(this, [source, right, solution]);
    let exchanges = Table::of_matrix(pivot_indices);
    let range = batch(this, solve.tables[1].matrices);
    let reads = [solve.tables[0].buffer, solve.tables[1].buffer, exchanges.buffer];
    states::record(command_buffer, &reads, &[solve.tables[2].buffer], &[], move || {
        let Solve {
            tables: [matrix, sides_table, target],
            origins,
            order,
            sides,
        } = solve;
        let transpose = found.flags[0];
        let size = arrays::element_size(exchanges.data_type).min(4);
        for index in range.clone() {
            let shared = index.min(matrix.matrices.saturating_sub(1));
            let factors = Square::read(&matrix, shared, origins[0], order, order);
            let mut right = Square::read(&sides_table, index, origins[1], order, sides);
            let pivots: Vec<usize> = (0..order)
                .map(|step| {
                    let mut bytes = [0u8; 4];
                    let at = exchanges.offset + shared * exchanges.matrix_bytes + step * size;
                    metal::read_buffer_bytes(exchanges.buffer, at, &mut bytes[..size]);
                    (u32::from_le_bytes(bytes) as usize).min(order.saturating_sub(1))
                })
                .collect();
            let exchange = |values: &mut Square, step: usize, other: usize| {
                for column in 0..values.columns {
                    let held = values.at(step, column);
                    values.set(step, column, values.at(other, column));
                    values.set(other, column, held);
                }
            };
            let lower = Triangle {
                upper: false,
                transpose,
                unit: true,
            };
            let upper = Triangle {
                upper: true,
                transpose,
                unit: false,
            };
            let solved = if transpose {
                // `Aᵀ = Uᵀ · Lᵀ · P`: solve with both, then undo the exchanges backwards.
                let halfway = substitute(&factors, upper, &right);
                let mut solved = substitute(&factors, lower, &halfway);
                for (step, &other) in pivots.iter().enumerate().rev() {
                    exchange(&mut solved, step, other);
                }
                solved
            } else {
                for (step, &other) in pivots.iter().enumerate() {
                    exchange(&mut right, step, other);
                }
                substitute(&factors, upper, &substitute(&factors, lower, &right))
            };
            solved.write(&target, index, origins[2]);
        }
    });
    arrays::note_read(source);
}

extern "C" fn init_solve_cholesky(this: Id, _: Sel, device: Id, upper: u8, order: usize, sides: usize) -> Id {
    start(this, device);
    keep_settings(this, |settings| {
        settings.flags[0] = upper != 0;
        settings.sizes = [order, sides, 0];
    });
    this
}

extern "C" fn solve_cholesky(this: Id, _: Sel, command_buffer: Id, source: Id, right: Id, solution: Id) {
    let upper = settings(this).flags[0];
    let solve = solve_of(this, [source, right, solution]);
    let range = batch(this, solve.tables[1].matrices);
    let reads = [solve.tables[0].buffer, solve.tables[1].buffer];
    states::record(command_buffer, &reads, &[solve.tables[2].buffer], &[], move || {
        let Solve {
            tables: [matrix, sides_table, target],
            origins,
            order,
            sides,
        } = solve;
        for index in range.clone() {
            let shared = index.min(matrix.matrices.saturating_sub(1));
            let factor = Square::read(&matrix, shared, origins[0], order, order);
            let right = Square::read(&sides_table, index, origins[1], order, sides);
            // `A = L · Lᵀ`, or `Uᵀ · U` for an upper factor.
            let step = |transpose| Triangle {
                upper,
                transpose,
                unit: false,
            };
            let halfway = substitute(&factor, step(upper), &right);
            substitute(&factor, step(!upper), &halfway).write(&target, index, origins[2]);
        }
    });
    arrays::note_read(source);
}
