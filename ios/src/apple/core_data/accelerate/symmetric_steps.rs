//! Symmetric eigenvalues and vectors the way LAPACK's `syev` finds them.
//!
//! Used by `super::eigen`. Uses `super::reflections` and `super::lapack_dense`.
//!
//! The matrix is brought to three diagonals by reflections (`sytd2`), then solved by the implicit QL
//! and QR steps of `steqr`, so each vector has the sign LAPACK gives it.
//!
//! Main parts, in order: the three diagonals, the 2 by 2 block, one QL or QR run, and `eigen_steps`.

use super::lapack_dense::Dense;
use super::reflections::{reflect_columns, reflect_rows, reflection, rotation, turn_columns, Precision};

/// QL and QR steps allowed per eigenvalue before giving up.
const MOST_STEPS_EACH: usize = 30;

/// Reduces a full symmetric matrix to diagonal and off-diagonal, answering the orthogonal matrix used.
fn three_diagonals(mut matrix: Dense, upper: bool) -> (Vec<f64>, Vec<f64>, Dense) {
    let size = matrix.rows;
    let mut orthogonal = Dense::identity(size);
    let mut off = vec![0.0; size];
    for step in 0..size.saturating_sub(1) {
        // The upper triangle is reduced from its last column, the lower from its first.
        let (index, first, (beta, tau, vector)) = if upper {
            let index = size - 2 - step;
            let column = matrix.column(index + 1);
            // The reflector's leading 1 belongs at the end here.
            let (beta, tau, mut vector) = reflection(column[index], &column[..index]);
            vector.rotate_left(1);
            (index, 0, (beta, tau, vector))
        } else {
            let column = matrix.column(step);
            (step, step + 1, reflection(column[step + 1], &column[step + 2..]))
        };
        off[index] = beta;
        reflect_rows(&mut matrix, &vector, tau, first, 0..size);
        reflect_columns(&mut matrix, &vector, tau, first, 0..size);
        reflect_columns(&mut orthogonal, &vector, tau, first, 0..size);
    }
    let diagonal = (0..size).map(|index| matrix[(index, index)]).collect();
    (diagonal, off, orthogonal)
}

/// LAPACK's `laev2`: both eigenvalues of `[[top, link], [link, bottom]]` and the rotation of the first.
fn pair(top: f64, link: f64, bottom: f64) -> (f64, f64, f64, f64) {
    let (sum, difference, twice) = (top + bottom, top - bottom, link + link);
    let (larger, smaller) = if top.abs() > bottom.abs() {
        (top, bottom)
    } else {
        (bottom, top)
    };
    let root = difference.hypot(twice);
    let (first, second, first_sign) = if sum < 0.0 {
        let first = 0.5 * (sum - root);
        (first, (larger / first) * smaller - (link / first) * link, -1)
    } else if sum > 0.0 {
        let first = 0.5 * (sum + root);
        (first, (larger / first) * smaller - (link / first) * link, 1)
    } else {
        (0.5 * root, -0.5 * root, 1)
    };
    let (turn, second_sign) = if difference >= 0.0 {
        (difference + root, 1)
    } else {
        (difference - root, -1)
    };
    let (mut cosine, mut sine) = if turn.abs() > twice.abs() {
        let ratio = -twice / turn;
        let sine = 1.0 / ratio.hypot(1.0);
        (ratio * sine, sine)
    } else if twice == 0.0 {
        (1.0, 0.0)
    } else {
        let ratio = -turn / twice;
        let cosine = 1.0 / ratio.hypot(1.0);
        (cosine, ratio * cosine)
    };
    if first_sign == second_sign {
        (cosine, sine) = (-sine, cosine);
    }
    (first, second, cosine, sine)
}

/// The tridiagonal matrix being solved and the vectors gathered so far.
struct Tridiagonal {
    values: Vec<f64>,
    off: Vec<f64>,
    vectors: Dense,
    precision: Precision,
    steps: usize,
}

impl Tridiagonal {
    fn negligible(&self, between: usize) -> bool {
        let rounding = self.precision.rounding();
        self.off[between] * self.off[between]
            <= rounding * rounding * self.values[between].abs() * self.values[between + 1].abs()
                + self.precision.smallest
    }

    fn solve_pair(&mut self, low: usize) {
        let (first, second, cosine, sine) = pair(self.values[low], self.off[low], self.values[low + 1]);
        turn_columns(&mut self.vectors, low, low + 1, cosine, sine);
        self.values[low] = first;
        self.values[low + 1] = second;
        self.off[low] = 0.0;
    }

    /// Settles eigenvalues from `low` upwards to `end`; false when the step budget runs out.
    fn run_downward(&mut self, mut low: usize, end: usize) -> bool {
        while low <= end {
            let mut split = low;
            while split < end && !self.negligible(split) {
                split += 1;
            }
            if split < end {
                self.off[split] = 0.0;
            }
            if split == low {
                low += 1;
                continue;
            }
            if split == low + 1 {
                self.solve_pair(low);
                low += 2;
                continue;
            }
            if self.steps == MOST_STEPS_EACH * self.values.len() {
                return false;
            }
            self.steps += 1;
            let mut shift = self.values[low];
            let start = (self.values[low + 1] - shift) / (2.0 * self.off[low]);
            let mut chase = self.values[split] - shift + self.off[low] / (start + start.hypot(1.0).copysign(start));
            let (mut sine, mut cosine) = (1.0, 1.0);
            shift = 0.0;
            for index in (low..split).rev() {
                let (bulge, kept) = (sine * self.off[index], cosine * self.off[index]);
                let length;
                (cosine, sine, length) = rotation(chase, bulge);
                if index != split - 1 {
                    self.off[index + 1] = length;
                }
                let lower = self.values[index + 1] - shift;
                let radius = (self.values[index] - lower) * sine + 2.0 * cosine * kept;
                shift = sine * radius;
                self.values[index + 1] = lower + shift;
                chase = cosine * radius - kept;
                turn_columns(&mut self.vectors, index, index + 1, cosine, -sine);
            }
            self.values[low] -= shift;
            self.off[low] = chase;
        }
        true
    }

    /// The same from `high` downwards to `end`.
    fn run_upward(&mut self, mut high: usize, end: usize) -> bool {
        loop {
            let mut split = high;
            while split > end && !self.negligible(split - 1) {
                split -= 1;
            }
            if split > end {
                self.off[split - 1] = 0.0;
            }
            let settled = if split == high {
                1
            } else if split + 1 == high {
                self.solve_pair(high - 1);
                2
            } else {
                0
            };
            if settled > 0 {
                if high < end + settled {
                    return true;
                }
                high -= settled;
                continue;
            }
            if self.steps == MOST_STEPS_EACH * self.values.len() {
                return false;
            }
            self.steps += 1;
            let mut shift = self.values[high];
            let start = (self.values[high - 1] - shift) / (2.0 * self.off[high - 1]);
            let mut chase =
                self.values[split] - shift + self.off[high - 1] / (start + start.hypot(1.0).copysign(start));
            let (mut sine, mut cosine) = (1.0, 1.0);
            shift = 0.0;
            for index in split..high {
                let (bulge, kept) = (sine * self.off[index], cosine * self.off[index]);
                let length;
                (cosine, sine, length) = rotation(chase, bulge);
                if index != split {
                    self.off[index - 1] = length;
                }
                let upper = self.values[index] - shift;
                let radius = (self.values[index + 1] - upper) * sine + 2.0 * cosine * kept;
                shift = sine * radius;
                self.values[index] = upper + shift;
                chase = cosine * radius - kept;
                turn_columns(&mut self.vectors, index, index + 1, cosine, sine);
            }
            self.values[high] -= shift;
            self.off[high - 1] = chase;
        }
    }

    /// Solves every unreduced block; false when one would not settle.
    fn solve(&mut self) -> bool {
        let size = self.values.len();
        let mut first = 0;
        while first < size {
            if first > 0 {
                self.off[first - 1] = 0.0;
            }
            let mut last = first;
            while last + 1 < size && self.off[last] != 0.0 {
                let near = self.values[last].abs().sqrt() * self.values[last + 1].abs().sqrt();
                if self.off[last].abs() <= near * self.precision.rounding() {
                    self.off[last] = 0.0;
                    break;
                }
                last += 1;
            }
            let (mut low, mut high) = (first, last);
            first = last + 1;
            if low == high {
                continue;
            }
            // Start from the end with the smaller value.
            if self.values[high].abs() < self.values[low].abs() {
                (low, high) = (high, low);
            }
            let settled = if high > low {
                self.run_downward(low, high)
            } else {
                self.run_upward(low, high)
            };
            if !settled {
                return false;
            }
        }
        true
    }
}

/// Rising eigenvalues of the matrix whose named triangle is given, their vectors, and whether it settled.
pub(super) fn eigen_steps(mut matrix: Dense, upper: bool, precision: Precision) -> (Vec<f64>, Dense, bool) {
    let size = matrix.rows;
    for column in 0..size {
        for row in 0..column {
            if upper {
                matrix[(column, row)] = matrix[(row, column)];
            } else {
                matrix[(row, column)] = matrix[(column, row)];
            }
        }
    }
    let (values, off, vectors) = three_diagonals(matrix, upper);
    let mut work = Tridiagonal {
        values,
        off,
        vectors,
        precision,
        steps: 0,
    };
    let settled = work.solve();
    // Selection sort, as LAPACK orders them.
    for place in 0..size.saturating_sub(1) {
        let mut least = place;
        for other in place + 1..size {
            if work.values[other] < work.values[least] {
                least = other;
            }
        }
        if least != place {
            work.values.swap(place, least);
            for row in 0..size {
                let held = work.vectors[(row, place)];
                work.vectors[(row, place)] = work.vectors[(row, least)];
                work.vectors[(row, least)] = held;
            }
        }
    }
    (work.values, work.vectors, settled)
}
