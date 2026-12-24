//! Apple's `simd` matrix inversion (`__invert_*`) and `matrix_identity_float4x4`.
//!
//! Used by `super::register`. Uses `crate::loader::symbols`.
//!
//! Matrices are stored column by column. Clang passes one in vector registers (v0-v3) when
//! each column is one register: all float matrices and `double2x2`. Rust's own calls would
//! pass most of those through pointers, so a few instructions move them to memory and back.
//!
//! A `double3` or `double4` column is too wide for a register, so those matrices really do
//! go in and out through pointers. A matrix with no inverse gives infinities and
//! not-numbers, as dividing by zero does.
//!
//! Main parts, in order: the register entry points, matrix layouts, `register`, the
//! `__invert_*` work functions, and the elimination they share.

use crate::loader::symbols::{leak, Registry};

/// Declares the entry point a game calls with a matrix in v0-v3: the registers are laid
/// out as four 16-byte columns in memory, `$work` inverts them there, and they go back.
macro_rules! in_registers {
    ($entry:ident, $work:ident) => {
        std::arch::global_asm!(
            concat!(".globl ", stringify!($entry)),
            ".p2align 2",
            concat!(stringify!($entry), ":"),
            "stp x29, x30, [sp, #-80]!",
            "mov x29, sp",
            "stp q0, q1, [sp, #16]",
            "stp q2, q3, [sp, #48]",
            "add x0, sp, #16",
            "bl {work}",
            "ldp q0, q1, [sp, #16]",
            "ldp q2, q3, [sp, #48]",
            "ldp x29, x30, [sp], #80",
            "ret",
            work = sym $work,
        );
        extern "C" {
            fn $entry();
        }
    };
}

// `float2` columns sit in the low half of their registers.
in_registers!(ios_invert_float_two, invert_float_two);
in_registers!(ios_invert_float_three, invert_float_three);
in_registers!(ios_invert_float_four, invert_float_four);
in_registers!(ios_invert_double_two, invert_double_two);

/// `simd_double3x3`: each column takes the room of four doubles.
#[repr(C)]
struct DoubleThree {
    columns: [[f64; 4]; 3],
}

#[repr(C)]
struct DoubleFour {
    columns: [[f64; 4]; 4],
}

/// `matrix_float4x4` is aligned like its vector columns.
#[repr(C, align(16))]
struct IdentityFour([[f32; 4]; 4]);

pub(super) fn register(registry: &mut Registry) {
    registry.function("__invert_f2", ios_invert_float_two as usize);
    registry.function("__invert_f3", ios_invert_float_three as usize);
    registry.function("__invert_f4", ios_invert_float_four as usize);
    registry.function("__invert_d2", ios_invert_double_two as usize);
    registry.function("__invert_d3", invert_double_three as usize);
    registry.function("__invert_d4", invert_double_four as usize);
    let identity = IdentityFour([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);
    registry.data("matrix_identity_float4x4", leak(identity));
}

extern "C" fn invert_float_two(columns: &mut [[f32; 4]; 2]) {
    *columns = invert_floats(*columns);
}

extern "C" fn invert_float_three(columns: &mut [[f32; 4]; 3]) {
    *columns = invert_floats(*columns);
}

extern "C" fn invert_float_four(columns: &mut [[f32; 4]; 4]) {
    *columns = invert_floats(*columns);
}

extern "C" fn invert_double_two(columns: &mut [[f64; 2]; 2]) {
    *columns = invert(*columns);
}

extern "C" fn invert_double_three(matrix: DoubleThree) -> DoubleThree {
    DoubleThree {
        columns: invert(matrix.columns),
    }
}

extern "C" fn invert_double_four(matrix: DoubleFour) -> DoubleFour {
    DoubleFour {
        columns: invert(matrix.columns),
    }
}

/// Float matrices are worked out in double precision and rounded at the end.
fn invert_floats<const SIZE: usize, const LANES: usize>(columns: [[f32; LANES]; SIZE]) -> [[f32; LANES]; SIZE] {
    invert(columns.map(|column| column.map(f64::from))).map(|column| column.map(|value| value as f32))
}

/// Inverts a matrix by Gauss-Jordan elimination, largest pivot first.
///
/// The matrix is the `SIZE` lanes at the start of each column; spare lanes come back zero.
///
/// Working on columns as if they were rows is right: the inverse of a transposed
/// matrix is the transposed inverse.
fn invert<const SIZE: usize, const LANES: usize>(mut matrix: [[f64; LANES]; SIZE]) -> [[f64; LANES]; SIZE] {
    let mut inverse = [[0.0; LANES]; SIZE];
    for (i, row) in inverse.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    for column in 0..SIZE {
        let mut pivot = column;
        for row in column + 1..SIZE {
            if matrix[row][column].abs() > matrix[pivot][column].abs() {
                pivot = row;
            }
        }
        matrix.swap(column, pivot);
        inverse.swap(column, pivot);
        let scale = matrix[column][column];
        for i in 0..SIZE {
            matrix[column][i] /= scale;
            inverse[column][i] /= scale;
        }
        for row in (0..SIZE).filter(|&row| row != column) {
            let factor = matrix[row][column];
            for i in 0..SIZE {
                matrix[row][i] -= factor * matrix[column][i];
                inverse[row][i] -= factor * inverse[column][i];
            }
        }
    }
    inverse
}
