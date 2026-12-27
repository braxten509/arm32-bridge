//! Householder reflections and plane rotations, the two tools LAPACK's decompositions are built from.
//!
//! Used by `super::symmetric_steps`, `super::bidiagonal_steps` and `super::hessenberg_steps`. Uses
//! `super::lapack_dense` and `super::samples`.
//!
//! The sign choices are those of public reference LAPACK (BSD licence), because they decide the signs
//! of eigen and singular vectors that games read back.
//!
//! Main parts, in order: the caller's precision, reflections, then rotations.

use std::ops::Range;

use super::lapack_dense::Dense;
use super::samples::Real;

/// The rounding of the caller's number type, which decides when an iteration has settled.
#[derive(Clone, Copy)]
pub(super) struct Precision {
    /// The gap between 1 and the next number.
    pub(super) ulp: f64,
    /// The smallest positive number with all its digits.
    pub(super) smallest: f64,
}

impl Precision {
    pub(super) fn of<T: Real>() -> Precision {
        Precision {
            ulp: T::EPSILON.double(),
            smallest: T::SMALLEST.double(),
        }
    }

    /// The largest relative error of one rounding.
    pub(super) fn rounding(self) -> f64 {
        self.ulp / 2.0
    }
}

/// LAPACK's `larfg`: the reflection `I - tau v v^T` that turns `(alpha, tail)` into `(beta, 0)`.
///
/// Answers `(beta, tau, v)`; `v` starts with 1.
pub(super) fn reflection(alpha: f64, tail: &[f64]) -> (f64, f64, Vec<f64>) {
    let length = tail.iter().fold(0.0f64, |sum, &value| sum.hypot(value));
    let mut vector = Vec::with_capacity(tail.len() + 1);
    vector.push(1.0);
    if length == 0.0 {
        vector.resize(tail.len() + 1, 0.0);
        return (alpha, 0.0, vector);
    }
    let beta = -alpha.hypot(length).copysign(alpha);
    vector.extend(tail.iter().map(|&value| value / (alpha - beta)));
    (beta, (beta - alpha) / beta, vector)
}

/// Applies a reflection from the left to the rows starting at `first`, within `columns`.
pub(super) fn reflect_rows(matrix: &mut Dense, vector: &[f64], tau: f64, first: usize, columns: Range<usize>) {
    if tau == 0.0 {
        return;
    }
    for column in columns {
        let dot: f64 = (0..vector.len())
            .map(|step| vector[step] * matrix[(first + step, column)])
            .sum();
        for (step, &part) in vector.iter().enumerate() {
            matrix[(first + step, column)] -= tau * part * dot;
        }
    }
}

/// Applies a reflection from the right to the columns starting at `first`, within `rows`.
pub(super) fn reflect_columns(matrix: &mut Dense, vector: &[f64], tau: f64, first: usize, rows: Range<usize>) {
    if tau == 0.0 {
        return;
    }
    for row in rows {
        let dot: f64 = (0..vector.len())
            .map(|step| vector[step] * matrix[(row, first + step)])
            .sum();
        for (step, &part) in vector.iter().enumerate() {
            matrix[(row, first + step)] -= tau * part * dot;
        }
    }
}

/// The classic `lartg`: `(cosine, sine, length)` that sends `(first, second)` to `(length, 0)`.
pub(super) fn rotation(first: f64, second: f64) -> (f64, f64, f64) {
    if second == 0.0 {
        return (1.0, 0.0, first);
    }
    if first == 0.0 {
        return (0.0, 1.0, second);
    }
    let length = first.hypot(second);
    let (cosine, sine) = (first / length, second / length);
    if first.abs() > second.abs() && cosine < 0.0 {
        (-cosine, -sine, -length)
    } else {
        (cosine, sine, length)
    }
}

/// Replaces columns `(x, y)` by `(c x + s y, c y - s x)`.
pub(super) fn turn_columns(matrix: &mut Dense, one: usize, other: usize, cosine: f64, sine: f64) {
    for row in 0..matrix.rows {
        let (first, second) = (matrix[(row, one)], matrix[(row, other)]);
        matrix[(row, one)] = cosine * first + sine * second;
        matrix[(row, other)] = cosine * second - sine * first;
    }
}

/// The same for rows.
pub(super) fn turn_rows(matrix: &mut Dense, one: usize, other: usize, cosine: f64, sine: f64) {
    for column in 0..matrix.columns {
        let (first, second) = (matrix[(one, column)], matrix[(other, column)]);
        matrix[(one, column)] = cosine * first + sine * second;
        matrix[(other, column)] = cosine * second - sine * first;
    }
}
