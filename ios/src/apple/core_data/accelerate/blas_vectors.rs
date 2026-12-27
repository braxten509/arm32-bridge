//! BLAS level 1: copies, sums, norms, dot products and plane rotations of vectors.
//!
//! Used by `super::register`. Uses `super::blas_numbers` and `super::samples`.
//!
//! Real numbers are passed by value and complex ones by address, as CBLAS declares them.
//!
//! Main parts, in order: moving and scaling, dot products, norms and the largest element, rotations,
//! and `register`.

use super::blas_numbers::{Number, Vector};
use super::samples::{Complex, Real};
use crate::loader::symbols::Registry;

extern "C" fn copy<T: Number>(count: i32, source: *const T, source_step: i32, target: *mut T, target_step: i32) {
    let count = count.max(0) as usize;
    unsafe {
        let (source, target) = (
            Vector::new(source, source_step, count),
            Vector::new(target, target_step, count),
        );
        for index in 0..count {
            target.set(index, source.get(index));
        }
    }
}

extern "C" fn swap<T: Number>(count: i32, first: *mut T, first_step: i32, second: *mut T, second_step: i32) {
    let count = count.max(0) as usize;
    unsafe {
        let (first, second) = (
            Vector::new(first, first_step, count),
            Vector::new(second, second_step, count),
        );
        for index in 0..count {
            let (one, other) = (first.get(index), second.get(index));
            first.set(index, other);
            second.set(index, one);
        }
    }
}

/// `y = alpha x + beta y`.
unsafe fn combine<T: Number>(
    count: i32,
    alpha: T,
    source: *const T,
    source_step: i32,
    beta: T,
    target: *mut T,
    target_step: i32,
) {
    let count = count.max(0) as usize;
    let (source, target) = (
        Vector::new(source, source_step, count),
        Vector::new(target, target_step, count),
    );
    for index in 0..count {
        let kept = if beta == T::ZERO {
            T::ZERO
        } else {
            beta * target.get(index)
        };
        target.set(index, alpha * source.get(index) + kept);
    }
}

extern "C" fn add_scaled<T: Number>(
    count: i32,
    alpha: T::Argument,
    source: *const T,
    source_step: i32,
    target: *mut T,
    target_step: i32,
) {
    unsafe {
        combine(
            count,
            T::argument(alpha),
            source,
            source_step,
            T::ONE,
            target,
            target_step,
        )
    }
}

/// ATLAS's `axpby`.
extern "C" fn add_both_scaled<T: Number>(
    count: i32,
    alpha: T::Argument,
    source: *const T,
    source_step: i32,
    beta: T::Argument,
    target: *mut T,
    target_step: i32,
) {
    unsafe {
        combine(
            count,
            T::argument(alpha),
            source,
            source_step,
            T::argument(beta),
            target,
            target_step,
        )
    }
}

/// ATLAS's `set`.
extern "C" fn set_all<T: Number>(count: i32, alpha: T::Argument, target: *mut T, step: i32) {
    let count = count.max(0) as usize;
    unsafe {
        let value = T::argument(alpha);
        let target = Vector::new(target, step, count);
        for index in 0..count {
            target.set(index, value);
        }
    }
}

unsafe fn scale_by<T: Number>(count: i32, factor: T, target: *mut T, step: i32) {
    if step <= 0 {
        return;
    }
    let count = count.max(0) as usize;
    let target = Vector::new(target, step, count);
    for index in 0..count {
        target.set(index, factor * target.get(index));
    }
}

extern "C" fn scale<T: Number>(count: i32, alpha: T::Argument, target: *mut T, step: i32) {
    unsafe { scale_by(count, T::argument(alpha), target, step) }
}

/// A complex vector times a real number (`csscal`, `zdscal`).
extern "C" fn scale_complex_by_real<T: Real>(count: i32, alpha: T, target: *mut Complex<T>, step: i32)
where
    Complex<T>: Number<Part = T>,
{
    if step <= 0 {
        return;
    }
    let count = count.max(0) as usize;
    unsafe {
        let target = Vector::new(target, step, count);
        for index in 0..count {
            target.set(index, target.get(index).scaled(alpha));
        }
    }
}

/// The dot product, conjugating the first vector when `CONJUGATE`.
unsafe fn product<T: Number, const CONJUGATE: bool>(
    count: i32,
    first: *const T,
    first_step: i32,
    second: *const T,
    second_step: i32,
) -> T {
    let count = count.max(0) as usize;
    let (first, second) = (
        Vector::new(first, first_step, count),
        Vector::new(second, second_step, count),
    );
    let mut total = T::ZERO;
    for index in 0..count {
        let value = first.get(index);
        let value = if CONJUGATE { value.conjugate() } else { value };
        total = total + value * second.get(index);
    }
    total
}

extern "C" fn dot<T: Number>(count: i32, first: *const T, first_step: i32, second: *const T, second_step: i32) -> T {
    unsafe { product::<T, false>(count, first, first_step, second, second_step) }
}

extern "C" fn dot_complex<T: Number, const CONJUGATE: bool>(
    count: i32,
    first: *const T,
    first_step: i32,
    second: *const T,
    second_step: i32,
    result: *mut T,
) {
    unsafe {
        result.write_unaligned(product::<T, CONJUGATE>(count, first, first_step, second, second_step));
    }
}

/// `dsdot`: float vectors added up in double.
extern "C" fn dot_widened(count: i32, first: *const f32, first_step: i32, second: *const f32, second_step: i32) -> f64 {
    let count = count.max(0) as usize;
    unsafe {
        let (first, second) = (
            Vector::new(first, first_step, count),
            Vector::new(second, second_step, count),
        );
        (0..count)
            .map(|index| f64::from(first.get(index)) * f64::from(second.get(index)))
            .sum()
    }
}

/// `sdsdot`: `alpha` plus the dot product, added up in double.
extern "C" fn dot_offset(
    count: i32,
    alpha: f32,
    first: *const f32,
    first_step: i32,
    second: *const f32,
    second_step: i32,
) -> f32 {
    (f64::from(alpha) + dot_widened(count, first, first_step, second, second_step)) as f32
}

extern "C" fn norm<T: Number>(count: i32, input: *const T, step: i32) -> T::Part {
    if step <= 0 {
        return T::Part::ZERO;
    }
    let count = count.max(0) as usize;
    unsafe {
        let input = Vector::new(input, step, count);
        // In double, so large and tiny floats neither overflow nor vanish.
        let total: f64 = (0..count).map(|index| input.get(index).power().double()).sum();
        T::Part::from_double(total.sqrt())
    }
}

extern "C" fn size_sum<T: Number>(count: i32, input: *const T, step: i32) -> T::Part {
    if step <= 0 {
        return T::Part::ZERO;
    }
    let count = count.max(0) as usize;
    unsafe {
        let input = Vector::new(input, step, count);
        (0..count).map(|index| input.get(index).size()).sum()
    }
}

/// The number (from 0) of the first element of largest size.
extern "C" fn largest<T: Number>(count: i32, input: *const T, step: i32) -> i32 {
    if step <= 0 {
        return 0;
    }
    let count = count.max(0) as usize;
    let mut best = (0, -T::Part::INFINITY);
    unsafe {
        let input = Vector::new(input, step, count);
        for index in 0..count {
            let size = input.get(index).size();
            if size > best.1 {
                best = (index, size);
            }
        }
    }
    best.0 as i32
}

/// `x' = c x + s y`, `y' = c y - s x`, for real `c` and `s`.
extern "C" fn rotate<T: Number>(
    count: i32,
    first: *mut T,
    first_step: i32,
    second: *mut T,
    second_step: i32,
    cosine: T::Part,
    sine: T::Part,
) {
    let count = count.max(0) as usize;
    let (cosine, sine) = (T::from_part(cosine), T::from_part(sine));
    unsafe {
        let (first, second) = (
            Vector::new(first, first_step, count),
            Vector::new(second, second_step, count),
        );
        for index in 0..count {
            let (one, other) = (first.get(index), second.get(index));
            first.set(index, cosine * one + sine * other);
            second.set(index, cosine * other - sine * one);
        }
    }
}

/// The rotation that zeroes `b`: `a` becomes `r`, `b` the value that rebuilds `c` and `s`.
extern "C" fn make_rotation<T: Real>(first: *mut T, second: *mut T, cosine: *mut T, sine: *mut T) {
    unsafe {
        let (one, other) = (first.read_unaligned(), second.read_unaligned());
        let roe = if one.abs() > other.abs() { one } else { other };
        let scale = one.abs() + other.abs();
        let (turn_cosine, turn_sine, radius, z) = if scale == T::ZERO {
            (T::ONE, T::ZERO, T::ZERO, T::ZERO)
        } else {
            let mut radius = one.hypot(other);
            if roe < T::ZERO {
                radius = -radius;
            }
            let (turn_cosine, turn_sine) = (one / radius, other / radius);
            let z = if one.abs() > other.abs() {
                turn_sine
            } else if turn_cosine != T::ZERO {
                T::ONE / turn_cosine
            } else {
                T::ONE
            };
            (turn_cosine, turn_sine, radius, z)
        };
        first.write_unaligned(radius);
        second.write_unaligned(z);
        cosine.write_unaligned(turn_cosine);
        sine.write_unaligned(turn_sine);
    }
}

/// `crotg` and `zrotg`.
extern "C" fn make_complex_rotation<T: Real>(
    first: *mut Complex<T>,
    second: *const Complex<T>,
    cosine: *mut T,
    sine: *mut Complex<T>,
) {
    unsafe {
        let (one, other) = (first.read_unaligned(), second.read_unaligned());
        let size = one.magnitude();
        if size == T::ZERO {
            cosine.write_unaligned(T::ZERO);
            sine.write_unaligned(Complex::new(T::ONE, T::ZERO));
            first.write_unaligned(other);
            return;
        }
        let norm = size.hypot(other.magnitude());
        let unit = one.scaled(T::ONE / size);
        cosine.write_unaligned(size / norm);
        sine.write_unaligned((unit * other.conjugate()).scaled(T::ONE / norm));
        first.write_unaligned(unit.scaled(norm));
    }
}

/// Builds the modified Givens rotation that zeroes the second component of `(sqrt(d1) x1, sqrt(d2) y1)`.
extern "C" fn make_modified<T: Real>(first_scale: *mut T, second_scale: *mut T, x1: *mut T, y1: T, parameters: *mut T) {
    const SCALE: f64 = 4096.0;
    let scale_squared = SCALE * SCALE;
    unsafe {
        let mut first = first_scale.read_unaligned().double();
        let mut second = second_scale.read_unaligned().double();
        let mut x = x1.read_unaligned().double();
        let y = y1.double();
        let (mut flag, mut h11, mut h12, mut h21, mut h22) = (-1.0, 0.0, 0.0, 0.0, 0.0);
        if first < 0.0 {
            (first, second, x) = (0.0, 0.0, 0.0);
        } else {
            let second_product = second * y;
            if second_product == 0.0 {
                parameters.write_unaligned(T::from_double(-2.0));
                return;
            }
            let first_product = first * x;
            let second_square = second_product * y;
            let first_square = first_product * x;
            if first_square.abs() > second_square.abs() {
                (h21, h12) = (-y / x, second_product / first_product);
                let determinant = 1.0 - h12 * h21;
                if determinant > 0.0 {
                    flag = 0.0;
                    (first, second, x) = (first / determinant, second / determinant, x * determinant);
                } else {
                    (h21, h12) = (0.0, 0.0);
                    (first, second, x) = (0.0, 0.0, 0.0);
                }
            } else if second_square < 0.0 {
                (first, second, x) = (0.0, 0.0, 0.0);
            } else {
                flag = 1.0;
                (h11, h22) = (first_product / second_product, x / y);
                let determinant = 1.0 + h11 * h22;
                (first, second) = (second / determinant, first / determinant);
                x = y * determinant;
            }
            // Keep the scale factors in range, switching to the full form of the matrix.
            let mut full = |h11: &mut f64, h12: &mut f64, h21: &mut f64, h22: &mut f64| {
                if flag == 0.0 {
                    (*h11, *h22) = (1.0, 1.0);
                } else if flag > 0.0 {
                    (*h21, *h12) = (-1.0, 1.0);
                }
                flag = -1.0;
            };
            while first != 0.0 && (first <= 1.0 / scale_squared || first >= scale_squared) {
                full(&mut h11, &mut h12, &mut h21, &mut h22);
                if first <= 1.0 / scale_squared {
                    (first, x, h11, h12) = (first * scale_squared, x / SCALE, h11 / SCALE, h12 / SCALE);
                } else {
                    (first, x, h11, h12) = (first / scale_squared, x * SCALE, h11 * SCALE, h12 * SCALE);
                }
            }
            while second != 0.0 && (second.abs() <= 1.0 / scale_squared || second.abs() >= scale_squared) {
                full(&mut h11, &mut h12, &mut h21, &mut h22);
                if second.abs() <= 1.0 / scale_squared {
                    (second, h21, h22) = (second * scale_squared, h21 / SCALE, h22 / SCALE);
                } else {
                    (second, h21, h22) = (second / scale_squared, h21 * SCALE, h22 * SCALE);
                }
            }
        }
        let used: &[(usize, f64)] = if flag < 0.0 {
            &[(1, h11), (2, h21), (3, h12), (4, h22)]
        } else if flag == 0.0 {
            &[(2, h21), (3, h12)]
        } else {
            &[(1, h11), (4, h22)]
        };
        for &(place, value) in used {
            parameters.add(place).write_unaligned(T::from_double(value));
        }
        parameters.write_unaligned(T::from_double(flag));
        first_scale.write_unaligned(T::from_double(first));
        second_scale.write_unaligned(T::from_double(second));
        x1.write_unaligned(T::from_double(x));
    }
}

/// Applies a modified Givens rotation.
extern "C" fn rotate_modified<T: Real + Number>(
    count: i32,
    first: *mut T,
    first_step: i32,
    second: *mut T,
    second_step: i32,
    parameters: *const T,
) {
    let count = count.max(0) as usize;
    unsafe {
        let [flag, h11, h21, h12, h22] = [0, 1, 2, 3, 4].map(|place| parameters.add(place).read_unaligned().double());
        let [h11, h12, h21, h22] = match flag {
            f if f < -1.5 => return,
            f if f < -0.5 => [h11, h12, h21, h22],
            f if f < 0.5 => [1.0, h12, h21, 1.0],
            _ => [h11, 1.0, -1.0, h22],
        };
        let (first, second) = (
            Vector::new(first, first_step, count),
            Vector::new(second, second_step, count),
        );
        for index in 0..count {
            let one: T = first.get(index);
            let other: T = second.get(index);
            let (one, other) = (one.double(), other.double());
            first.set(index, T::from_double(h11 * one + h12 * other));
            second.set(index, T::from_double(h21 * one + h22 * other));
        }
    }
}

/// Registers the level 1 routines.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! every_kind {
        ($($letter:literal => $kind:ty),*) => {$(
            registry.function(concat!("cblas_", $letter, "copy"), copy::<$kind> as usize);
            registry.function(concat!("cblas_", $letter, "swap"), swap::<$kind> as usize);
            registry.function(concat!("cblas_", $letter, "axpy"), add_scaled::<$kind> as usize);
            registry.function(concat!("cblas_", $letter, "scal"), scale::<$kind> as usize);
            registry.function(concat!("catlas_", $letter, "axpby"), add_both_scaled::<$kind> as usize);
            registry.function(concat!("catlas_", $letter, "set"), set_all::<$kind> as usize);
            registry.function(concat!("cblas_i", $letter, "amax"), largest::<$kind> as usize);
        )*};
    }
    every_kind!("s" => f32, "d" => f64, "c" => Complex<f32>, "z" => Complex<f64>);
    registry.function("cblas_sdot", dot::<f32> as usize);
    registry.function("cblas_ddot", dot::<f64> as usize);
    registry.function("cblas_dsdot", dot_widened as usize);
    registry.function("cblas_sdsdot", dot_offset as usize);
    registry.function("cblas_cdotu_sub", dot_complex::<Complex<f32>, false> as usize);
    registry.function("cblas_cdotc_sub", dot_complex::<Complex<f32>, true> as usize);
    registry.function("cblas_zdotu_sub", dot_complex::<Complex<f64>, false> as usize);
    registry.function("cblas_zdotc_sub", dot_complex::<Complex<f64>, true> as usize);
    registry.function("cblas_snrm2", norm::<f32> as usize);
    registry.function("cblas_dnrm2", norm::<f64> as usize);
    registry.function("cblas_scnrm2", norm::<Complex<f32>> as usize);
    registry.function("cblas_dznrm2", norm::<Complex<f64>> as usize);
    registry.function("cblas_sasum", size_sum::<f32> as usize);
    registry.function("cblas_dasum", size_sum::<f64> as usize);
    registry.function("cblas_scasum", size_sum::<Complex<f32>> as usize);
    registry.function("cblas_dzasum", size_sum::<Complex<f64>> as usize);
    registry.function("cblas_csscal", scale_complex_by_real::<f32> as usize);
    registry.function("cblas_zdscal", scale_complex_by_real::<f64> as usize);
    registry.function("cblas_srot", rotate::<f32> as usize);
    registry.function("cblas_drot", rotate::<f64> as usize);
    registry.function("cblas_csrot", rotate::<Complex<f32>> as usize);
    registry.function("cblas_zdrot", rotate::<Complex<f64>> as usize);
    registry.function("cblas_srotg", make_rotation::<f32> as usize);
    registry.function("cblas_drotg", make_rotation::<f64> as usize);
    registry.function("cblas_crotg", make_complex_rotation::<f32> as usize);
    registry.function("cblas_zrotg", make_complex_rotation::<f64> as usize);
    registry.function("cblas_srotmg", make_modified::<f32> as usize);
    registry.function("cblas_drotmg", make_modified::<f64> as usize);
    registry.function("cblas_srotm", rotate_modified::<f32> as usize);
    registry.function("cblas_drotm", rotate_modified::<f64> as usize);
}
