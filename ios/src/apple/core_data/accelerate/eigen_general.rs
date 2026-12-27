//! LAPACK's nonsymmetric eigenvalue problem `geev`, through the complex Schur form.
//!
//! Used by `super::register`. Uses `super::lapack_dense` and `super::samples`.
//!
//! The matrix goes to Hessenberg form and then to triangular form by shifted QR steps in complex
//! arithmetic; complex pairs are written back in LAPACK's real layout.
//!
//! Main parts, in order: the rotations, the Schur form, the eigenvectors, the `geev` entry point, and
//! `register`.

use super::lapack_dense::{asked_size, integer, legal, letter, report, routine, Dense};
use super::samples::{Complex, Real};
use crate::loader::symbols::Registry;

type Number = Complex<f64>;

/// QR steps allowed per eigenvalue before giving up.
const MOST_STEPS: usize = 60;
/// How small an imaginary part may be, against the matrix's size, to count as none.
const REAL_ENOUGH: f64 = 1e-10;

/// A square complex matrix stored row after row.
struct Square {
    size: usize,
    values: Vec<Number>,
}

impl Square {
    fn get(&self, row: usize, column: usize) -> Number {
        self.values[row * self.size + column]
    }

    fn set(&mut self, row: usize, column: usize, value: Number) {
        self.values[row * self.size + column] = value;
    }

    /// Replaces rows `first` and `first + 1` by the rotation of them.
    fn rotate_rows(&mut self, first: usize, turn: Turn, from_column: usize) {
        for column in from_column..self.size {
            let (one, other) = (self.get(first, column), self.get(first + 1, column));
            self.set(first, column, one.scaled(turn.cosine) + turn.sine * other);
            self.set(
                first + 1,
                column,
                other.scaled(turn.cosine) - turn.sine.conjugate() * one,
            );
        }
    }

    /// The same rotation applied on the right, conjugate transposed.
    fn rotate_columns(&mut self, first: usize, turn: Turn, rows: usize) {
        for row in 0..rows.min(self.size) {
            let (one, other) = (self.get(row, first), self.get(row, first + 1));
            self.set(row, first, one.scaled(turn.cosine) + turn.sine.conjugate() * other);
            self.set(row, first + 1, other.scaled(turn.cosine) - turn.sine * one);
        }
    }
}

#[derive(Clone, Copy)]
struct Turn {
    cosine: f64,
    sine: Number,
}

/// The rotation that sends `(first, second)` to `(length, 0)`.
fn turn_for(first: Number, second: Number) -> Turn {
    let (one, other) = (first.magnitude(), second.magnitude());
    if other == 0.0 {
        return Turn {
            cosine: 1.0,
            sine: Number::ZERO,
        };
    }
    if one == 0.0 {
        return Turn {
            cosine: 0.0,
            sine: second.conjugate().scaled(1.0 / other),
        };
    }
    let length = one.hypot(other);
    Turn {
        cosine: one / length,
        sine: (first.scaled(1.0 / one) * second.conjugate()).scaled(1.0 / length),
    }
}

/// The eigenvalue of the trailing 2 by 2 block nearest its last element.
fn shift_of(matrix: &Square, end: usize) -> Number {
    let (first, second) = (matrix.get(end - 1, end - 1), matrix.get(end - 1, end));
    let (third, fourth) = (matrix.get(end, end - 1), matrix.get(end, end));
    let half = (first - fourth).scaled(0.5);
    let under = half * half + second * third;
    let size = under.magnitude();
    let root = Number::new(
        ((size + under.real) / 2.0).max(0.0).sqrt(),
        ((size - under.real) / 2.0).max(0.0).sqrt().copysign(under.imaginary),
    );
    let mean = (first + fourth).scaled(0.5);
    let (plus, minus) = (mean + root, mean - root);
    if (plus - fourth).magnitude() < (minus - fourth).magnitude() {
        plus
    } else {
        minus
    }
}

/// Turns `matrix` into Schur form `Q^H A Q`, collecting `Q`; answers how many eigenvalues did not settle.
fn schur(matrix: &mut Square, vectors: &mut Square) -> usize {
    let size = matrix.size;
    // Hessenberg form first.
    for column in 0..size.saturating_sub(2) {
        for row in (column + 2..size).rev() {
            let turn = turn_for(matrix.get(row - 1, column), matrix.get(row, column));
            matrix.rotate_rows(row - 1, turn, column);
            matrix.rotate_columns(row - 1, turn, size);
            vectors.rotate_columns(row - 1, turn, size);
        }
    }
    let mut end = size.saturating_sub(1);
    let mut steps = 0;
    while end > 0 {
        let mut start = end;
        while start > 0 {
            let near = matrix.get(start, start).magnitude() + matrix.get(start - 1, start - 1).magnitude();
            if matrix.get(start, start - 1).magnitude() <= f64::EPSILON * near {
                matrix.set(start, start - 1, Number::ZERO);
                break;
            }
            start -= 1;
        }
        if start == end {
            end -= 1;
            steps = 0;
            continue;
        }
        steps += 1;
        if steps > MOST_STEPS {
            return end + 1;
        }
        let mut shift = shift_of(matrix, end);
        if steps % 12 == 0 {
            // An exceptional shift breaks a cycle.
            shift = matrix.get(end, end) + Number::new(matrix.get(end, end - 1).magnitude(), 0.0);
        }
        for step in start..=end {
            matrix.set(step, step, matrix.get(step, step) - shift);
        }
        let mut turns = Vec::with_capacity(end - start);
        for step in start..end {
            let turn = turn_for(matrix.get(step, step), matrix.get(step + 1, step));
            matrix.rotate_rows(step, turn, step);
            turns.push(turn);
        }
        for (step, turn) in (start..end).zip(turns) {
            matrix.rotate_columns(step, turn, step + 2);
            vectors.rotate_columns(step, turn, size);
        }
        for step in start..=end {
            matrix.set(step, step, matrix.get(step, step) + shift);
        }
    }
    0
}

/// `Q y` scaled to length one, its largest component made real.
fn finished(vectors: &Square, solution: &[Number]) -> Vec<Number> {
    let size = vectors.size;
    let mut result: Vec<Number> = (0..size)
        .map(|row| (0..size).fold(Number::ZERO, |sum, step| sum + vectors.get(row, step) * solution[step]))
        .collect();
    let largest = result
        .iter()
        .copied()
        .max_by(|one, two| one.power().total_cmp(&two.power()))
        .unwrap_or(Number::ZERO);
    let length = result.iter().map(|value| value.power()).sum::<f64>().sqrt();
    if length == 0.0 {
        return result;
    }
    let phase = if largest.magnitude() > 0.0 {
        largest.conjugate().scaled(1.0 / largest.magnitude())
    } else {
        Number::new(1.0, 0.0)
    };
    for value in &mut result {
        *value = (*value * phase).scaled(1.0 / length);
    }
    result
}

/// A divisor kept away from zero, for repeated eigenvalues.
fn guarded(value: Number, smallest: f64) -> Number {
    if value.magnitude() < smallest {
        Number::new(smallest, 0.0)
    } else {
        value
    }
}

/// The right (or left) eigenvector of eigenvalue `k` of the Schur form.
fn eigenvector(triangle: &Square, vectors: &Square, step: usize, left: bool, smallest: f64) -> Vec<Number> {
    let size = triangle.size;
    let value = triangle.get(step, step);
    let mut solution = vec![Number::ZERO; size];
    solution[step] = Number::new(1.0, 0.0);
    if !left {
        for i in (0..step).rev() {
            let sum = (i + 1..=step).fold(Number::ZERO, |sum, j| sum + triangle.get(i, j) * solution[j]);
            solution[i] = -sum / guarded(triangle.get(i, i) - value, smallest);
        }
    } else {
        for i in step + 1..size {
            let sum = (step..i).fold(Number::ZERO, |sum, j| {
                sum + solution[j].conjugate() * triangle.get(j, i)
            });
            solution[i] = (-sum / guarded(triangle.get(i, i) - value, smallest)).conjugate();
        }
    }
    finished(vectors, &solution)
}

/// Where each eigenvalue goes in LAPACK's arrays: real ones alone, complex ones as neighboring pairs.
fn paired(values: &[Number], smallest: f64) -> Vec<(usize, bool)> {
    let mut used = vec![false; values.len()];
    let mut order = Vec::new();
    for step in 0..values.len() {
        if used[step] {
            continue;
        }
        used[step] = true;
        if values[step].imaginary.abs() <= smallest {
            order.push((step, false));
            continue;
        }
        let mirror = values[step].conjugate();
        let partner = (0..values.len()).filter(|&other| !used[other]).min_by(|&one, &two| {
            (values[one] - mirror)
                .magnitude()
                .total_cmp(&(values[two] - mirror).magnitude())
        });
        match partner {
            Some(other) => {
                used[other] = true;
                let first = if values[step].imaginary > 0.0 { step } else { other };
                order.push((first, true));
            }
            None => order.push((step, false)),
        }
    }
    order
}

extern "C" fn general_eigen<T: Real>(
    jobvl: *const u8,
    jobvr: *const u8,
    width: *const i32,
    matrix: *mut T,
    lda: *const i32,
    real_parts: *mut T,
    imaginary_parts: *mut T,
    left: *mut T,
    ldvl: *const i32,
    right: *mut T,
    ldvr: *const i32,
    work: *mut T,
    lwork: *const i32,
    info: *mut i32,
) -> i32 {
    unsafe {
        let (want_left, want_right) = (letter(jobvl), letter(jobvr));
        let (size, leading) = (integer(width), integer(lda));
        let (left_leading, right_leading) = (integer(ldvl), integer(ldvr));
        let tests = [
            (1, matches!(want_left, b'N' | b'V')),
            (2, matches!(want_right, b'N' | b'V')),
            (3, size >= 0),
            (5, leading >= size.max(1)),
            (9, left_leading >= 1 && (want_left == b'N' || left_leading >= size)),
            (11, right_leading >= 1 && (want_right == b'N' || right_leading >= size)),
        ];
        if !legal(info, &tests) || asked_size(work, lwork, 4 * size.max(1) as usize) || size == 0 {
            return 0;
        }
        let size = size as usize;
        let source = Dense::read(matrix, leading as usize, size, size);
        let scale = source
            .values
            .iter()
            .fold(0.0f64, |largest, value| largest.max(value.abs()));
        let smallest = (scale * REAL_ENOUGH).max(f64::MIN_POSITIVE);
        let mut triangle = Square {
            size,
            values: (0..size * size)
                .map(|step| Number::new(source[(step / size, step % size)], 0.0))
                .collect(),
        };
        let mut vectors = Square {
            size,
            values: (0..size * size)
                .map(|step| Number::new(f64::from(u8::from(step / size == step % size)), 0.0))
                .collect(),
        };
        let unsettled = schur(&mut triangle, &mut vectors);
        report(info, unsettled as i32);
        if unsettled != 0 {
            return 0;
        }
        let values: Vec<Number> = (0..size).map(|step| triangle.get(step, step)).collect();
        let mut place = 0;
        for (step, pair) in paired(&values, smallest) {
            let value = values[step];
            real_parts.add(place).write_unaligned(T::from_double(value.real));
            let imaginary = if pair { value.imaginary } else { 0.0 };
            imaginary_parts.add(place).write_unaligned(T::from_double(imaginary));
            if pair {
                real_parts.add(place + 1).write_unaligned(T::from_double(value.real));
                imaginary_parts
                    .add(place + 1)
                    .write_unaligned(T::from_double(-imaginary));
            }
            for (wanted, is_left, output, output_leading) in [
                (want_left, true, left, left_leading),
                (want_right, false, right, right_leading),
            ] {
                if wanted != b'V' {
                    continue;
                }
                let vector = eigenvector(&triangle, &vectors, step, is_left, smallest);
                let column = output.add(place * output_leading as usize);
                for (row, part) in vector.iter().enumerate() {
                    column.add(row).write_unaligned(T::from_double(part.real));
                    if pair {
                        column
                            .add(output_leading as usize + row)
                            .write_unaligned(T::from_double(part.imaginary));
                    }
                }
            }
            place += if pair { 2 } else { 1 };
        }
    }
    0
}

/// Registers `sgeev` and `dgeev`.
pub(super) fn register(registry: &mut Registry) {
    routine(registry, "sgeev", general_eigen::<f32> as usize);
    routine(registry, "dgeev", general_eigen::<f64> as usize);
}
