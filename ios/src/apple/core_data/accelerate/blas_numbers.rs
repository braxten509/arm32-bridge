//! The four number kinds BLAS works on, its strided vectors and the ways it stores matrices.
//!
//! Used by `super::blas_vectors`, `super::blas_matrix_vector` and `super::blas_matrices`.
//! Uses `super::samples`.
//!
//! Main parts, in order: the CBLAS codes, `Number`, `Vector`, `Stored` (full, packed and banded
//! layouts with their symmetries), and the error hook.

use std::ops::{Add, Div, Mul, Neg, Sub};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::samples::{Complex, Real};

pub(super) const ROW_MAJOR: i32 = 101;
pub(super) const TRANSPOSE: i32 = 112;
pub(super) const CONJUGATE_TRANSPOSE: i32 = 113;
/// ATLAS's conjugate without transposing.
pub(super) const CONJUGATE_ONLY: i32 = 114;
pub(super) const UPPER: i32 = 121;
pub(super) const UNIT_DIAGONAL: i32 = 132;
pub(super) const LEFT_SIDE: i32 = 141;

/// `float`, `double` or a complex pair of either.
pub(super) trait Number:
    Copy
    + PartialEq
    + 'static
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    type Part: Real;
    /// How CBLAS passes a number of this kind: real ones by value, complex ones by address.
    type Argument: Copy;
    const ZERO: Self;
    const ONE: Self;
    unsafe fn argument(argument: Self::Argument) -> Self;
    fn from_part(part: Self::Part) -> Self;
    fn conjugate(self) -> Self;
    /// The real part.
    fn part(self) -> Self::Part;
    /// `|real| + |imaginary|`, BLAS's cheap size.
    fn size(self) -> Self::Part;
    /// The squared magnitude.
    fn power(self) -> Self::Part;
}

macro_rules! real_number {
    ($kind:ty) => {
        impl Number for $kind {
            type Part = $kind;
            type Argument = $kind;
            const ZERO: $kind = 0.0;
            const ONE: $kind = 1.0;
            #[inline(always)]
            unsafe fn argument(argument: $kind) -> $kind {
                argument
            }
            #[inline(always)]
            fn from_part(part: $kind) -> $kind {
                part
            }
            #[inline(always)]
            fn conjugate(self) -> $kind {
                self
            }
            #[inline(always)]
            fn part(self) -> $kind {
                self
            }
            #[inline(always)]
            fn size(self) -> $kind {
                <$kind>::abs(self)
            }
            #[inline(always)]
            fn power(self) -> $kind {
                self * self
            }
        }
    };
}

real_number!(f32);
real_number!(f64);

impl<T: Real> Number for Complex<T> {
    type Part = T;
    type Argument = *const Complex<T>;
    const ZERO: Self = Complex {
        real: T::ZERO,
        imaginary: T::ZERO,
    };
    const ONE: Self = Complex {
        real: T::ONE,
        imaginary: T::ZERO,
    };
    unsafe fn argument(argument: *const Complex<T>) -> Self {
        argument.read_unaligned()
    }
    fn from_part(part: T) -> Self {
        Complex::new(part, T::ZERO)
    }
    fn conjugate(self) -> Self {
        Complex::conjugate(self)
    }
    fn part(self) -> T {
        self.real
    }
    fn size(self) -> T {
        self.real.abs() + self.imaginary.abs()
    }
    fn power(self) -> T {
        Complex::power(self)
    }
}

/// A BLAS vector: a negative step starts at the far end.
#[derive(Clone, Copy)]
pub(super) struct Vector<T> {
    base: *mut T,
    step: isize,
}

impl<T: Copy> Vector<T> {
    pub(super) unsafe fn new(base: *const T, step: i32, count: usize) -> Vector<T> {
        let step = step as isize;
        let base = base as *mut T;
        let base = if step < 0 {
            base.offset(-step * count.saturating_sub(1) as isize)
        } else {
            base
        };
        Vector { base, step }
    }

    #[inline(always)]
    pub(super) unsafe fn get(&self, index: usize) -> T {
        self.base.offset(index as isize * self.step).read_unaligned()
    }

    #[inline(always)]
    pub(super) unsafe fn set(&self, index: usize, value: T) {
        self.base.offset(index as isize * self.step).write_unaligned(value);
    }

    pub(super) unsafe fn gather(&self, count: usize) -> Vec<T> {
        (0..count).map(|index| self.get(index)).collect()
    }
}

/// Where the elements of a matrix lie.
#[derive(Clone, Copy)]
pub(super) enum Layout {
    Full {
        leading: usize,
    },
    /// One triangle, its columns (or rows) one after the other.
    Packed {
        upper: bool,
        size: usize,
    },
    /// The diagonals from `below` under the main one to `above` over it.
    Band {
        below: usize,
        above: usize,
        leading: usize,
    },
}

/// A matrix in memory, addressed by logical row and column.
#[derive(Clone, Copy)]
pub(super) struct Stored<T> {
    base: *mut T,
    layout: Layout,
    row_major: bool,
}

impl<T: Number> Stored<T> {
    pub(super) fn new(base: *const T, layout: Layout, order: i32) -> Stored<T> {
        Stored {
            base: base as *mut T,
            layout,
            row_major: order == ROW_MAJOR,
        }
    }

    pub(super) fn full(base: *const T, leading: i32, order: i32) -> Stored<T> {
        Stored::new(
            base,
            Layout::Full {
                leading: leading.max(0) as usize,
            },
            order,
        )
    }

    /// The element's address, or `None` outside the stored diagonals.
    #[inline(always)]
    fn address(&self, row: usize, column: usize) -> Option<*mut T> {
        let place = match self.layout {
            Layout::Full { leading } => {
                if self.row_major {
                    row * leading + column
                } else {
                    column * leading + row
                }
            }
            Layout::Packed { upper, size } => {
                // Row-major upper is column-major lower of the mirrored matrix, and the other way round.
                let (row, column, upper) = if self.row_major {
                    (column, row, !upper)
                } else {
                    (row, column, upper)
                };
                if upper {
                    column * (column + 1) / 2 + row
                } else {
                    column * (2 * size - column - 1) / 2 + row
                }
            }
            Layout::Band { below, above, leading } => {
                if row > column + below || column > row + above {
                    return None;
                }
                if self.row_major {
                    row * leading + below + column - row
                } else {
                    column * leading + above + row - column
                }
            }
        };
        Some(unsafe { self.base.add(place) })
    }

    #[inline(always)]
    pub(super) unsafe fn get(&self, row: usize, column: usize) -> T {
        self.address(row, column)
            .map_or(T::ZERO, |address| address.read_unaligned())
    }

    #[inline(always)]
    pub(super) unsafe fn set(&self, row: usize, column: usize, value: T) {
        if let Some(address) = self.address(row, column) {
            address.write_unaligned(value);
        }
    }

    /// The element of a symmetric (or Hermitian) matrix of which only one triangle is stored.
    #[inline(always)]
    pub(super) unsafe fn mirrored(&self, row: usize, column: usize, upper: bool, hermitian: bool) -> T {
        let stored = if upper { row <= column } else { row >= column };
        let value = if stored {
            self.get(row, column)
        } else {
            self.get(column, row)
        };
        match (hermitian, stored, row == column) {
            (true, _, true) => T::from_part(value.part()),
            (true, false, _) => value.conjugate(),
            _ => value,
        }
    }

    /// The element of a triangular matrix.
    #[inline(always)]
    pub(super) unsafe fn triangular(&self, row: usize, column: usize, upper: bool, unit: bool) -> T {
        if row == column && unit {
            T::ONE
        } else if (upper && row > column) || (!upper && row < column) {
            T::ZERO
        } else {
            self.get(row, column)
        }
    }

    /// Element of the matrix after the CBLAS transpose code, through `element`.
    #[inline(always)]
    pub(super) fn transposed(transpose: i32, row: usize, column: usize, element: impl Fn(usize, usize) -> T) -> T {
        match transpose {
            TRANSPOSE => element(column, row),
            CONJUGATE_TRANSPOSE => element(column, row).conjugate(),
            CONJUGATE_ONLY => element(row, column).conjugate(),
            _ => element(row, column),
        }
    }
}

/// The function a program set to hear about bad parameters.
static ERROR_HOOK: AtomicUsize = AtomicUsize::new(0);

/// `SetBLASParamErrorProc`.
pub(super) extern "C" fn set_error_hook(hook: usize) {
    ERROR_HOOK.store(hook, Ordering::Relaxed);
}

/// Tells the program's hook about a parameter outside the CBLAS codes.
pub(super) fn report_bad_parameter(routine: &std::ffi::CStr, position: i32) {
    let hook = ERROR_HOOK.load(Ordering::Relaxed);
    if hook == 0 {
        crate::log!("BLAS: parameter {position} of {routine:?} is not a CBLAS code");
        return;
    }
    let hook: extern "C" fn(*const libc::c_char, *const libc::c_char, *const i32, *const i32) =
        unsafe { std::mem::transmute(hook) };
    let value = 0i32;
    hook(c"".as_ptr(), routine.as_ptr(), &position, &value);
}

/// Whether the codes of a call are CBLAS ones; reports the first that is not.
pub(super) fn checked(routine: &std::ffi::CStr, codes: &[(i32, std::ops::RangeInclusive<i32>)]) -> bool {
    for (position, (code, allowed)) in codes.iter().enumerate() {
        if !allowed.contains(code) {
            report_bad_parameter(routine, position as i32 + 1);
            return false;
        }
    }
    true
}
