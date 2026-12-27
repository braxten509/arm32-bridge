//! BNNS operations that need no filter: matrix multiply, transpose and copy.
//!
//! Used by `super::register`. Uses `super` for tensors, `super::filters::matrix_of` and `loader::symbols`.
//!
//! Main parts, in order: `copy`, `transpose`, matrix multiply, and `register`.

use super::filters::matrix_of;
use super::{described, NdArray, COLUMN_MAJOR_MATRIX};
use crate::loader::symbols::Registry;

const DONE: i32 = 0;
const FAILED: i32 = -1;

unsafe extern "C" fn copy(target: *const NdArray, source: *const NdArray, _parameters: usize) -> i32 {
    let (Some((to, target)), Some((from, source))) = (described(target), described(source)) else {
        return FAILED;
    };
    if to.data.is_null() || from.data.is_null() || target.count() != source.count() {
        return FAILED;
    }
    target.store(to.data, &source.load(from.data));
    DONE
}

/// Writes the source with two of its dimensions exchanged.
unsafe extern "C" fn transpose(
    target: *const NdArray,
    source: *const NdArray,
    first: usize,
    second: usize,
    _parameters: usize,
) -> i32 {
    let (Some((to, target)), Some((from, source))) = (described(target), described(source)) else {
        return FAILED;
    };
    let rank = source.sizes.len();
    if to.data.is_null() || from.data.is_null() || first >= rank || second >= rank {
        return FAILED;
    }
    if target.count() != source.count() {
        return FAILED;
    }
    let values = source.load(from.data);
    let mut sizes = source.sizes.clone();
    sizes.swap(first, second);
    let mut made = vec![0.0; values.len()];
    for (index, &value) in values.iter().enumerate() {
        let mut rest = index;
        let mut place: Vec<usize> = source
            .sizes
            .iter()
            .map(|&size| {
                let part = rest % size;
                rest /= size;
                part
            })
            .collect();
        place.swap(first, second);
        let moved = place
            .iter()
            .zip(&sizes)
            .rev()
            .fold(0, |moved, (&part, &size)| moved * size + part);
        made[moved] = value;
    }
    target.store(to.data, &made);
    DONE
}

unsafe extern "C" fn multiply(
    transpose_first: bool,
    transpose_second: bool,
    alpha: f32,
    first: *const NdArray,
    second: *const NdArray,
    output: *const NdArray,
    _workspace: usize,
    _parameters: usize,
) -> i32 {
    let (Some((left, first)), Some((right, second)), Some((out, output))) =
        (described(first), described(second), described(output))
    else {
        return FAILED;
    };
    if left.data.is_null() || right.data.is_null() || out.data.is_null() {
        return FAILED;
    }
    let column_major = |array: &NdArray| array.layout == COLUMN_MAJOR_MATRIX;
    let mut one = matrix_of(&first.load(left.data), &first, column_major(&left), 0);
    let mut two = matrix_of(&second.load(right.data), &second, column_major(&right), 0);
    if transpose_first {
        one = one.transposed();
    }
    if transpose_second {
        two = two.transposed();
    }
    let Some(mut product) = one.times(&two, alpha) else {
        return FAILED;
    };
    if column_major(&out) {
        product = product.transposed();
    }
    if product.values.len() != output.count() {
        return FAILED;
    }
    output.store(out.data, &product.values);
    DONE
}

/// No working memory is asked of the program.
extern "C" fn multiply_workspace(
    _transpose_first: bool,
    _transpose_second: bool,
    _alpha: f32,
    _first: usize,
    _second: usize,
    _output: usize,
    _parameters: usize,
) -> isize {
    0
}

/// Registers the filterless operations.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSCopy", copy as usize);
    registry.function("BNNSTranspose", transpose as usize);
    registry.function("BNNSMatMul", multiply as usize);
    registry.function("BNNSMatMulWorkspaceSize", multiply_workspace as usize);
}
