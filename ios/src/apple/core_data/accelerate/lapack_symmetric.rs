//! LAPACK's symmetric systems that need not be positive: Bunch-Kaufman factoring, solving, and both at once.
//!
//! Used by `super::register`. Uses `super::lapack_dense` and `super::samples`.
//!
//! The factoring is `A = L D L^T` (or `U D U^T`) with `D` made of 1 by 1 and 2 by 2 blocks, as the reference
//! LAPACK (modified BSD licence) describes it, pivot numbers included: a positive number names the row swapped
//! with a 1 by 1 block, and the same negative number twice names the row swapped with a 2 by 2 block.
//!
//! Only the triangle named is read or written. The upper case is the lower one with rows and columns counted
//! from the far end, so both are worked here as a lower one.
//!
//! Main parts, in order: moving between the caller's triangle and the lower one, the factoring, the solve, the
//! C routines and `register`.

use super::lapack_dense::{integer, legal, letter, report, routine, workspace_ends_call, Dense, BLOCK_SIZE};
use super::samples::Real;
use crate::loader::symbols::Registry;

// ----- The caller's triangle -----

/// Where row or column `index` of the lower form lies in the caller's matrix, and the other way round.
fn place(index: usize, size: usize, upper: bool) -> usize {
    if upper {
        size - 1 - index
    } else {
        index
    }
}

unsafe fn read_triangle<T: Real>(matrix: *const T, leading: usize, size: usize, upper: bool) -> Dense {
    let mut lower = Dense::zero(size, size);
    for column in 0..size {
        for row in column..size {
            let at = place(column, size, upper) * leading + place(row, size, upper);
            lower[(row, column)] = matrix.add(at).read_unaligned().double();
        }
    }
    lower
}

unsafe fn write_triangle<T: Real>(lower: &Dense, matrix: *mut T, leading: usize, upper: bool) {
    let size = lower.rows;
    for column in 0..size {
        for row in column..size {
            let at = place(column, size, upper) * leading + place(row, size, upper);
            matrix.add(at).write_unaligned(T::from_double(lower[(row, column)]));
        }
    }
}

/// Pivot numbers moved between the caller's counting and the lower form's. A number out of range is held inside.
fn turn_pivots(pivots: &[i32], upper: bool) -> Vec<i32> {
    let size = pivots.len();
    (0..size)
        .map(|index| {
            let value = pivots[place(index, size, upper)];
            let partner = (value.unsigned_abs() as usize).clamp(1, size) - 1;
            value.signum() * (place(partner, size, upper) as i32 + 1)
        })
        .collect()
}

/// Puts the rows of the right sides in the order of the lower form, or back.
fn turn_rows(right: &mut Dense, upper: bool) {
    if upper {
        for row in 0..right.rows / 2 {
            right.swap_rows(row, right.rows - 1 - row);
        }
    }
}

// ----- The factoring -----

fn exchange(matrix: &mut Dense, first: (usize, usize), second: (usize, usize)) {
    let held = matrix[first];
    matrix[first] = matrix[second];
    matrix[second] = held;
}

/// The row below the diagonal of `step` with the largest entry, and its size. Of equals the first counts in the
/// caller's order, which is the last here when the caller's triangle is the upper one.
fn largest_below(lower: &Dense, step: usize, upper: bool) -> (usize, f64) {
    let mut found = (step, 0.0);
    for row in step + 1..lower.rows {
        let value = lower[(row, step)].abs();
        if row == step + 1 || value > found.1 || (upper && value == found.1) {
            found = (row, value);
        }
    }
    found
}

/// Chooses the block at `step`: the row to swap in, and the block's width (1 or 2).
fn choose_block(lower: &Dense, step: usize, far: usize, column_largest: f64) -> (usize, usize) {
    // The bound that keeps growth smallest, (1 + root 17) / 8.
    let balance = (1.0 + 17.0f64.sqrt()) / 8.0;
    let diagonal = lower[(step, step)].abs();
    if diagonal >= balance * column_largest {
        return (step, 1);
    }
    let along_row = (step..far).map(|column| lower[(far, column)].abs());
    let below = (far + 1..lower.rows).map(|row| lower[(row, far)].abs());
    let row_largest = along_row.chain(below).fold(0.0, f64::max);
    if diagonal >= balance * column_largest * (column_largest / row_largest) {
        (step, 1)
    } else if lower[(far, far)].abs() >= balance * row_largest {
        (far, 1)
    } else {
        (far, 2)
    }
}

/// Swaps row and column `last` of the part still to factor with row and column `chosen`.
fn interchange(lower: &mut Dense, step: usize, last: usize, chosen: usize) {
    for row in chosen + 1..lower.rows {
        exchange(lower, (row, last), (row, chosen));
    }
    for between in last + 1..chosen {
        exchange(lower, (between, last), (chosen, between));
    }
    exchange(lower, (last, last), (chosen, chosen));
    if last > step {
        exchange(lower, (step + 1, step), (chosen, step));
    }
}

/// Takes a 1 by 1 block out of what is left.
fn clear_single(lower: &mut Dense, step: usize) {
    let size = lower.rows;
    let reciprocal = 1.0 / lower[(step, step)];
    for column in step + 1..size {
        let scaled = -reciprocal * lower[(column, step)];
        for row in column..size {
            lower[(row, column)] += lower[(row, step)] * scaled;
        }
    }
    for row in step + 1..size {
        lower[(row, step)] *= reciprocal;
    }
}

/// Takes a 2 by 2 block out of what is left.
fn clear_pair(lower: &mut Dense, step: usize) {
    let size = lower.rows;
    if step + 2 >= size {
        return;
    }
    let link = lower[(step + 1, step)];
    let first = lower[(step + 1, step + 1)] / link;
    let second = lower[(step, step)] / link;
    let scale = (1.0 / (first * second - 1.0)) / link;
    for column in step + 2..size {
        let left = scale * (first * lower[(column, step)] - lower[(column, step + 1)]);
        let right = scale * (second * lower[(column, step + 1)] - lower[(column, step)]);
        for row in column..size {
            lower[(row, column)] = lower[(row, column)] - lower[(row, step)] * left - lower[(row, step + 1)] * right;
        }
        lower[(column, step)] = left;
        lower[(column, step + 1)] = right;
    }
}

/// Factors the lower form in place. Answers its pivot numbers and LAPACK's `info`: 0, or the caller's number
/// (from 1) of the first block that is exactly zero.
fn factor(lower: &mut Dense, upper: bool) -> (Vec<i32>, i32) {
    let size = lower.rows;
    let mut pivots = vec![0i32; size];
    let mut singular = 0;
    let mut step = 0;
    while step < size {
        let (far, column_largest) = largest_below(lower, step, upper);
        let diagonal = lower[(step, step)].abs();
        let (mut chosen, mut width) = (step, 1);
        if diagonal.max(column_largest) == 0.0 || diagonal.is_nan() {
            if singular == 0 {
                singular = place(step, size, upper) as i32 + 1;
            }
        } else {
            (chosen, width) = choose_block(lower, step, far, column_largest);
            let last = step + width - 1;
            if chosen != last {
                interchange(lower, step, last, chosen);
            }
            if width == 1 {
                clear_single(lower, step);
            } else {
                clear_pair(lower, step);
            }
        }
        let number = chosen as i32 + 1;
        pivots[step..step + width].fill(if width == 1 { number } else { -number });
        step += width;
    }
    (pivots, singular)
}

// ----- The solve -----

/// Divides the two rows of `right` that start at `step` by their 2 by 2 block.
fn divide_pair(lower: &Dense, step: usize, right: &mut Dense, column: usize) {
    let link = lower[(step + 1, step)];
    let first = lower[(step, step)] / link;
    let second = lower[(step + 1, step + 1)] / link;
    let determinant = first * second - 1.0;
    let top = right[(step, column)] / link;
    let bottom = right[(step + 1, column)] / link;
    right[(step, column)] = (second * top - bottom) / determinant;
    right[(step + 1, column)] = (first * bottom - top) / determinant;
}

/// Solves with a factoring, all in the lower form.
fn solve(lower: &Dense, pivots: &[i32], right: &mut Dense) {
    let size = lower.rows;
    let partner = |step: usize| (pivots[step].unsigned_abs() as usize).clamp(1, size) - 1;
    let mut step = 0;
    while step < size {
        let width = if pivots[step] > 0 || step + 1 == size { 1 } else { 2 };
        right.swap_rows(step + width - 1, partner(step));
        for column in 0..right.columns {
            for row in step + width..size {
                for used in step..step + width {
                    right[(row, column)] -= lower[(row, used)] * right[(used, column)];
                }
            }
            if width == 1 {
                right[(step, column)] *= 1.0 / lower[(step, step)];
            } else {
                divide_pair(lower, step, right, column);
            }
        }
        step += width;
    }
    let mut end = size;
    while end > 0 {
        let step = end - 1;
        let width = if pivots[step] > 0 || step == 0 { 1 } else { 2 };
        for column in 0..right.columns {
            for used in end - width..end {
                let sum: f64 = (end..size).map(|row| lower[(row, used)] * right[(row, column)]).sum();
                right[(used, column)] -= sum;
            }
        }
        right.swap_rows(step, partner(step));
        end -= width;
    }
}

/// Factors the caller's triangle in place and writes the pivot numbers. Answers the lower form, its pivot
/// numbers and `info`.
unsafe fn factor_in_place<T: Real>(
    matrix: *mut T,
    leading: usize,
    size: usize,
    upper: bool,
    pivots: *mut i32,
) -> (Dense, Vec<i32>, i32) {
    let mut lower = read_triangle(matrix, leading, size, upper);
    let (found, singular) = factor(&mut lower, upper);
    write_triangle(&lower, matrix, leading, upper);
    for (index, value) in turn_pivots(&found, upper).into_iter().enumerate() {
        pivots.add(index).write_unaligned(value);
    }
    (lower, found, singular)
}

/// Solves the caller's right sides in place.
unsafe fn solve_in_place<T: Real>(
    lower: &Dense,
    pivots: &[i32],
    right: *mut T,
    leading: usize,
    count: usize,
    upper: bool,
) {
    let mut values = Dense::read(right, leading, lower.rows, count);
    turn_rows(&mut values, upper);
    solve(lower, pivots, &mut values);
    turn_rows(&mut values, upper);
    values.write(right, leading);
}

// ----- The routines -----

extern "C" fn symmetric_factor<T: Real>(
    uplo: *const u8,
    width: *const i32,
    matrix: *mut T,
    lda: *const i32,
    pivots: *mut i32,
    work: *mut T,
    lwork: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (triangle, size, leading) = (letter(uplo), integer(width), integer(lda));
        let tests = [
            (1, matches!(triangle, b'U' | b'L')),
            (2, size >= 0),
            (4, leading >= size.max(1)),
        ];
        if !legal(info, &tests) {
            return 0;
        }
        let best = size as usize * BLOCK_SIZE as usize;
        if workspace_ends_call(work, lwork, info, 7, 1, best) || size == 0 {
            return 0;
        }
        let upper = triangle == b'U';
        let (_, _, singular) = factor_in_place(matrix, leading as usize, size as usize, upper, pivots);
        report(info, singular);
    }
    0
}

extern "C" fn symmetric_solve_factored<T: Real>(
    uplo: *const u8,
    width: *const i32,
    nrhs: *const i32,
    matrix: *const T,
    lda: *const i32,
    pivots: *const i32,
    right: *mut T,
    ldb: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (triangle, size, count) = (letter(uplo), integer(width), integer(nrhs));
        let (leading, right_leading) = (integer(lda), integer(ldb));
        let tests = [
            (1, matches!(triangle, b'U' | b'L')),
            (2, size >= 0),
            (3, count >= 0),
            (5, leading >= size.max(1)),
            (8, right_leading >= size.max(1)),
        ];
        if !legal(info, &tests) || size == 0 || count == 0 {
            return 0;
        }
        let (upper, size) = (triangle == b'U', size as usize);
        let lower = read_triangle(matrix, leading as usize, size, upper);
        let pivots = turn_pivots(std::slice::from_raw_parts(pivots, size), upper);
        solve_in_place(&lower, &pivots, right, right_leading as usize, count as usize, upper);
    }
    0
}

extern "C" fn symmetric_solve<T: Real>(
    uplo: *const u8,
    width: *const i32,
    nrhs: *const i32,
    matrix: *mut T,
    lda: *const i32,
    pivots: *mut i32,
    right: *mut T,
    ldb: *const i32,
    work: *mut T,
    lwork: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (triangle, size, count) = (letter(uplo), integer(width), integer(nrhs));
        let (leading, right_leading) = (integer(lda), integer(ldb));
        let tests = [
            (1, matches!(triangle, b'U' | b'L')),
            (2, size >= 0),
            (3, count >= 0),
            (5, leading >= size.max(1)),
            (8, right_leading >= size.max(1)),
        ];
        if !legal(info, &tests) {
            return 0;
        }
        let best = size as usize * BLOCK_SIZE as usize;
        if workspace_ends_call(work, lwork, info, 10, 1, best) || size == 0 {
            return 0;
        }
        let upper = triangle == b'U';
        let (lower, found, singular) = factor_in_place(matrix, leading as usize, size as usize, upper, pivots);
        report(info, singular);
        if singular == 0 && count > 0 {
            solve_in_place(&lower, &found, right, right_leading as usize, count as usize, upper);
        }
    }
    0
}

/// Registers the symmetric system routines.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! precision {
        ($($letter:literal => $kind:ty),*) => {$(
            routine(registry, concat!($letter, "sytrf"), symmetric_factor::<$kind> as usize);
            routine(registry, concat!($letter, "sytrs"), symmetric_solve_factored::<$kind> as usize);
            routine(registry, concat!($letter, "sysv"), symmetric_solve::<$kind> as usize);
        )*};
    }
    precision!("s" => f32, "d" => f64);
}
