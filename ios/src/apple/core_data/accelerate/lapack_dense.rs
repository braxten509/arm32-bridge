//! What the LAPACK routines share: dense column-major matrices, argument checks and workspace answers.
//!
//! Used by `super::linear_solve`, `super::lapack_symmetric`, `super::least_squares`, `super::eigen`,
//! `super::eigen_general` and `super::singular`. Uses `super::samples`.
//!
//! Every argument arrives by address, integers are 32 bits, and matrices are stored column by column.
//! The work itself runs in double precision for both the `s` and `d` routines.
//!
//! Main parts, in order: `Dense`, reading and writing the caller's matrices, the argument and
//! workspace helpers, `ilaenv_`, and name registration.

use super::samples::Real;
use crate::loader::symbols::Registry;

/// The block size `ilaenv_` recommends, and the other tuning answers LAPACK documents.
pub(super) const BLOCK_SIZE: i32 = 64;
const SMALLEST_BLOCK: i32 = 2;
const CROSSOVER_SIZE: i32 = 128;
const SHIFT_COUNT: i32 = 6;
const SMALL_PROBLEM: i32 = 25;

/// A matrix copied out of the caller's memory.
#[derive(Clone)]
pub(super) struct Dense {
    pub(super) rows: usize,
    pub(super) columns: usize,
    /// Column after column, without gaps.
    pub(super) values: Vec<f64>,
}

impl Dense {
    pub(super) fn zero(rows: usize, columns: usize) -> Dense {
        Dense {
            rows,
            columns,
            values: vec![0.0; rows * columns],
        }
    }

    pub(super) fn identity(size: usize) -> Dense {
        let mut matrix = Dense::zero(size, size);
        for index in 0..size {
            matrix[(index, index)] = 1.0;
        }
        matrix
    }

    pub(super) unsafe fn read<T: Real>(base: *const T, leading: usize, rows: usize, columns: usize) -> Dense {
        let mut matrix = Dense::zero(rows, columns);
        for column in 0..columns {
            for row in 0..rows {
                matrix[(row, column)] = base.add(column * leading + row).read_unaligned().double();
            }
        }
        matrix
    }

    pub(super) unsafe fn write<T: Real>(&self, base: *mut T, leading: usize) {
        for column in 0..self.columns {
            for row in 0..self.rows {
                base.add(column * leading + row)
                    .write_unaligned(T::from_double(self[(row, column)]));
            }
        }
    }

    pub(super) fn transposed(&self) -> Dense {
        let mut matrix = Dense::zero(self.columns, self.rows);
        for column in 0..self.columns {
            for row in 0..self.rows {
                matrix[(column, row)] = self[(row, column)];
            }
        }
        matrix
    }

    pub(super) fn column(&self, column: usize) -> &[f64] {
        &self.values[column * self.rows..][..self.rows]
    }

    pub(super) fn swap_rows(&mut self, first: usize, second: usize) {
        for column in 0..self.columns {
            self.values
                .swap(column * self.rows + first, column * self.rows + second);
        }
    }
}

impl std::ops::Index<(usize, usize)> for Dense {
    type Output = f64;
    #[inline(always)]
    fn index(&self, (row, column): (usize, usize)) -> &f64 {
        &self.values[column * self.rows + row]
    }
}

impl std::ops::IndexMut<(usize, usize)> for Dense {
    #[inline(always)]
    fn index_mut(&mut self, (row, column): (usize, usize)) -> &mut f64 {
        &mut self.values[column * self.rows + row]
    }
}

/// A character argument, upper-cased.
pub(super) unsafe fn letter(option: *const u8) -> u8 {
    option.read().to_ascii_uppercase()
}

pub(super) unsafe fn integer(value: *const i32) -> i32 {
    value.read_unaligned()
}

pub(super) unsafe fn report(info: *mut i32, value: i32) {
    info.write_unaligned(value);
}

/// Answers `info = -position` for the first argument that fails its test; whether all passed.
pub(super) unsafe fn legal(info: *mut i32, tests: &[(i32, bool)]) -> bool {
    match tests.iter().find(|(_, passed)| !passed) {
        Some(&(position, _)) => {
            report(info, -position);
            false
        }
        None => {
            report(info, 0);
            true
        }
    }
}

/// Whether a workspace length is one the routine can take: -1, which only asks, or at least `smallest` and 1.
pub(super) fn workspace_is_enough(length: i32, smallest: usize) -> bool {
    length == -1 || usize::try_from(length).is_ok_and(|length| length >= smallest.max(1))
}

/// Writes the best size into `work[0]`.
pub(super) unsafe fn answer_size<T: Real>(work: *mut T, best: usize) {
    if !work.is_null() {
        work.write_unaligned(T::from_double(best.max(1) as f64));
    }
}

/// Handles `lwork`, and says whether the call ends here: it only asked for the best size, or `lwork` is below
/// `smallest`, which is answered with `info = -position` and `work` untouched.
pub(super) unsafe fn workspace_ends_call<T: Real>(
    work: *mut T,
    lwork: *const i32,
    info: *mut i32,
    position: i32,
    smallest: usize,
    best: usize,
) -> bool {
    let length = integer(lwork);
    if !workspace_is_enough(length, smallest) {
        report(info, -position);
        return true;
    }
    answer_size(work, best);
    length == -1
}

/// The tuning questions LAPACK's routines ask.
extern "C" fn tuning(
    question: *const i32,
    _name: *const u8,
    _options: *const u8,
    first: *const i32,
    second: *const i32,
    _third: *const i32,
    _fourth: *const i32,
) -> i32 {
    unsafe {
        match integer(question) {
            1 => BLOCK_SIZE,
            2 => SMALLEST_BLOCK,
            3 => CROSSOVER_SIZE,
            4 => SHIFT_COUNT,
            5 => 2,
            6 => (integer(first).min(integer(second)) as f32 * 1.6) as i32,
            7 | 10 | 11 => 1,
            8 => 50,
            9 => SMALL_PROBLEM,
            12..=16 => 75,
            _ => -1,
        }
    }
}

/// Registers a routine under both of Apple's names: `sgesv_` and, for the newer interface, `sgesv`
/// (the loader takes `$NEWLAPACK` off the end).
pub(super) fn routine(registry: &mut Registry, name: &str, address: usize) {
    registry.function(name, address);
    registry.function(&format!("{name}_"), address);
}

pub(super) fn register(registry: &mut Registry) {
    routine(registry, "ilaenv", tuning as usize);
}
