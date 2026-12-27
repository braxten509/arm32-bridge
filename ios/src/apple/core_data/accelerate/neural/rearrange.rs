//! The BNNS permute and padding layers, which move values without changing them.
//!
//! Used by `super::register`. Uses `super::filters` for `Filter`, `super::layer_kinds` for `Taps`,
//! `super` for tensors and `loader::symbols`.
//!
//! Main parts, in order: permute, padding and `register`.

use super::filters::{finish, Filter, FilterParameters, Work};
use super::layer_kinds::Taps;
use super::{Activation, NdArray, Shape, MOST_DIMENSIONS};
use crate::loader::symbols::Registry;

// `BNNSPaddingMode`.
const CONSTANT: u32 = 0;
const REFLECT: u32 = 1;
const SYMMETRIC: u32 = 2;

/// Apple's `BNNSLayerParametersPermute`.
#[repr(C)]
#[derive(Clone, Copy)]
struct PermuteParameters {
    input: NdArray,
    output: NdArray,
    permutation: [usize; MOST_DIMENSIONS],
}

/// Apple's `BNNSLayerParametersPadding`.
#[repr(C)]
#[derive(Clone, Copy)]
struct PaddingParameters {
    input: NdArray,
    output: NdArray,
    activation: Activation,
    /// Values added before and after each dimension.
    padding: [[usize; 2]; MOST_DIMENSIONS],
    mode: u32,
    /// The bits of the constant, in the output's number type.
    value: u32,
}

/// The output index's coordinates.
fn coordinates(mut index: usize, sizes: &[usize]) -> Vec<usize> {
    sizes
        .iter()
        .map(|&size| {
            let coordinate = index % size;
            index /= size;
            coordinate
        })
        .collect()
}

/// Output dimension `d` takes input dimension `permutation[d]`; when only the opposite direction fits
/// the two shapes, that one is used.
fn permutation_taps(input: &Shape, output: &Shape, permutation: &[usize]) -> Option<Taps> {
    let rank = input.sizes.len();
    let permutation = permutation.get(..rank)?;
    let mut seen = vec![false; rank];
    for &dimension in permutation {
        *seen.get_mut(dimension)? = true;
    }
    (seen.iter().all(|&seen| seen) && output.count() == input.count()).then_some(())?;
    let forward = (0..rank).all(|axis| output.size(axis) == input.sizes[permutation[axis]]);
    let mut from = permutation.to_vec();
    if !forward {
        for (target, &source) in permutation.iter().enumerate() {
            from[source] = target;
        }
        (0..rank)
            .all(|axis| output.size(axis) == input.sizes[from[axis]])
            .then_some(())?;
    }
    let sizes: Vec<usize> = from.iter().map(|&axis| input.sizes[axis]).collect();
    let taps = (0..input.count())
        .map(|target| {
            let mut place = vec![0; rank];
            for (axis, coordinate) in coordinates(target, &sizes).into_iter().enumerate() {
                place[from[axis]] = coordinate;
            }
            let source = (0..rank)
                .rev()
                .fold(0, |index, axis| index * input.sizes[axis] + place[axis]);
            (target, source, 1.0)
        })
        .collect();
    Some(Taps {
        base: vec![0.0; input.count()],
        taps,
    })
}

/// The input coordinate a padded coordinate reads, or `None` for the constant.
fn padded_source(coordinate: usize, before: usize, length: usize, mode: u32) -> Option<usize> {
    let at = coordinate as isize - before as isize;
    let length = length as isize;
    if (0..length).contains(&at) {
        return Some(at as usize);
    }
    let source = match mode {
        // Mirrored about the edge value, which is not repeated.
        REFLECT if length > 1 => {
            let period = 2 * (length - 1);
            let at = at.rem_euclid(period);
            at.min(period - at)
        }
        // Mirrored about the edge itself, which repeats the edge value.
        SYMMETRIC => {
            let period = 2 * length;
            let at = at.rem_euclid(period);
            at.min(period - 1 - at)
        }
        REFLECT => 0,
        _ => return None,
    };
    Some(source as usize)
}

fn padding_taps(input: &Shape, output: &Shape, layer: &PaddingParameters) -> Option<Taps> {
    let rank = output.sizes.len();
    let fits =
        (0..rank).all(|axis| output.sizes[axis] == input.size(axis) + layer.padding[axis][0] + layer.padding[axis][1]);
    (fits && layer.mode <= SYMMETRIC).then_some(())?;
    let constant = match output.numbers.kind {
        super::Kind::Float => f32::from_bits(layer.value),
        super::Kind::Int8 => f32::from(layer.value as u8 as i8),
        _ => layer.value as i32 as f32,
    };
    let mut made = Taps {
        base: vec![0.0; output.count()],
        taps: Vec::new(),
    };
    for target in 0..output.count() {
        let mut source = Some((0, 1));
        for (axis, coordinate) in coordinates(target, &output.sizes).into_iter().enumerate() {
            let length = input.size(axis);
            source = source.and_then(|(index, step)| {
                let at = padded_source(coordinate, layer.padding[axis][0], length, layer.mode)?;
                Some((index + at * step, step * length))
            });
        }
        match source {
            Some((source, _)) => made.taps.push((target, source, 1.0)),
            None if layer.mode == CONSTANT => made.base[target] = constant,
            None => return None,
        }
    }
    Some(made)
}

unsafe extern "C" fn create_permute(
    layer: *const PermuteParameters,
    _parameters: *const FilterParameters,
) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    finish((|| {
        let (input, output) = (Shape::of(&layer.input)?, Shape::of(&layer.output)?);
        let taps = permutation_taps(&input, &output, &layer.permutation)?;
        Some(Filter {
            inputs: vec![input],
            output,
            activation: Activation::NONE,
            work: Work::Layer(Box::new(taps)),
        })
    })())
}

unsafe extern "C" fn create_padding(
    layer: *const PaddingParameters,
    _parameters: *const FilterParameters,
) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    finish((|| {
        let (input, output) = (Shape::of(&layer.input)?, Shape::of(&layer.output)?);
        let taps = padding_taps(&input, &output, &layer)?;
        Some(Filter {
            inputs: vec![input],
            output,
            activation: layer.activation,
            work: Work::Layer(Box::new(taps)),
        })
    })())
}

/// Registers the permute and padding creators.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSFilterCreateLayerPermute", create_permute as usize);
    registry.function("BNNSFilterCreateLayerPadding", create_padding as usize);
}
