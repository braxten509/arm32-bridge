//! LAPACK's `bdsqr`: the QR sweeps that turn a bidiagonal matrix into its singular values.
//!
//! Used by `super::bidiagonal_steps`. Uses `super::reflections` and `super::lapack_dense`.
//!
//! Sweeps run toward the smaller end, with no shift where a shift would lose small values, exactly as
//! reference LAPACK chooses, because every rotation decides signs of the vectors.
//!
//! Main parts, in order: the 2 by 2 cases (`las2`, `lasv2`), the four sweeps, then `diagonalize`.

use super::lapack_dense::Dense;
use super::reflections::{rotation, turn_columns, turn_rows, Precision};

/// Sweeps allowed for each pair of values before giving up.
const MOST_SWEEPS: usize = 6;

/// `value`'s size with the sign of `sign`.
fn signed(value: f64, sign: f64) -> f64 {
    value.abs().copysign(sign)
}

fn unit(sign: f64) -> f64 {
    signed(1.0, sign)
}

/// The smaller singular value of `[[upper, corner], [0, lower]]`.
fn smaller_value(upper: f64, corner: f64, lower: f64) -> f64 {
    let (first, middle, last) = (upper.abs(), corner.abs(), lower.abs());
    let (low, high) = (first.min(last), first.max(last));
    if low == 0.0 {
        return 0.0;
    }
    let (sum, gap) = (1.0 + low / high, (high - low) / high);
    if middle < high {
        let share = (middle / high) * (middle / high);
        return low * (2.0 / ((sum * sum + share).sqrt() + (gap * gap + share).sqrt()));
    }
    let share = high / middle;
    if share == 0.0 {
        return (low * high) / middle;
    }
    let factor = 1.0 / ((1.0 + (sum * share).powi(2)).sqrt() + (1.0 + (gap * share).powi(2)).sqrt());
    2.0 * (low * factor) * share
}

/// Both singular values of `[[upper, corner], [0, lower]]` with the rotations of its two sides.
struct PairValues {
    smaller: f64,
    larger: f64,
    right: (f64, f64),
    left: (f64, f64),
}

/// LAPACK's `lasv2`.
fn pair_values(upper: f64, corner: f64, lower: f64, rounding: f64) -> PairValues {
    let swapped = lower.abs() > upper.abs();
    let (top, bottom) = if swapped { (lower, upper) } else { (upper, lower) };
    let (top_size, bottom_size) = (top.abs(), bottom.abs());
    let size = corner.abs();
    // Which of the three entries is largest decides the signs at the end.
    let mut largest = if swapped { 3 } else { 1 };
    let (mut smaller, mut larger) = (bottom_size, top_size);
    let (mut left_cosine, mut left_sine, mut right_cosine, mut right_sine) = (1.0, 0.0, 1.0, 0.0);
    if size != 0.0 {
        let mut ordinary = true;
        if size > top_size {
            largest = 2;
            if top_size / size < rounding {
                ordinary = false;
                larger = size;
                smaller = if bottom_size > 1.0 {
                    top_size / (size / bottom_size)
                } else {
                    (top_size / size) * bottom_size
                };
                left_cosine = 1.0;
                left_sine = bottom / corner;
                right_sine = 1.0;
                right_cosine = top / corner;
            }
        }
        if ordinary {
            let gap = top_size - bottom_size;
            let share = if gap == top_size { 1.0 } else { gap / top_size };
            let slope = corner / top;
            let mut turn = 2.0 - share;
            let square = slope * slope;
            let first = (turn * turn + square).sqrt();
            let second = if share == 0.0 {
                slope.abs()
            } else {
                (share * share + square).sqrt()
            };
            let mean = 0.5 * (first + second);
            smaller = bottom_size / mean;
            larger = top_size * mean;
            turn = if square != 0.0 {
                (slope / (first + turn) + slope / (second + share)) * (1.0 + mean)
            } else if share == 0.0 {
                signed(2.0, top) * unit(corner)
            } else {
                corner / signed(gap, top) + slope / turn
            };
            let length = (turn * turn + 4.0).sqrt();
            right_cosine = 2.0 / length;
            right_sine = turn / length;
            left_cosine = (right_cosine + right_sine * slope) / mean;
            left_sine = (bottom / top) * right_sine / mean;
        }
    }
    let (left, right) = if swapped {
        ((right_sine, right_cosine), (left_sine, left_cosine))
    } else {
        ((left_cosine, left_sine), (right_cosine, right_sine))
    };
    let sign = match largest {
        1 => unit(right.0) * unit(left.0) * unit(upper),
        2 => unit(right.1) * unit(left.0) * unit(corner),
        _ => unit(right.1) * unit(left.1) * unit(lower),
    };
    PairValues {
        smaller: signed(smaller, sign * unit(upper) * unit(lower)),
        larger: signed(larger, sign),
        right,
        left,
    }
}

/// A rotation of rows or columns `index` and `index + 1`.
type Step = (usize, f64, f64);

/// The bidiagonal matrix of one unreduced block and the rotations its last sweep made.
struct Sweep<'a> {
    diagonal: &'a mut [f64],
    off: &'a mut [f64],
    low: usize,
    high: usize,
}

impl Sweep<'_> {
    /// A sweep without shift from `low` down to `high`; answers the rotations of `VT` and of `U`.
    fn unshifted_downward(&mut self) -> (Vec<Step>, Vec<Step>) {
        let (mut rows, mut columns) = (Vec::new(), Vec::new());
        let (mut cosine, mut previous_cosine, mut previous_sine) = (1.0, 1.0, 0.0);
        for index in self.low..self.high {
            let (first, sine, length) = rotation(self.diagonal[index] * cosine, self.off[index]);
            cosine = first;
            if index > self.low {
                self.off[index - 1] = previous_sine * length;
            }
            let (next, turn, kept) = rotation(previous_cosine * length, self.diagonal[index + 1] * sine);
            (previous_cosine, previous_sine, self.diagonal[index]) = (next, turn, kept);
            rows.push((index, cosine, sine));
            columns.push((index, previous_cosine, previous_sine));
        }
        let last = self.diagonal[self.high] * cosine;
        self.diagonal[self.high] = last * previous_cosine;
        self.off[self.high - 1] = last * previous_sine;
        (rows, columns)
    }

    fn unshifted_upward(&mut self) -> (Vec<Step>, Vec<Step>) {
        let (mut first_side, mut second_side) = (Vec::new(), Vec::new());
        let (mut cosine, mut previous_cosine, mut previous_sine) = (1.0, 1.0, 0.0);
        for index in (self.low + 1..=self.high).rev() {
            let (first, sine, length) = rotation(self.diagonal[index] * cosine, self.off[index - 1]);
            cosine = first;
            if index < self.high {
                self.off[index] = previous_sine * length;
            }
            let (next, turn, kept) = rotation(previous_cosine * length, self.diagonal[index - 1] * sine);
            (previous_cosine, previous_sine, self.diagonal[index]) = (next, turn, kept);
            first_side.push((index - 1, cosine, -sine));
            second_side.push((index - 1, previous_cosine, -previous_sine));
        }
        let last = self.diagonal[self.low] * cosine;
        self.diagonal[self.low] = last * previous_cosine;
        self.off[self.low] = last * previous_sine;
        (second_side, first_side)
    }

    fn shifted_downward(&mut self, shift: f64) -> (Vec<Step>, Vec<Step>) {
        let (mut rows, mut columns) = (Vec::new(), Vec::new());
        let start = self.diagonal[self.low];
        let mut first = (start.abs() - shift) * (unit(start) + shift / start);
        let mut second = self.off[self.low];
        for index in self.low..self.high {
            let (cosine, sine, length) = rotation(first, second);
            if index > self.low {
                self.off[index - 1] = length;
            }
            first = cosine * self.diagonal[index] + sine * self.off[index];
            self.off[index] = cosine * self.off[index] - sine * self.diagonal[index];
            second = sine * self.diagonal[index + 1];
            self.diagonal[index + 1] *= cosine;
            rows.push((index, cosine, sine));
            let (cosine, sine, length) = rotation(first, second);
            self.diagonal[index] = length;
            first = cosine * self.off[index] + sine * self.diagonal[index + 1];
            self.diagonal[index + 1] = cosine * self.diagonal[index + 1] - sine * self.off[index];
            if index < self.high - 1 {
                second = sine * self.off[index + 1];
                self.off[index + 1] *= cosine;
            }
            columns.push((index, cosine, sine));
        }
        self.off[self.high - 1] = first;
        (rows, columns)
    }

    fn shifted_upward(&mut self, shift: f64) -> (Vec<Step>, Vec<Step>) {
        let (mut first_side, mut second_side) = (Vec::new(), Vec::new());
        let start = self.diagonal[self.high];
        let mut first = (start.abs() - shift) * (unit(start) + shift / start);
        let mut second = self.off[self.high - 1];
        for index in (self.low + 1..=self.high).rev() {
            let (cosine, sine, length) = rotation(first, second);
            if index < self.high {
                self.off[index] = length;
            }
            first = cosine * self.diagonal[index] + sine * self.off[index - 1];
            self.off[index - 1] = cosine * self.off[index - 1] - sine * self.diagonal[index];
            second = sine * self.diagonal[index - 1];
            self.diagonal[index - 1] *= cosine;
            first_side.push((index - 1, cosine, -sine));
            let (cosine, sine, length) = rotation(first, second);
            self.diagonal[index] = length;
            first = cosine * self.off[index - 1] + sine * self.diagonal[index - 1];
            self.diagonal[index - 1] = cosine * self.diagonal[index - 1] - sine * self.off[index - 1];
            if index > self.low + 1 {
                second = sine * self.off[index - 2];
                self.off[index - 2] *= cosine;
            }
            second_side.push((index - 1, cosine, -sine));
        }
        self.off[self.low] = first;
        (second_side, first_side)
    }

    /// Looks for a negligible link inside the block; answers the smallest value estimate, or none
    /// after cutting the block there.
    fn smallest_estimate(&mut self, downward: bool, tolerance: f64) -> Option<f64> {
        let (mut index, end) = if downward {
            (self.low, self.high)
        } else {
            (self.high, self.low)
        };
        let mut estimate = self.diagonal[index].abs();
        let mut smallest = estimate;
        while index != end {
            let (link, next) = if downward {
                (index, index + 1)
            } else {
                (index - 1, index - 1)
            };
            if self.off[link].abs() <= tolerance * estimate {
                self.off[link] = 0.0;
                return None;
            }
            estimate = self.diagonal[next].abs() * (estimate / (estimate + self.off[link].abs()));
            smallest = smallest.min(estimate);
            index = next;
        }
        Some(smallest)
    }
}

/// How small a link must be to count as zero, and the relative tolerance of the sweeps.
fn tolerances(diagonal: &[f64], off: &[f64], precision: Precision) -> (f64, f64) {
    let size = diagonal.len();
    let rounding = precision.rounding();
    let tolerance = rounding.powf(-0.125).clamp(10.0, 100.0) * rounding;
    let mut estimate = diagonal[0].abs();
    let mut smallest = estimate;
    for index in 1..size {
        if smallest == 0.0 {
            break;
        }
        estimate = diagonal[index].abs() * (estimate / (estimate + off[index - 1].abs()));
        smallest = smallest.min(estimate);
    }
    let floor = (MOST_SWEEPS * size * size) as f64 * precision.smallest;
    ((tolerance * smallest / (size as f64).sqrt()).max(floor), tolerance)
}

/// Makes every value positive and sorts them falling, carrying the vectors along.
fn ordered(diagonal: &mut [f64], left: &mut Dense, right: &mut Dense) {
    let size = diagonal.len();
    for (index, value) in diagonal.iter_mut().enumerate() {
        if *value < 0.0 {
            *value = -*value;
            for column in 0..right.columns {
                right[(index, column)] = -right[(index, column)];
            }
        }
    }
    for last in (1..size).rev() {
        let mut least = 0;
        for index in 1..=last {
            if diagonal[index] <= diagonal[least] {
                least = index;
            }
        }
        if least != last {
            diagonal.swap(least, last);
            right.swap_rows(least, last);
            for row in 0..left.rows {
                let held = left[(row, least)];
                left[(row, least)] = left[(row, last)];
                left[(row, last)] = held;
            }
        }
    }
}

/// Diagonalizes the upper bidiagonal matrix (`off[i]` sits right of `diagonal[i]`), turning the
/// columns of `left` and the rows of `right` with it; false when it would not settle.
pub(super) fn diagonalize(
    diagonal: &mut [f64],
    off: &mut [f64],
    left: &mut Dense,
    right: &mut Dense,
    precision: Precision,
) -> bool {
    let size = diagonal.len();
    let rounding = precision.rounding();
    let (threshold, tolerance) = tolerances(diagonal, off, precision);
    let mut spent = 0;
    let mut previous: Option<(usize, usize)> = None;
    let mut downward = true;
    let mut high = size - 1;
    while high > 0 {
        if spent > MOST_SWEEPS * size * size {
            return false;
        }
        let mut largest = diagonal[high].abs();
        let mut low = 0;
        let mut split = None;
        for index in (0..high).rev() {
            if off[index].abs() <= threshold {
                split = Some(index);
                break;
            }
            largest = largest.max(diagonal[index].abs()).max(off[index].abs());
        }
        if let Some(index) = split {
            off[index] = 0.0;
            if index == high - 1 {
                high -= 1;
                continue;
            }
            low = index + 1;
        }
        if low == high - 1 {
            let pair = pair_values(diagonal[high - 1], off[high - 1], diagonal[high], rounding);
            diagonal[high - 1] = pair.larger;
            off[high - 1] = 0.0;
            diagonal[high] = pair.smaller;
            turn_rows(right, high - 1, high, pair.right.0, pair.right.1);
            turn_columns(left, high - 1, high, pair.left.0, pair.left.1);
            high = high.saturating_sub(2);
            continue;
        }
        // A new block chooses its direction: chase from the larger end.
        if previous.is_none_or(|(old_low, old_high)| low > old_high || high < old_low) {
            downward = diagonal[low].abs() >= diagonal[high].abs();
        }
        let (end_link, end_value) = if downward {
            (high - 1, diagonal[high])
        } else {
            (low, diagonal[low])
        };
        if off[end_link].abs() <= tolerance * end_value.abs() {
            off[end_link] = 0.0;
            continue;
        }
        let mut sweep = Sweep {
            diagonal: &mut *diagonal,
            off: &mut *off,
            low,
            high,
        };
        let Some(smallest) = sweep.smallest_estimate(downward, tolerance) else {
            continue;
        };
        previous = Some((low, high));
        let mut shift = 0.0;
        if size as f64 * tolerance * (smallest / largest) > rounding.max(0.01 * tolerance) {
            let start;
            (start, shift) = if downward {
                let block = smaller_value(sweep.diagonal[high - 1], sweep.off[high - 1], sweep.diagonal[high]);
                (sweep.diagonal[low].abs(), block)
            } else {
                let block = smaller_value(sweep.diagonal[low], sweep.off[low], sweep.diagonal[low + 1]);
                (sweep.diagonal[high].abs(), block)
            };
            if start > 0.0 && (shift / start) * (shift / start) < rounding {
                shift = 0.0;
            }
        }
        spent += high - low;
        let (row_turns, column_turns) = match (shift == 0.0, downward) {
            (true, true) => sweep.unshifted_downward(),
            (true, false) => sweep.unshifted_upward(),
            (false, true) => sweep.shifted_downward(shift),
            (false, false) => sweep.shifted_upward(shift),
        };
        for (index, cosine, sine) in row_turns {
            turn_rows(right, index, index + 1, cosine, sine);
        }
        for (index, cosine, sine) in column_turns {
            turn_columns(left, index, index + 1, cosine, sine);
        }
        let link = if downward { high - 1 } else { low };
        if off[link].abs() <= threshold {
            off[link] = 0.0;
        }
    }
    ordered(diagonal, left, right);
    true
}
