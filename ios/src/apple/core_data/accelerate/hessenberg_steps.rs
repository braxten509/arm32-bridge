//! The Schur form of a general matrix, the way LAPACK's `geev` reaches it.
//!
//! Used by `super::eigen_general`. Uses `super::reflections` and `super::lapack_dense`.
//!
//! The matrix is balanced (`gebal`), brought to Hessenberg form (`gehd2`) and then to quasi-triangular
//! form by the double-shift QR steps of `lahqr`, so eigenvectors come out with LAPACK's signs.
//!
//! Main parts, in order: balancing, the Hessenberg form, the standard form of a 2 by 2 block, one
//! double-shift sweep, and `schur_steps`.

use super::lapack_dense::Dense;
use super::reflections::{reflect_columns, reflect_rows, reflection, turn_columns, Precision};

/// The factor balancing scales by, and how much a scaling must gain to be worth it.
const SCALE_STEP: f64 = 2.0;
const WORTHWHILE: f64 = 0.95;
/// QR sweeps allowed per eigenvalue (at least for ten).
const MOST_SWEEPS_EACH: usize = 30;
const FEWEST_COUNTED: usize = 10;
/// The two sweeps that use a made-up shift to break a cycle, and its two constants.
const FIRST_ODD_SWEEP: usize = 10;
const SECOND_ODD_SWEEP: usize = 20;
const ODD_SHIFT_SHARE: f64 = 0.75;
const ODD_SHIFT_PRODUCT: f64 = -0.4375;

/// What balancing did: rows `first..=last` take part; `scale` holds factors there and, outside,
/// the row each one was swapped with.
pub(super) struct Balance {
    first: usize,
    last: usize,
    scale: Vec<f64>,
}

/// Exchanges index `from` with `to` in the part of the matrix still being balanced.
fn exchange(matrix: &mut Dense, from: usize, to: usize, first: usize, last: usize) {
    if from == to {
        return;
    }
    for row in 0..=last {
        let held = matrix[(row, from)];
        matrix[(row, from)] = matrix[(row, to)];
        matrix[(row, to)] = held;
    }
    for column in first..matrix.columns {
        let held = matrix[(from, column)];
        matrix[(from, column)] = matrix[(to, column)];
        matrix[(to, column)] = held;
    }
}

/// Moves rows and columns that already show an eigenvalue out of the way.
fn isolate(matrix: &mut Dense, scale: &mut [f64]) -> (usize, usize) {
    let size = matrix.rows;
    let (mut first, mut last) = (0, size - 1);
    // Rows with nothing off the diagonal go to the bottom.
    while let Some(row) = (0..=last)
        .rev()
        .find(|&row| (0..=last).all(|column| column == row || matrix[(row, column)] == 0.0))
    {
        scale[last] = row as f64;
        exchange(matrix, row, last, first, last);
        if last == 0 {
            return (0, 0);
        }
        last -= 1;
    }
    // Columns with nothing off the diagonal go to the left.
    while first < last {
        let empty =
            (first..=last).find(|&column| (first..=last).all(|row| row == column || matrix[(row, column)] == 0.0));
        let Some(column) = empty else {
            break;
        };
        scale[first] = column as f64;
        exchange(matrix, column, first, first, last);
        first += 1;
    }
    (first, last)
}

/// LAPACK's `gebal` with both permuting and scaling.
fn balance(matrix: &mut Dense, precision: Precision) -> Balance {
    let size = matrix.rows;
    let mut scale = vec![1.0; size];
    let (first, last) = isolate(matrix, &mut scale);
    for factor in &mut scale[first..=last] {
        *factor = 1.0;
    }
    let low_limit = precision.smallest / precision.ulp * SCALE_STEP;
    let high_limit = 1.0 / low_limit;
    let mut changed = first < last;
    while changed {
        changed = false;
        for index in first..=last {
            let others = (first..=last).filter(|&other| other != index);
            let mut column: f64 = others.clone().map(|other| matrix[(other, index)].abs()).sum();
            let mut row: f64 = others.map(|other| matrix[(index, other)].abs()).sum();
            let mut column_peak = (0..=last).fold(0.0f64, |peak, other| peak.max(matrix[(other, index)].abs()));
            let mut row_peak = (first..size).fold(0.0f64, |peak, other| peak.max(matrix[(index, other)].abs()));
            if column == 0.0 || row == 0.0 || !(column + row).is_finite() {
                continue;
            }
            let before = column + row;
            let mut factor = 1.0_f64;
            let mut goal = row / SCALE_STEP;
            while column < goal
                && factor.max(column).max(column_peak) < high_limit
                && row.min(goal).min(row_peak) > low_limit
            {
                factor *= SCALE_STEP;
                column *= SCALE_STEP;
                column_peak *= SCALE_STEP;
                row /= SCALE_STEP;
                goal /= SCALE_STEP;
                row_peak /= SCALE_STEP;
            }
            goal = column / SCALE_STEP;
            while goal >= row
                && row.max(row_peak) < high_limit
                && factor.min(column).min(goal).min(column_peak) > low_limit
            {
                factor /= SCALE_STEP;
                column /= SCALE_STEP;
                goal /= SCALE_STEP;
                column_peak /= SCALE_STEP;
                row *= SCALE_STEP;
                row_peak *= SCALE_STEP;
            }
            if column + row >= WORTHWHILE * before {
                continue;
            }
            scale[index] *= factor;
            changed = true;
            for other in first..size {
                matrix[(index, other)] /= factor;
            }
            for other in 0..=last {
                matrix[(other, index)] *= factor;
            }
        }
    }
    Balance { first, last, scale }
}

impl Balance {
    /// The factor LAPACK's `gebak` puts on a row of the eigenvectors (left ones take its inverse).
    pub(super) fn factor(&self, row: usize, left: bool) -> f64 {
        if self.first == self.last || !(self.first..=self.last).contains(&row) {
            1.0
        } else if left {
            1.0 / self.scale[row]
        } else {
            self.scale[row]
        }
    }

    /// The exchanges to apply to the rows of the eigenvectors, in order.
    pub(super) fn exchanges(&self) -> Vec<(usize, usize)> {
        let size = self.scale.len();
        let below = (0..self.first).rev();
        let above = self.last + 1..size;
        below
            .chain(above)
            .map(|index| (index, self.scale[index] as usize))
            .filter(|(index, other)| index != other)
            .collect()
    }
}

/// Hessenberg form of rows `first..=last`, with the orthogonal matrix that made it.
fn hessenberg(matrix: &mut Dense, first: usize, last: usize) -> Dense {
    let size = matrix.rows;
    let mut orthogonal = Dense::identity(size);
    for step in first..last.saturating_sub(1) {
        let column = matrix.column(step);
        let (beta, tau, vector) = reflection(column[step + 1], &column[step + 2..=last]);
        reflect_columns(matrix, &vector, tau, step + 1, 0..last + 1);
        reflect_rows(matrix, &vector, tau, step + 1, step + 1..size);
        reflect_columns(&mut orthogonal, &vector, tau, step + 1, 0..size);
        matrix[(step + 1, step)] = beta;
        for row in step + 2..=last {
            matrix[(row, step)] = 0.0;
        }
    }
    orthogonal
}

/// LAPACK's `lanv2`: the rotation that brings the 2 by 2 block at `low` to standard form.
fn standard_block(matrix: &mut Dense, low: usize, precision: Precision) -> (f64, f64) {
    let high = low + 1;
    let (mut top_left, mut top_right) = (matrix[(low, low)], matrix[(low, high)]);
    let (mut bottom_left, mut bottom_right) = (matrix[(high, low)], matrix[(high, high)]);
    let (mut cosine, mut sine) = (1.0, 0.0);
    let sign = |value: f64| 1.0f64.copysign(value);
    if bottom_left != 0.0 {
        if top_right == 0.0 {
            (cosine, sine) = (0.0, 1.0);
            (top_left, top_right, bottom_left, bottom_right) = (bottom_right, -bottom_left, 0.0, top_left);
        } else if top_left - bottom_right != 0.0 || sign(top_right) == sign(bottom_left) {
            let difference = top_left - bottom_right;
            let mut half = 0.5 * difference;
            let big = top_right.abs().max(bottom_left.abs());
            let small = top_right.abs().min(bottom_left.abs()) * sign(top_right) * sign(bottom_left);
            let size = half.abs().max(big);
            let mut under = half / size * half + big / size * small;
            if under >= 4.0 * precision.ulp {
                // Two real eigenvalues: make the block triangular.
                under = half + (size.sqrt() * under.sqrt()).copysign(half);
                top_left = bottom_right + under;
                bottom_right -= big / under * small;
                let length = bottom_left.hypot(under);
                (cosine, sine) = (under / length, bottom_left / length);
                top_right -= bottom_left;
                bottom_left = 0.0;
            } else {
                let sum = top_right + bottom_left;
                let length = sum.hypot(difference);
                cosine = (0.5 * (1.0 + sum.abs() / length)).sqrt();
                sine = -(half / (length * cosine)) * sign(sum);
                // The block turned from the right, then from the left.
                let (first, second) = (
                    top_left * cosine + top_right * sine,
                    -top_left * sine + top_right * cosine,
                );
                let (third, fourth) = (
                    bottom_left * cosine + bottom_right * sine,
                    -bottom_left * sine + bottom_right * cosine,
                );
                (top_left, top_right) = (first * cosine + third * sine, second * cosine + fourth * sine);
                (bottom_left, bottom_right) = (-first * sine + third * cosine, -second * sine + fourth * cosine);
                let middle = 0.5 * (top_left + bottom_right);
                (top_left, bottom_right) = (middle, middle);
                if bottom_left != 0.0 && top_right == 0.0 {
                    (top_right, bottom_left) = (-bottom_left, 0.0);
                    (cosine, sine) = (-sine, cosine);
                } else if bottom_left != 0.0 && sign(top_right) == sign(bottom_left) {
                    let (above, below) = (top_right.abs().sqrt(), bottom_left.abs().sqrt());
                    half = (above * below).copysign(bottom_left);
                    let inverse = 1.0 / (top_right + bottom_left).abs().sqrt();
                    top_left = middle + half;
                    bottom_right = middle - half;
                    top_right -= bottom_left;
                    bottom_left = 0.0;
                    let (other_cosine, other_sine) = (above * inverse, below * inverse);
                    (cosine, sine) = (
                        cosine * other_cosine - sine * other_sine,
                        cosine * other_sine + sine * other_cosine,
                    );
                }
            }
        }
    }
    matrix[(low, low)] = top_left;
    matrix[(low, high)] = top_right;
    matrix[(high, low)] = bottom_left;
    matrix[(high, high)] = bottom_right;
    (cosine, sine)
}

/// The two shifts of a sweep, as `(real, imaginary)` pairs.
fn shifts(matrix: &Dense, low: usize, high: usize, sweep: usize) -> [(f64, f64); 2] {
    // The 2 by 2 block whose eigenvalues are the shifts.
    let mut block = if sweep == FIRST_ODD_SWEEP || sweep == SECOND_ODD_SWEEP {
        let (size, corner) = if sweep == FIRST_ODD_SWEEP {
            let size = matrix[(low + 1, low)].abs() + matrix[(low + 2, low + 1)].abs();
            (size, matrix[(low, low)])
        } else {
            let size = matrix[(high, high - 1)].abs() + matrix[(high - 1, high - 2)].abs();
            (size, matrix[(high, high)])
        };
        let both = ODD_SHIFT_SHARE * size + corner;
        [both, ODD_SHIFT_PRODUCT * size, size, both]
    } else {
        [
            matrix[(high - 1, high - 1)],
            matrix[(high - 1, high)],
            matrix[(high, high - 1)],
            matrix[(high, high)],
        ]
    };
    let size: f64 = block.iter().map(|value| value.abs()).sum();
    if size == 0.0 {
        return [(0.0, 0.0); 2];
    }
    for value in &mut block {
        *value /= size;
    }
    let [top_left, top_right, bottom_left, bottom_right] = block;
    let trace = (top_left + bottom_right) / 2.0;
    let determinant = (top_left - trace) * (bottom_right - trace) - top_right * bottom_left;
    let root = determinant.abs().sqrt();
    if determinant >= 0.0 {
        return [(trace * size, root * size), (trace * size, -root * size)];
    }
    let (first, second) = (trace + root, trace - root);
    let nearest = if (first - bottom_right).abs() <= (second - bottom_right).abs() {
        first
    } else {
        second
    };
    [(nearest * size, 0.0); 2]
}

/// One double-shift QR sweep over the block `low..=high`, gathering it into `vectors`.
fn sweep(matrix: &mut Dense, vectors: &mut Dense, low: usize, high: usize, count: usize, precision: Precision) {
    let size = matrix.rows;
    let [(first_real, first_imaginary), (second_real, second_imaginary)] = shifts(matrix, low, high, count);
    // Start as low as two small links in a row allow.
    let mut start = high - 2;
    let mut leading;
    loop {
        let below = matrix[(start + 1, start)];
        let diagonal = matrix[(start, start)];
        let spread = (diagonal - second_real).abs() + second_imaginary.abs() + below.abs();
        let scaled = below / spread;
        leading = vec![
            scaled * matrix[(start, start + 1)] + (diagonal - first_real) * ((diagonal - second_real) / spread)
                - first_imaginary * (second_imaginary / spread),
            scaled * (diagonal + matrix[(start + 1, start + 1)] - first_real - second_real),
            scaled * matrix[(start + 2, start + 1)],
        ];
        let total: f64 = leading.iter().map(|value| value.abs()).sum();
        for value in &mut leading {
            *value /= total;
        }
        if start == low {
            break;
        }
        let link = matrix[(start, start - 1)].abs() * (leading[1].abs() + leading[2].abs());
        let near = matrix[(start - 1, start - 1)].abs() + diagonal.abs() + matrix[(start + 1, start + 1)].abs();
        if link <= precision.ulp * leading[0].abs() * near {
            break;
        }
        start -= 1;
    }
    for step in start..high {
        let width = 3.min(high - step + 1);
        if step > start {
            leading = (0..width).map(|offset| matrix[(step + offset, step - 1)]).collect();
        }
        let (beta, tau, vector) = reflection(leading[0], &leading[1..width]);
        if step > start {
            matrix[(step, step - 1)] = beta;
            for offset in 1..width {
                matrix[(step + offset, step - 1)] = 0.0;
            }
        } else if start > low {
            matrix[(step, step - 1)] *= 1.0 - tau;
        }
        reflect_rows(matrix, &vector, tau, step, step..size);
        reflect_columns(matrix, &vector, tau, step, 0..(step + 3).min(high) + 1);
        reflect_columns(vectors, &vector, tau, step, 0..size);
    }
}

/// Where the unreduced block ending at `high` begins.
fn block_start(matrix: &Dense, first: usize, high: usize, last: usize, precision: Precision) -> usize {
    let small = precision.smallest * ((last - first + 1) as f64 / precision.ulp);
    let mut row = high;
    while row > first {
        let link = matrix[(row, row - 1)].abs();
        if link <= small {
            break;
        }
        let mut near = matrix[(row - 1, row - 1)].abs() + matrix[(row, row)].abs();
        if near == 0.0 {
            if row >= first + 2 {
                near += matrix[(row - 1, row - 2)].abs();
            }
            if row < last {
                near += matrix[(row + 1, row)].abs();
            }
        }
        if link <= precision.ulp * near {
            let above = matrix[(row - 1, row)].abs();
            let gap = (matrix[(row - 1, row - 1)] - matrix[(row, row)]).abs();
            let (big, little) = (link.max(above), link.min(above));
            let corner = matrix[(row, row)].abs();
            let (wide, narrow) = (corner.max(gap), corner.min(gap));
            let total = wide + big;
            if little * (big / total) <= small.max(precision.ulp * (narrow * (wide / total))) {
                break;
            }
        }
        row -= 1;
    }
    row
}

/// The Schur form of a balanced matrix.
pub(super) struct Schur {
    /// Quasi-triangular: 2 by 2 blocks hold complex pairs.
    pub(super) triangle: Dense,
    pub(super) vectors: Dense,
    /// Each eigenvalue as `(real, imaginary)`, in diagonal order.
    pub(super) values: Vec<(f64, f64)>,
    pub(super) balance: Balance,
    /// How many eigenvalues did not settle.
    pub(super) unsettled: usize,
}

/// Balances `matrix` and brings it to Schur form.
pub(super) fn schur_steps(mut matrix: Dense, precision: Precision) -> Schur {
    let size = matrix.rows;
    let balance = balance(&mut matrix, precision);
    let (first, last) = (balance.first, balance.last);
    let mut vectors = hessenberg(&mut matrix, first, last);
    let mut values: Vec<(f64, f64)> = (0..size).map(|index| (matrix[(index, index)], 0.0)).collect();
    let limit = MOST_SWEEPS_EACH * FEWEST_COUNTED.max(last - first + 1);
    // Eigenvalues settle from the bottom; `end` counts those still open.
    let mut end = last + 1;
    let mut unsettled = 0;
    while end > first {
        let high = end - 1;
        let mut count = 0;
        let low = loop {
            let low = block_start(&matrix, first, high, last, precision);
            if low > first {
                matrix[(low, low - 1)] = 0.0;
            }
            if low + 1 >= high {
                break Some(low);
            }
            if count > limit {
                break None;
            }
            sweep(&mut matrix, &mut vectors, low, high, count, precision);
            count += 1;
        };
        let Some(low) = low else {
            unsettled = high + 1;
            break;
        };
        if low == high {
            values[high] = (matrix[(high, high)], 0.0);
        } else {
            let (cosine, sine) = standard_block(&mut matrix, low, precision);
            let (upper, lower) = (matrix[(low, high)], matrix[(high, low)]);
            let imaginary = upper.abs().sqrt() * lower.abs().sqrt();
            values[low] = (matrix[(low, low)], imaginary);
            values[high] = (matrix[(high, high)], -imaginary);
            // The same rotation outside the block, then in the gathered vectors.
            for column in high + 1..size {
                let (one, other) = (matrix[(low, column)], matrix[(high, column)]);
                matrix[(low, column)] = cosine * one + sine * other;
                matrix[(high, column)] = cosine * other - sine * one;
            }
            for row in 0..low {
                let (one, other) = (matrix[(row, low)], matrix[(row, high)]);
                matrix[(row, low)] = cosine * one + sine * other;
                matrix[(row, high)] = cosine * other - sine * one;
            }
            turn_columns(&mut vectors, low, high, cosine, sine);
        }
        end = low;
    }
    Schur {
        triangle: matrix,
        vectors,
        values,
        balance,
        unsettled,
    }
}
