//! BNNS: the data types, tensor descriptions and activation functions every network layer shares.
//!
//! Used by `super::register`. Uses `super::image::Half` for 16-bit floats and `loader::symbols`.
//!
//! Tensors are read into floats with the first dimension fastest, worked on, and written back.
//!
//! Main parts, in order: submodules, data types, `NdArray` as programs write it, `Tensor`, `Activation`,
//! and `register`.

mod arithmetic;
mod attention;
mod descriptor_layers;
mod embedding;
mod filters;
mod gradients;
mod gram_dropout;
mod layer_kinds;
mod layers;
mod losses;
mod normalization;
mod operations;
mod optimizers;
mod rearrange;
mod recurrent;
mod reductions;
mod resizing;
mod tensor_layers;
mod transposed;

use super::image::Half;
use crate::loader::symbols::Registry;

/// `BNNS_MAX_TENSOR_DIMENSION`.
const MOST_DIMENSIONS: usize = 8;
/// The most elements one tensor may hold here.
const MOST_ELEMENTS: usize = 1 << 28;

const FLOAT16: u32 = 0x10000 | 16;
const FLOAT32: u32 = 0x10000 | 32;
const INT8: u32 = 0x20000 | 8;
const INT16: u32 = 0x20000 | 16;
const INT32: u32 = 0x20000 | 32;
const UINT8: u32 = 0x40000 | 8;
/// Dimension 0 counts rows in this layout and columns in the row-major one.
const COLUMN_MAJOR_MATRIX: u32 = 0x20001;

/// A stored number kind.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Float,
    Half,
    Int8,
    Int16,
    Int32,
    Unsigned8,
}

impl Kind {
    pub(super) fn of(data_type: u32) -> Option<Kind> {
        Some(match data_type {
            FLOAT32 => Kind::Float,
            FLOAT16 => Kind::Half,
            INT8 => Kind::Int8,
            INT16 => Kind::Int16,
            INT32 => Kind::Int32,
            UINT8 => Kind::Unsigned8,
            _ => return None,
        })
    }

    pub(super) fn size(self) -> usize {
        match self {
            Kind::Float | Kind::Int32 => 4,
            Kind::Half | Kind::Int16 => 2,
            Kind::Int8 | Kind::Unsigned8 => 1,
        }
    }

    pub(super) unsafe fn read(self, data: *const u8, index: usize) -> f32 {
        match self {
            Kind::Float => data.cast::<f32>().add(index).read_unaligned(),
            Kind::Half => data.cast::<Half>().add(index).read_unaligned().single(),
            Kind::Int8 => f32::from(data.cast::<i8>().add(index).read()),
            Kind::Int16 => f32::from(data.cast::<i16>().add(index).read_unaligned()),
            Kind::Int32 => data.cast::<i32>().add(index).read_unaligned() as f32,
            Kind::Unsigned8 => f32::from(data.add(index).read()),
        }
    }

    pub(super) unsafe fn write(self, data: *mut u8, index: usize, value: f32) {
        match self {
            Kind::Float => data.cast::<f32>().add(index).write_unaligned(value),
            Kind::Half => data.cast::<Half>().add(index).write_unaligned(Half::from_single(value)),
            Kind::Int8 => data.cast::<i8>().add(index).write(value.round() as i8),
            Kind::Int16 => data.cast::<i16>().add(index).write_unaligned(value.round() as i16),
            Kind::Int32 => data.cast::<i32>().add(index).write_unaligned(value.round() as i32),
            Kind::Unsigned8 => data.add(index).write(value.round() as u8),
        }
    }
}

/// How one side of a layer is stored: `value = stored * scale + bias` for integers.
#[derive(Clone, Copy)]
pub(super) struct Numbers {
    pub(super) kind: Kind,
    pub(super) scale: f32,
    pub(super) bias: f32,
}

impl Numbers {
    pub(super) fn new(data_type: u32, scale: f32, bias: f32) -> Option<Numbers> {
        let kind = Kind::of(data_type)?;
        let integer = !matches!(kind, Kind::Float | Kind::Half);
        let (scale, bias) = if integer && scale != 0.0 {
            (scale, bias)
        } else {
            (1.0, 0.0)
        };
        Some(Numbers { kind, scale, bias })
    }

    pub(super) unsafe fn read(&self, data: *const u8, index: usize) -> f32 {
        self.kind.read(data, index) * self.scale + self.bias
    }

    pub(super) unsafe fn write(&self, data: *mut u8, index: usize, value: f32) {
        self.kind.write(data, index, (value - self.bias) / self.scale);
    }
}

/// Apple's `BNNSNDArrayDescriptor`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct NdArray {
    pub(super) flags: u32,
    pub(super) layout: u32,
    pub(super) size: [usize; MOST_DIMENSIONS],
    pub(super) stride: [usize; MOST_DIMENSIONS],
    pub(super) data: *mut u8,
    pub(super) data_type: u32,
    pub(super) table_data: *const u8,
    pub(super) table_data_type: u32,
    pub(super) data_scale: f32,
    pub(super) data_bias: f32,
}

/// The shape and storage of a tensor: where element `[i, j, ...]` sits in its data.
#[derive(Clone)]
pub(super) struct Shape {
    pub(super) sizes: Vec<usize>,
    strides: Vec<usize>,
    pub(super) numbers: Numbers,
}

impl Shape {
    /// A contiguous tensor of `sizes`, first dimension fastest.
    pub(super) fn contiguous(sizes: &[usize], numbers: Numbers) -> Option<Shape> {
        Shape::with_strides(sizes, &[], numbers)
    }

    pub(super) fn with_strides(sizes: &[usize], strides: &[usize], numbers: Numbers) -> Option<Shape> {
        let count = sizes.iter().try_fold(1usize, |count, &size| count.checked_mul(size))?;
        if count == 0 || count > MOST_ELEMENTS {
            return None;
        }
        let mut running = 1;
        let strides = sizes
            .iter()
            .enumerate()
            .map(|(dimension, &size)| {
                let given = strides.get(dimension).copied().unwrap_or(0);
                let stride = if given == 0 { running } else { given };
                running = stride.saturating_mul(size);
                stride
            })
            .collect();
        Some(Shape {
            sizes: sizes.to_vec(),
            strides,
            numbers,
        })
    }

    /// Reads a descriptor's shape; its rank is the layout's upper half.
    pub(super) fn of(array: &NdArray) -> Option<Shape> {
        let numbers = Numbers::new(array.data_type, array.data_scale, array.data_bias)?;
        let mut rank = (array.layout >> 16) as usize;
        if !(1..=MOST_DIMENSIONS).contains(&rank) {
            rank = array.size.iter().take_while(|&&size| size != 0).count().max(1);
        }
        let sizes = array.size.map(|size| size.max(1));
        Shape::with_strides(&sizes[..rank], &array.stride[..rank], numbers)
    }

    pub(super) fn count(&self) -> usize {
        self.sizes.iter().product()
    }

    /// The length of a dimension, 1 past the rank.
    pub(super) fn size(&self, dimension: usize) -> usize {
        self.sizes.get(dimension).copied().unwrap_or(1)
    }

    /// The element offset of the `index`th element in first-dimension-fastest order.
    pub(super) fn offset(&self, mut index: usize) -> usize {
        let mut offset = 0;
        for (&size, &stride) in self.sizes.iter().zip(&self.strides) {
            offset += index % size * stride;
            index /= size;
        }
        offset
    }

    pub(super) unsafe fn load(&self, data: *const u8) -> Vec<f32> {
        (0..self.count())
            .map(|index| self.numbers.read(data, self.offset(index)))
            .collect()
    }

    pub(super) unsafe fn store(&self, data: *mut u8, values: &[f32]) {
        for (index, &value) in values.iter().take(self.count()).enumerate() {
            self.numbers.write(data, self.offset(index), value);
        }
    }

    /// Bytes from one batch entry to the next when a program gives no stride.
    pub(super) fn span(&self) -> usize {
        let last = self.offset(self.count() - 1);
        (last + 1) * self.numbers.kind.size()
    }
}

/// The descriptor behind a pointer with its shape.
pub(super) unsafe fn described(array: *const NdArray) -> Option<(NdArray, Shape)> {
    if array.is_null() {
        return None;
    }
    let array = array.read_unaligned();
    let shape = Shape::of(&array)?;
    Some((array, shape))
}

/// Apple's `BNNSActivation`, without the per-channel integer tables.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Activation {
    pub(super) function: u32,
    pub(super) alpha: f32,
    pub(super) beta: f32,
    pub(super) integer_scale: i32,
    pub(super) integer_offset: i32,
    pub(super) integer_shift: i32,
    pub(super) scales: *const i32,
    pub(super) offsets: *const i32,
    pub(super) shifts: *const i32,
}

const SOFTMAX: u32 = 11;
const LOG_SOFTMAX: u32 = 21;

impl Activation {
    /// The identity, for layers without an activation.
    pub(super) const NONE: Activation = Activation {
        function: 0,
        alpha: 0.0,
        beta: 0.0,
        integer_scale: 0,
        integer_offset: 0,
        integer_shift: 0,
        scales: std::ptr::null(),
        offsets: std::ptr::null(),
        shifts: std::ptr::null(),
    };

    /// Whether this layer can carry the function out.
    pub(super) fn known(&self) -> bool {
        matches!(self.function, 0..=8 | 11 | 12 | 15 | 16 | 18 | 19 | 21 | 24 | 30 | 31)
    }

    fn scalar(&self, x: f32) -> f32 {
        let (alpha, beta) = (self.alpha, self.beta);
        let sigmoid = |x: f32| 1.0 / (1.0 + (-x).exp());
        match self.function {
            // A zero alpha and beta leave the plain functions.
            1 => x.max(0.0),
            2 => {
                if x >= 0.0 {
                    x
                } else {
                    alpha * x
                }
            }
            3 => sigmoid(x),
            4 => x.tanh(),
            5 => alpha * (beta * x).tanh(),
            6 => x.abs(),
            7 => alpha * x,
            8 => x.clamp(alpha.min(beta), beta.max(alpha)),
            12 => 0.5 * x * (1.0 + (0.797_884_6 * (x + 0.044_715 * x * x * x)).tanh()),
            15 => sigmoid(x * 2.5),
            16 => x.exp().ln_1p(),
            18 => {
                if x >= 0.0 {
                    x
                } else {
                    alpha * (x.exp() - 1.0)
                }
            }
            19 => {
                if x >= 0.0 {
                    x.min(beta)
                } else {
                    alpha * x
                }
            }
            24 if x < 0.0 && alpha != 0.0 => alpha * ((x / alpha).exp() - 1.0),
            30 => x * (x + 3.0).clamp(0.0, 6.0) / 6.0,
            31 => x * sigmoid(x),
            _ => x,
        }
    }

    /// Applies the function in place; softmax works along runs of `row` values.
    pub(super) fn apply(&self, values: &mut [f32], row: usize) {
        if self.function == SOFTMAX || self.function == LOG_SOFTMAX {
            let beta = if self.beta == 0.0 { 1.0 } else { self.beta };
            for run in values.chunks_mut(row.max(1)) {
                let largest = run
                    .iter()
                    .fold(f32::NEG_INFINITY, |largest, &value| largest.max(value * beta));
                let total: f32 = run.iter().map(|&value| (value * beta - largest).exp()).sum();
                for value in run {
                    let log = *value * beta - largest - total.ln();
                    *value = if self.function == SOFTMAX { log.exp() } else { log };
                }
            }
        } else if self.function != 0 {
            values.iter_mut().for_each(|value| *value = self.scalar(*value));
        }
    }
}

/// Registers the BNNS functions.
pub(super) fn register(registry: &mut Registry) {
    filters::register(registry);
    operations::register(registry);
    arithmetic::register(registry);
    attention::register(registry);
    embedding::register(registry);
    gradients::register(registry);
    gram_dropout::register(registry);
    losses::register(registry);
    normalization::register(registry);
    optimizers::register(registry);
    rearrange::register(registry);
    recurrent::register(registry);
    reductions::register(registry);
    resizing::register(registry);
    transposed::register(registry);
}
