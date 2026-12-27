//! The Fourier transform engine behind vDSP's FFTs, DFTs and DCTs.
//!
//! Used by `super::fourier_calls`, `super::fourier_batches` and `super::discrete_fourier`.
//! Uses `super::samples`.
//!
//! Complex transforms are unscaled; the real ones use vDSP's packing and its factor of two.
//!
//! Main parts, in order: the `Plan` of turning factors, the radix 2 and mixed radix transforms, the
//! real forward and inverse transforms, and the copies in and out of strided split vectors.

use std::f64::consts::TAU;

use super::samples::{Complex, Real, Split};

/// The turning factors for every transform length up to one plan's.
pub(super) struct Plan<T> {
    /// The plan's length: a power of two, or one times 3, 5 or 15.
    length: usize,
    /// The largest power of two that divides the length.
    power: usize,
    /// For each butterfly half-width `h`, at `h - 1`: the `h` factors `exp(-i pi j / h)`.
    stage_real: Vec<T>,
    stage_imaginary: Vec<T>,
    /// `exp(-2 pi i k / length)` for every k, only for lengths that are not powers of two.
    roots: Vec<Complex<T>>,
}

fn turn<T: Real>(numerator: usize, denominator: usize) -> Complex<T> {
    let (sine, cosine) = (-TAU * numerator as f64 / denominator as f64).sin_cos();
    Complex::new(T::from_double(cosine), T::from_double(sine))
}

impl<T: Real> Plan<T> {
    pub(super) fn new(length: usize) -> Plan<T> {
        let length = length.max(1);
        let power = length & length.wrapping_neg();
        let mut stage_real = Vec::with_capacity(power);
        let mut stage_imaginary = Vec::with_capacity(power);
        let mut half = 1;
        while half < power {
            for j in 0..half {
                let factor = turn::<T>(j, half * 2);
                stage_real.push(factor.real);
                stage_imaginary.push(factor.imaginary);
            }
            half *= 2;
        }
        let roots = if power == length {
            Vec::new()
        } else {
            (0..length).map(|bin| turn(bin, length)).collect()
        };
        Plan {
            length,
            power,
            stage_real,
            stage_imaginary,
            roots,
        }
    }

    /// `exp(-2 pi i k / count)`, where `count` divides the plan's length.
    fn root(&self, count: usize, bin: usize) -> Complex<T> {
        let half = count / 2;
        if count.is_power_of_two() && half >= 1 && count <= self.power && bin < half {
            return Complex::new(self.stage_real[half - 1 + bin], self.stage_imaginary[half - 1 + bin]);
        }
        if self.roots.is_empty() {
            return turn(bin, count);
        }
        self.roots[(bin % count) * (self.length / count)]
    }

    /// The in-place complex transform of `real` and `imaginary`, unscaled either way.
    pub(super) fn complex(&self, real: &mut [T], imaginary: &mut [T], inverse: bool) {
        let count = real.len();
        if count.is_power_of_two() && count <= self.power {
            self.radix_two(real, imaginary, inverse);
        } else if count > 1 {
            self.mixed_radix(real, imaginary, inverse);
        }
    }

    fn radix_two(&self, real: &mut [T], imaginary: &mut [T], inverse: bool) {
        let count = real.len();
        let mut reversed = 0usize;
        for index in 1..count {
            let mut bit = count >> 1;
            while reversed & bit != 0 {
                reversed ^= bit;
                bit >>= 1;
            }
            reversed |= bit;
            if index < reversed {
                real.swap(index, reversed);
                imaginary.swap(index, reversed);
            }
        }
        let sign = if inverse { -T::ONE } else { T::ONE };
        let mut half = 1;
        while half < count {
            let factor_real = &self.stage_real[half - 1..][..half];
            let factor_imaginary = &self.stage_imaginary[half - 1..][..half];
            for (block_real, block_imaginary) in real
                .chunks_exact_mut(half * 2)
                .zip(imaginary.chunks_exact_mut(half * 2))
            {
                let (first_real, second_real) = block_real.split_at_mut(half);
                let (first_imaginary, second_imaginary) = block_imaginary.split_at_mut(half);
                for j in 0..half {
                    let (cosine, sine) = (factor_real[j], factor_imaginary[j] * sign);
                    let turned_real = second_real[j] * cosine - second_imaginary[j] * sine;
                    let turned_imaginary = second_real[j] * sine + second_imaginary[j] * cosine;
                    second_real[j] = first_real[j] - turned_real;
                    second_imaginary[j] = first_imaginary[j] - turned_imaginary;
                    first_real[j] += turned_real;
                    first_imaginary[j] += turned_imaginary;
                }
            }
            half *= 2;
        }
    }

    /// Splits off the smallest odd factor (or, for lengths past the plan's power of two, the factor 2).
    fn mixed_radix(&self, real: &mut [T], imaginary: &mut [T], inverse: bool) {
        let count = real.len();
        let radix = (3..=count)
            .step_by(2)
            .find(|radix| count.is_multiple_of(*radix))
            .unwrap_or(2);
        let part = count / radix;
        let mut parts = Vec::with_capacity(radix);
        for branch in 0..radix {
            let mut part_real: Vec<T> = (0..part).map(|j| real[j * radix + branch]).collect();
            let mut part_imaginary: Vec<T> = (0..part).map(|j| imaginary[j * radix + branch]).collect();
            self.complex(&mut part_real, &mut part_imaginary, inverse);
            parts.push((part_real, part_imaginary));
        }
        for bin in 0..count {
            let mut total = Complex::ZERO;
            for (branch, (part_real, part_imaginary)) in parts.iter().enumerate() {
                let factor = self.root(count, branch * bin % count);
                let factor = if inverse { factor.conjugate() } else { factor };
                total = total + Complex::new(part_real[bin % part], part_imaginary[bin % part]) * factor;
            }
            real[bin] = total.real;
            imaginary[bin] = total.imaginary;
        }
    }

    /// The forward transform of `2 * half` real numbers, given as their even and odd halves.
    ///
    /// The result is twice the mathematical one: DC in `real[0]`, the half-rate term in `imaginary[0]`.
    pub(super) fn real_forward(&self, real: &mut [T], imaginary: &mut [T]) {
        let half = real.len();
        if half == 0 {
            return;
        }
        self.complex(real, imaginary, false);
        let two = T::from_double(2.0);
        let (first_real, first_imaginary) = (real[0], imaginary[0]);
        real[0] = two * (first_real + first_imaginary);
        imaginary[0] = two * (first_real - first_imaginary);
        for bin in 1..=half / 2 {
            let j = half - bin;
            let low = Complex::new(real[bin], imaginary[bin]);
            let high = Complex::new(real[j], imaginary[j]).conjugate();
            let (sum, difference) = (low + high, low - high);
            let factor = self.root(half * 2, bin);
            let turned = Complex::new(T::ZERO, T::ONE) * factor * difference;
            let lower = sum - turned;
            let upper = sum.conjugate() - (Complex::new(T::ZERO, T::ONE) * factor.conjugate() * difference.conjugate());
            (real[bin], imaginary[bin]) = (lower.real, lower.imaginary);
            (real[j], imaginary[j]) = (upper.real, upper.imaginary);
        }
    }

    /// The inverse of `real_forward`: from the packed spectrum to the even and odd halves.
    ///
    /// A forward and an inverse transform together scale by `4 * half`, as vDSP does.
    pub(super) fn real_inverse(&self, real: &mut [T], imaginary: &mut [T]) {
        let half = real.len();
        if half == 0 {
            return;
        }
        let (direct, highest) = (real[0], imaginary[0]);
        real[0] = direct + highest;
        imaginary[0] = direct - highest;
        let unit = Complex::new(T::ZERO, T::ONE);
        for bin in 1..=half / 2 {
            let j = half - bin;
            let low = Complex::new(real[bin], imaginary[bin]);
            let high = Complex::new(real[j], imaginary[j]).conjugate();
            let (sum, difference) = (low + high, low - high);
            let factor = self.root(half * 2, bin);
            let lower = sum + unit * factor.conjugate() * difference;
            let upper = sum.conjugate() + unit * factor * difference.conjugate();
            (real[bin], imaginary[bin]) = (lower.real, lower.imaginary);
            (real[j], imaginary[j]) = (upper.real, upper.imaginary);
        }
        self.complex(real, imaginary, true);
    }
}

/// A packed copy of a split vector.
pub(super) struct Block<T> {
    pub(super) real: Vec<T>,
    pub(super) imaginary: Vec<T>,
}

impl<T: Real> Block<T> {
    pub(super) unsafe fn read(source: Split<T>, stride: isize, count: usize) -> Block<T> {
        Block {
            real: super::samples::gather(source.real, stride, count),
            imaginary: super::samples::gather(source.imaginary, stride, count),
        }
    }

    pub(super) unsafe fn write(&self, target: Split<T>, stride: isize) {
        super::samples::scatter(&self.real, target.real, stride);
        super::samples::scatter(&self.imaginary, target.imaginary, stride);
    }
}
