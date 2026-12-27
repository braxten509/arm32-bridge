//! The number types Accelerate works on, and strided access to the vectors games hand in.
//!
//! Used by every module of `accelerate`. Uses only the standard library.
//!
//! Main parts, in order: `Real` (float and double), `Complex` and `Split`, single element reads and
//! writes, the strided map and fold loops, and the count readers.

use std::iter::Sum;
use std::ops::{Add, AddAssign, Div, Mul, MulAssign, Neg, Sub, SubAssign};

/// How many partial sums a reduction keeps, so the compiler can add them side by side.
const LANES: usize = 8;

/// `float` or `double`: what most of Accelerate is written twice for.
pub trait Real:
    Copy
    + PartialOrd
    + Default
    + Send
    + Sync
    + 'static
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
    + AddAssign
    + SubAssign
    + MulAssign
    + Sum
{
    const ZERO: Self;
    const ONE: Self;
    const INFINITY: Self;
    const EPSILON: Self;
    /// The smallest positive number that still has all its digits.
    const SMALLEST: Self;
    fn from_double(value: f64) -> Self;
    fn double(self) -> f64;
    fn abs(self) -> Self;
    fn sqrt(self) -> Self;
    fn floor(self) -> Self;
    fn trunc(self) -> Self;
    fn round_even(self) -> Self;
    fn exp(self) -> Self;
    fn ln(self) -> Self;
    fn log10(self) -> Self;
    fn sin_cos(self) -> (Self, Self);
    fn atan2(self, other: Self) -> Self;
    fn hypot(self, other: Self) -> Self;
    fn larger(self, other: Self) -> Self;
    fn smaller(self, other: Self) -> Self;
    fn is_finite(self) -> bool;
}

macro_rules! real {
    ($kind:ty) => {
        impl Real for $kind {
            const ZERO: Self = 0.0;
            const ONE: Self = 1.0;
            const INFINITY: Self = <$kind>::INFINITY;
            const EPSILON: Self = <$kind>::EPSILON;
            const SMALLEST: Self = <$kind>::MIN_POSITIVE;
            #[inline(always)]
            fn from_double(value: f64) -> Self {
                value as $kind
            }
            #[inline(always)]
            fn double(self) -> f64 {
                self as f64
            }
            #[inline(always)]
            fn abs(self) -> Self {
                <$kind>::abs(self)
            }
            #[inline(always)]
            fn sqrt(self) -> Self {
                <$kind>::sqrt(self)
            }
            #[inline(always)]
            fn floor(self) -> Self {
                <$kind>::floor(self)
            }
            #[inline(always)]
            fn trunc(self) -> Self {
                <$kind>::trunc(self)
            }
            #[inline(always)]
            fn round_even(self) -> Self {
                <$kind>::round_ties_even(self)
            }
            #[inline(always)]
            fn exp(self) -> Self {
                <$kind>::exp(self)
            }
            #[inline(always)]
            fn ln(self) -> Self {
                <$kind>::ln(self)
            }
            #[inline(always)]
            fn log10(self) -> Self {
                <$kind>::log10(self)
            }
            #[inline(always)]
            fn sin_cos(self) -> (Self, Self) {
                <$kind>::sin_cos(self)
            }
            #[inline(always)]
            fn atan2(self, other: Self) -> Self {
                <$kind>::atan2(self, other)
            }
            #[inline(always)]
            fn hypot(self, other: Self) -> Self {
                <$kind>::hypot(self, other)
            }
            #[inline(always)]
            fn larger(self, other: Self) -> Self {
                <$kind>::max(self, other)
            }
            #[inline(always)]
            fn smaller(self, other: Self) -> Self {
                <$kind>::min(self, other)
            }
            #[inline(always)]
            fn is_finite(self) -> bool {
                <$kind>::is_finite(self)
            }
        }
    };
}

real!(f32);
real!(f64);

/// Apple's `DSPComplex` and `__CLPK_complex`: an interleaved real and imaginary pair.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Complex<T> {
    pub real: T,
    pub imaginary: T,
}

impl<T: Real> Complex<T> {
    pub const ZERO: Self = Complex {
        real: T::ZERO,
        imaginary: T::ZERO,
    };

    #[inline(always)]
    pub fn new(real: T, imaginary: T) -> Self {
        Complex { real, imaginary }
    }

    #[inline(always)]
    pub fn conjugate(self) -> Self {
        Complex::new(self.real, -self.imaginary)
    }

    /// The squared magnitude.
    #[inline(always)]
    pub fn power(self) -> T {
        self.real * self.real + self.imaginary * self.imaginary
    }

    #[inline(always)]
    pub fn magnitude(self) -> T {
        self.real.hypot(self.imaginary)
    }

    #[inline(always)]
    pub fn scaled(self, factor: T) -> Self {
        Complex::new(self.real * factor, self.imaginary * factor)
    }
}

impl<T: Real> Add for Complex<T> {
    type Output = Self;
    #[inline(always)]
    fn add(self, other: Self) -> Self {
        Complex::new(self.real + other.real, self.imaginary + other.imaginary)
    }
}

impl<T: Real> Sub for Complex<T> {
    type Output = Self;
    #[inline(always)]
    fn sub(self, other: Self) -> Self {
        Complex::new(self.real - other.real, self.imaginary - other.imaginary)
    }
}

impl<T: Real> Mul for Complex<T> {
    type Output = Self;
    #[inline(always)]
    fn mul(self, other: Self) -> Self {
        Complex::new(
            self.real * other.real - self.imaginary * other.imaginary,
            self.real * other.imaginary + self.imaginary * other.real,
        )
    }
}

impl<T: Real> Div for Complex<T> {
    type Output = Self;
    #[inline(always)]
    fn div(self, other: Self) -> Self {
        let divisor = other.power();
        (self * other.conjugate()).scaled(T::ONE / divisor)
    }
}

impl<T: Real> Neg for Complex<T> {
    type Output = Self;
    #[inline(always)]
    fn neg(self) -> Self {
        Complex::new(-self.real, -self.imaginary)
    }
}

/// Apple's `DSPSplitComplex`: the real parts and the imaginary parts in two arrays.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Split<T> {
    pub real: *mut T,
    pub imaginary: *mut T,
}

impl<T: Real> Split<T> {
    #[inline(always)]
    pub unsafe fn get(self, stride: isize, index: usize) -> Complex<T> {
        Complex::new(at(self.real, stride, index), at(self.imaginary, stride, index))
    }

    #[inline(always)]
    pub unsafe fn set(self, stride: isize, index: usize, value: Complex<T>) {
        put(self.real, stride, index, value.real);
        put(self.imaginary, stride, index, value.imaginary);
    }

    /// The same vector starting `offset` elements further on (in memory places, not strides).
    #[inline(always)]
    pub unsafe fn shifted(self, offset: isize) -> Self {
        Split {
            real: self.real.offset(offset),
            imaginary: self.imaginary.offset(offset),
        }
    }
}

/// Element `index` of a vector whose elements lie `stride` places apart.
#[inline(always)]
pub unsafe fn at<T: Copy>(base: *const T, stride: isize, index: usize) -> T {
    base.offset(index as isize * stride).read_unaligned()
}

#[inline(always)]
pub unsafe fn put<T>(base: *mut T, stride: isize, index: usize, value: T) {
    base.offset(index as isize * stride).write_unaligned(value);
}

/// Fills a strided vector from the element number.
///
/// Every loop here reads an element before it writes one, so the output may be an input.
#[inline(always)]
pub unsafe fn generate<T: Copy>(output: *mut T, stride: isize, count: usize, value: impl Fn(usize) -> T) {
    if stride == 1 {
        for index in 0..count {
            put(output, 1, index, value(index));
        }
    } else {
        for index in 0..count {
            put(output, stride, index, value(index));
        }
    }
}

/// `output[n] = work(input[n])`, with a plain loop for packed vectors so it becomes vector instructions.
#[inline(always)]
pub unsafe fn map1<First: Copy, Output: Copy>(
    input: *const First,
    input_stride: isize,
    output: *mut Output,
    output_stride: isize,
    count: usize,
    work: impl Fn(First) -> Output,
) {
    if input_stride == 1 && output_stride == 1 {
        for index in 0..count {
            put(output, 1, index, work(at(input, 1, index)));
        }
    } else {
        for index in 0..count {
            put(output, output_stride, index, work(at(input, input_stride, index)));
        }
    }
}

#[inline(always)]
pub unsafe fn map2<First: Copy, Second: Copy, Output: Copy>(
    first: *const First,
    first_stride: isize,
    second: *const Second,
    second_stride: isize,
    output: *mut Output,
    output_stride: isize,
    count: usize,
    work: impl Fn(First, Second) -> Output,
) {
    if first_stride == 1 && second_stride == 1 && output_stride == 1 {
        for index in 0..count {
            put(output, 1, index, work(at(first, 1, index), at(second, 1, index)));
        }
    } else {
        for index in 0..count {
            let value = work(at(first, first_stride, index), at(second, second_stride, index));
            put(output, output_stride, index, value);
        }
    }
}

#[inline(always)]
pub unsafe fn map3<T: Copy>(
    first: (*const T, isize),
    second: (*const T, isize),
    third: (*const T, isize),
    output: (*mut T, isize),
    count: usize,
    work: impl Fn(T, T, T) -> T,
) {
    if first.1 == 1 && second.1 == 1 && third.1 == 1 && output.1 == 1 {
        for index in 0..count {
            let value = work(at(first.0, 1, index), at(second.0, 1, index), at(third.0, 1, index));
            put(output.0, 1, index, value);
        }
    } else {
        for index in 0..count {
            let value = work(
                at(first.0, first.1, index),
                at(second.0, second.1, index),
                at(third.0, third.1, index),
            );
            put(output.0, output.1, index, value);
        }
    }
}

/// The sum of `term` over every element number, added in several lanes at once.
#[inline(always)]
pub fn sum_of<T: Real>(count: usize, term: impl Fn(usize) -> T) -> T {
    let mut lanes = [T::ZERO; LANES];
    let whole = count - count % LANES;
    for start in (0..whole).step_by(LANES) {
        for (lane, sum) in lanes.iter_mut().enumerate() {
            *sum += term(start + lane);
        }
    }
    let mut total: T = lanes.into_iter().sum();
    for index in whole..count {
        total += term(index);
    }
    total
}

/// The sum of `term` over a strided vector's elements.
#[inline(always)]
pub unsafe fn sum_strided<T: Real>(input: *const T, stride: isize, count: usize, term: impl Fn(T) -> T) -> T {
    if stride == 1 {
        sum_of(count, |index| term(at(input, 1, index)))
    } else {
        sum_of(count, |index| term(at(input, stride, index)))
    }
}

/// A copy of a strided vector, for work whose output may overlap its input.
pub unsafe fn gather<T: Copy>(input: *const T, stride: isize, count: usize) -> Vec<T> {
    (0..count).map(|index| at(input, stride, index)).collect()
}

/// Writes a packed slice into a strided vector.
pub unsafe fn scatter<T: Copy>(values: &[T], output: *mut T, stride: isize) {
    for (index, &value) in values.iter().enumerate() {
        put(output, stride, index, value);
    }
}

/// The element count vForce takes by address.
pub unsafe fn length(count: *const i32) -> usize {
    count.read_unaligned().max(0) as usize
}
