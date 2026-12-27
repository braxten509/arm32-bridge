//! Eigenvectors from a Schur form, signed and scaled the way LAPACK's `geev` returns them.
//!
//! Used by `super::eigen_general`. Uses `super::hessenberg_steps`, `super::reflections`,
//! `super::lapack_dense` and `super::samples`.
//!
//! Each vector starts as LAPACK's `trevc` starts it, is solved out through the quasi-triangular
//! matrix, turned back to the given matrix, and given length one.
//!
//! Main parts, in order: solving one diagonal block, the two kinds of solution, and `eigenvector`.

use super::hessenberg_steps::Schur;
use super::lapack_dense::Dense;
use super::reflections::rotation;
use super::samples::Complex;

type Number = Complex<f64>;

/// A divisor kept away from zero, for repeated eigenvalues.
fn guarded(value: Number, smallest: f64) -> Number {
    if value.magnitude() < smallest {
        Number::new(smallest, 0.0)
    } else {
        value
    }
}

/// Solves the 1 by 1 or 2 by 2 block at `rows` of `(T - value)`, or its transpose, for the parts
/// of `solution` there, given the parts in `known`.
fn solve_block(
    triangle: &Dense,
    value: Number,
    rows: (usize, usize),
    known: std::ops::Range<usize>,
    transposed: bool,
    solution: &mut [Number],
    smallest: f64,
) {
    let entry = |row: usize, column: usize| {
        let real = if transposed {
            triangle[(column, row)]
        } else {
            triangle[(row, column)]
        };
        Number::new(real, 0.0)
    };
    let pull = |row: usize, solution: &[Number]| {
        known
            .clone()
            .fold(Number::ZERO, |sum, other| sum - entry(row, other) * solution[other])
    };
    let (first, last) = rows;
    if first == last {
        let right = pull(first, solution);
        solution[first] = right / guarded(entry(first, first) - value, smallest);
        return;
    }
    let (one, other) = (pull(first, solution), pull(last, solution));
    let (top_left, top_right) = (entry(first, first) - value, entry(first, last));
    let (bottom_left, bottom_right) = (entry(last, first), entry(last, last) - value);
    let determinant = guarded(top_left * bottom_right - top_right * bottom_left, smallest * smallest);
    solution[first] = (one * bottom_right - top_right * other) / determinant;
    solution[last] = (top_left * other - one * bottom_left) / determinant;
}

/// The solution of the Schur form for the eigenvalue whose block starts at `first` and ends at `last`.
fn solved(schur: &Schur, first: usize, last: usize, left: bool, smallest: f64) -> Vec<Number> {
    let triangle = &schur.triangle;
    let size = triangle.rows;
    let mut solution = vec![Number::ZERO; size];
    let (real, imaginary) = schur.values[first];
    let value = Number::new(real, if left { -imaginary } else { imaginary });
    if first == last {
        solution[first] = Number::new(1.0, 0.0);
    } else {
        let (upper, lower) = (triangle[(first, last)], triangle[(last, first)]);
        let imaginary = imaginary.abs();
        // The larger of the block's two links gets the whole number.
        let upper_larger = upper.abs() >= lower.abs();
        (solution[first], solution[last]) = match (left, upper_larger) {
            (false, true) => (Number::new(1.0, 0.0), Number::new(0.0, imaginary / upper)),
            (false, false) => (Number::new(-imaginary / lower, 0.0), Number::new(0.0, 1.0)),
            (true, true) => (Number::new(imaginary / upper, 0.0), Number::new(0.0, 1.0)),
            (true, false) => (Number::new(1.0, 0.0), Number::new(0.0, -imaginary / lower)),
        };
    }
    if left {
        let mut row = last + 1;
        while row < size {
            let end = if row + 1 < size && triangle[(row + 1, row)] != 0.0 {
                row + 1
            } else {
                row
            };
            solve_block(triangle, value, (row, end), first..row, true, &mut solution, smallest);
            row = end + 1;
        }
    } else {
        let mut next = first;
        while next > 0 {
            let end = next - 1;
            let row = if end > 0 && triangle[(end, end - 1)] != 0.0 {
                end - 1
            } else {
                end
            };
            solve_block(
                triangle,
                value,
                (row, end),
                end + 1..last + 1,
                false,
                &mut solution,
                smallest,
            );
            next = row;
        }
    }
    solution
}

/// The right (or left) eigenvector of the eigenvalue at `place`, of length one, in the given matrix.
///
/// A complex pair has one vector, asked for at its first place; its largest part is made real.
pub(super) fn eigenvector(schur: &Schur, place: usize, left: bool, smallest: f64) -> Vec<Number> {
    let size = schur.triangle.rows;
    let pair = schur.values[place].1 != 0.0;
    let last = place + usize::from(pair);
    let solution = solved(schur, place, last, left, smallest);
    let mut vector: Vec<Number> = (0..size)
        .map(|row| {
            (0..size).fold(Number::ZERO, |sum, step| {
                sum + solution[step].scaled(schur.vectors[(row, step)])
            })
        })
        .collect();
    for (row, part) in vector.iter_mut().enumerate() {
        *part = part.scaled(schur.balance.factor(row, left));
    }
    for (row, other) in schur.balance.exchanges() {
        vector.swap(row, other);
    }
    let length = vector.iter().map(|part| part.power()).sum::<f64>().sqrt();
    if length == 0.0 {
        return vector;
    }
    for part in &mut vector {
        *part = part.scaled(1.0 / length);
    }
    if pair {
        let mut largest = 0;
        for row in 1..size {
            if vector[row].power() > vector[largest].power() {
                largest = row;
            }
        }
        let (cosine, sine, _) = rotation(vector[largest].real, vector[largest].imaginary);
        let turn = Number::new(cosine, -sine);
        for part in &mut vector {
            *part = *part * turn;
        }
        vector[largest].imaginary = 0.0;
    }
    vector
}
