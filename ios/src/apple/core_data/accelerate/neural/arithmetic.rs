//! The BNNS arithmetic layers: one, two or three tensors combined value by value, both ways.
//!
//! Used by `super::filters` and `super::register`. Uses `super::filters` for `Filter`,
//! `super::layer_kinds` for batches and broadcasting, `super` for tensors and `loader::symbols`.
//!
//! Main parts, in order: the parameters, the functions and their slopes, `Arithmetic`, the creator, the
//! two apply functions and `register`.

use super::filters::{finish, Filter, FilterParameters, Work};
use super::layer_kinds::{broadcast, load_batch, store_batch, Gradients, Layer};
use super::{Activation, NdArray, Shape};
use crate::loader::symbols::Registry;

/// `BNNSDescriptorType`: one value per batch entry; the others stay put for the whole batch.
const SAMPLE: u32 = 0;

const ADD: u32 = 0;
const SUBTRACT: u32 = 1;
const MULTIPLY: u32 = 2;
const DIVIDE: u32 = 3;
const POWER: u32 = 21;
const MULTIPLY_ADD: u32 = 28;
const MINIMUM: u32 = 29;
const MAXIMUM: u32 = 30;
const SELECT: u32 = 31;

extern "C" {
    fn erff(value: f32) -> f32;
}

/// One operand or the result: Apple's descriptor and its `BNNSDescriptorType`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Operand {
    array: NdArray,
    kind: u32,
}

/// Apple's `BNNSLayerParametersArithmetic`. The fields point at the operands followed by the result.
#[repr(C)]
#[derive(Clone, Copy)]
struct Parameters {
    function: u32,
    fields: *const Operand,
    activation: Activation,
}

/// How many operands a function takes, or `None` for a function not carried out.
fn operand_count(function: u32) -> Option<usize> {
    match function {
        4..=20 | 22..=27 | 34..=36 | 40 => Some(1),
        ADD | SUBTRACT | MULTIPLY | DIVIDE | POWER | MINIMUM | MAXIMUM => Some(2),
        MULTIPLY_ADD | SELECT => Some(3),
        _ => None,
    }
}

fn value_of(function: u32, operands: &[f32]) -> f32 {
    let first = operands[0];
    let second = operands.get(1).copied().unwrap_or(0.0);
    let third = operands.get(2).copied().unwrap_or(0.0);
    match function {
        ADD => first + second,
        SUBTRACT => first - second,
        MULTIPLY => first * second,
        DIVIDE => first / second,
        4 => first.sqrt(),
        5 => 1.0 / first.sqrt(),
        6 => first.ceil(),
        7 => first.floor(),
        8 => first.round(),
        9 => first.sin(),
        10 => first.cos(),
        11 => first.tan(),
        12 => first.asin(),
        13 => first.acos(),
        14 => first.atan(),
        15 => first.sinh(),
        16 => first.cosh(),
        17 => first.tanh(),
        18 => first.asinh(),
        19 => first.acosh(),
        20 => first.atanh(),
        POWER => first.powf(second),
        22 => first.exp(),
        23 => first.exp2(),
        24 => first.ln(),
        25 => first.log2(),
        26 => first.abs(),
        27 => {
            if first == 0.0 {
                0.0
            } else {
                first.signum()
            }
        }
        MULTIPLY_ADD => first * second + third,
        MINIMUM => first.min(second),
        MAXIMUM => first.max(second),
        SELECT => {
            if first != 0.0 {
                second
            } else {
                third
            }
        }
        34 => -first,
        35 => 1.0 / first,
        36 => first * first,
        _ => unsafe { erff(first) },
    }
}

/// The slope of the result against each operand.
fn slopes(function: u32, operands: &[f32]) -> [f32; 3] {
    let x = operands[0];
    let y = operands.get(1).copied().unwrap_or(0.0);
    let step = |on: bool| if on { 1.0 } else { 0.0 };
    let only = |slope: f32| [slope, 0.0, 0.0];
    match function {
        ADD => [1.0, 1.0, 0.0],
        SUBTRACT => [1.0, -1.0, 0.0],
        MULTIPLY => [y, x, 0.0],
        DIVIDE => [1.0 / y, -x / (y * y), 0.0],
        4 => only(0.5 / x.sqrt()),
        5 => only(-0.5 / (x * x.sqrt())),
        6..=8 | 27 => only(0.0),
        9 => only(x.cos()),
        10 => only(-x.sin()),
        11 => only(1.0 + x.tan() * x.tan()),
        12 => only(1.0 / (1.0 - x * x).sqrt()),
        13 => only(-1.0 / (1.0 - x * x).sqrt()),
        14 => only(1.0 / (1.0 + x * x)),
        15 => only(x.cosh()),
        16 => only(x.sinh()),
        17 => only(1.0 - x.tanh() * x.tanh()),
        18 => only(1.0 / (x * x + 1.0).sqrt()),
        19 => only(1.0 / (x * x - 1.0).sqrt()),
        20 => only(1.0 / (1.0 - x * x)),
        POWER => {
            let by_exponent = if x > 0.0 { x.powf(y) * x.ln() } else { 0.0 };
            [y * x.powf(y - 1.0), by_exponent, 0.0]
        }
        22 => only(x.exp()),
        23 => only(x.exp2() * std::f32::consts::LN_2),
        24 => only(1.0 / x),
        25 => only(1.0 / (x * std::f32::consts::LN_2)),
        26 => only(x.signum()),
        MULTIPLY_ADD => [y, x, 1.0],
        MINIMUM => [step(x <= y), step(x > y), 0.0],
        MAXIMUM => [step(x >= y), step(x < y), 0.0],
        SELECT => [0.0, step(x != 0.0), step(x == 0.0)],
        34 => only(-1.0),
        35 => only(-1.0 / (x * x)),
        36 => only(2.0 * x),
        _ => only(std::f32::consts::FRAC_2_SQRT_PI * (-x * x).exp()),
    }
}

pub(super) struct Arithmetic {
    function: u32,
    /// For each operand, which of its values each output value reads.
    maps: Vec<Vec<usize>>,
    kinds: Vec<u32>,
    /// The descriptors' own data, read when a program passes no buffer for an operand.
    data: Vec<*const u8>,
}

impl Arithmetic {
    fn operands(&self, loaded: &[Vec<f32>], index: usize) -> Option<[f32; 3]> {
        let mut values = [0.0; 3];
        for ((value, map), input) in values.iter_mut().zip(&self.maps).zip(loaded) {
            *value = *input.get(map[index])?;
        }
        Some(values)
    }
}

impl Layer for Arithmetic {
    fn forward(&self, loaded: &[Vec<f32>]) -> Option<Vec<f32>> {
        let count = self.maps.first()?.len();
        (0..count)
            .map(|index| {
                let operands = self.operands(loaded, index)?;
                Some(value_of(self.function, &operands[..self.maps.len()]))
            })
            .collect()
    }

    fn backward(&self, inputs: &[Vec<Vec<f32>>], deltas: &[Vec<f32>]) -> Option<Gradients> {
        let mut made = Gradients::default();
        for (entry, delta) in inputs.iter().zip(deltas) {
            let mut backs: Vec<Vec<f32>> = entry.iter().map(|input| vec![0.0; input.len()]).collect();
            for (index, &change) in delta.iter().enumerate() {
                let operands = self.operands(entry, index)?;
                let slopes = slopes(self.function, &operands[..self.maps.len()]);
                for ((back, map), slope) in backs.iter_mut().zip(&self.maps).zip(slopes) {
                    back[map[index]] += change * slope;
                }
            }
            made.inputs.push(backs);
        }
        Some(made)
    }
}

unsafe extern "C" fn create(layer: *const Parameters, _parameters: *const FilterParameters) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    finish((|| {
        let count = operand_count(layer.function)?;
        (!layer.fields.is_null()).then_some(())?;
        let operands: Vec<Operand> = (0..=count)
            .map(|index| layer.fields.add(index).read_unaligned())
            .collect();
        let (result, operands) = operands.split_last()?;
        let output = Shape::of(&result.array)?;
        let mut inputs = Vec::with_capacity(count);
        let mut maps = Vec::with_capacity(count);
        for operand in operands {
            let shape = Shape::of(&operand.array)?;
            maps.push(broadcast(&shape.sizes, &output.sizes)?);
            inputs.push(shape);
        }
        Some(Filter {
            inputs,
            output,
            activation: layer.activation,
            work: Work::Arithmetic(Arithmetic {
                function: layer.function,
                maps,
                kinds: operands.iter().map(|operand| operand.kind).collect(),
                data: operands.iter().map(|operand| operand.array.data.cast_const()).collect(),
            }),
        })
    })())
}

/// The batch of every operand: `[entry][operand]`.
unsafe fn load_operands(
    filter: &Filter,
    layer: &Arithmetic,
    batch: usize,
    count: usize,
    buffers: *const *const u8,
    strides: *const usize,
) -> Option<Vec<Vec<Vec<f32>>>> {
    if count != filter.inputs.len() {
        return None;
    }
    let mut operands = Vec::with_capacity(count);
    for (index, shape) in filter.inputs.iter().enumerate() {
        let given = if buffers.is_null() {
            std::ptr::null()
        } else {
            *buffers.add(index)
        };
        let data = if given.is_null() { layer.data[index] } else { given };
        if data.is_null() {
            return None;
        }
        let stride = if strides.is_null() { 0 } else { *strides.add(index) };
        let entries = if layer.kinds[index] == SAMPLE {
            load_batch(shape, data, stride, batch)
        } else {
            vec![shape.load(data); batch]
        };
        operands.push(entries);
    }
    Some(
        (0..batch)
            .map(|entry| operands.iter().map(|operand| operand[entry].clone()).collect())
            .collect(),
    )
}

/// The forward results of a batch after the activation, with the values before it.
fn forward_batch(filter: &Filter, layer: &Arithmetic, entries: &[Vec<Vec<f32>>]) -> Option<Vec<[Vec<f32>; 2]>> {
    entries
        .iter()
        .map(|entry| {
            let raw = layer.forward(entry)?;
            let mut made = raw.clone();
            filter.activation.apply(&mut made, filter.output.sizes[0]);
            Some([raw, made])
        })
        .collect()
}

unsafe extern "C" fn apply(
    filter: *const Filter,
    batch: usize,
    count: usize,
    inputs: *const *const u8,
    strides: *const usize,
    output: *mut u8,
    output_stride: usize,
) -> i32 {
    let done = (|| {
        let filter = filter.as_ref()?;
        let Work::Arithmetic(layer) = &filter.work else {
            return None;
        };
        let entries = load_operands(filter, layer, batch, count, inputs, strides)?;
        let made: Vec<Vec<f32>> = forward_batch(filter, layer, &entries)?
            .into_iter()
            .map(|[_, made]| made)
            .collect();
        store_batch(&filter.output, output, output_stride, &made);
        Some(())
    })();
    if done.is_some() {
        0
    } else {
        -1
    }
}

unsafe extern "C" fn apply_backward(
    filter: *const Filter,
    batch: usize,
    count: usize,
    inputs: *const *const u8,
    strides: *const usize,
    input_deltas: *const *mut u8,
    delta_strides: *const usize,
    output: *mut u8,
    output_stride: usize,
    output_delta: *const u8,
    output_delta_stride: usize,
) -> i32 {
    let done = (|| {
        let filter = filter.as_ref()?;
        let Work::Arithmetic(layer) = &filter.work else {
            return None;
        };
        if input_deltas.is_null() || output_delta.is_null() {
            return None;
        }
        let entries = load_operands(filter, layer, batch, count, inputs, strides)?;
        let forward = forward_batch(filter, layer, &entries)?;
        let mut deltas = load_batch(&filter.output, output_delta, output_delta_stride, batch);
        for (delta, [raw, _]) in deltas.iter_mut().zip(&forward) {
            filter.activation.pull_back(raw, delta, filter.output.sizes[0]);
        }
        let made = layer.backward(&entries, &deltas)?;
        let outputs: Vec<Vec<f32>> = forward.into_iter().map(|[_, made]| made).collect();
        store_batch(&filter.output, output, output_stride, &outputs);
        for (index, shape) in filter.inputs.iter().enumerate() {
            let target = *input_deltas.add(index);
            if target.is_null() {
                continue;
            }
            let stride = if delta_strides.is_null() {
                0
            } else {
                *delta_strides.add(index)
            };
            let mut entries: Vec<Vec<f32>> = made.inputs.iter().map(|entry| entry[index].clone()).collect();
            // An operand shared by the whole batch gets one gradient, the sum over the entries.
            if layer.kinds[index] != SAMPLE {
                let mut total = vec![0.0; shape.count()];
                for entry in &entries {
                    total.iter_mut().zip(entry).for_each(|(total, value)| *total += value);
                }
                entries = vec![total];
            }
            store_batch(shape, target, stride, &entries);
        }
        Some(())
    })();
    if done.is_some() {
        0
    } else {
        -1
    }
}

/// Registers the arithmetic functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSFilterCreateLayerArithmetic", create as usize);
    registry.function("BNNSArithmeticFilterApplyBatch", apply as usize);
    registry.function("BNNSArithmeticFilterApplyBackwardBatch", apply_backward as usize);
}
