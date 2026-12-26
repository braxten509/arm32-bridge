//! Reads and writes of Metal-laid-out values inside a GLSL array of 32-bit words.
//!
//! Used by the AIR and MSL translators for every buffer access, so that a game's bytes are read at
//! Metal's offsets whatever GLSL's own packing rules say. Uses `glsl_shapes`.
//!
//! Main parts, in order: `Offset` (a byte position), `Words` (the backing array), its `load` and
//! `store` methods, and the private word and bit-shift spellings.

use super::glsl_shapes::{Scalar, Shape};
use super::STORAGE_START;

/// A byte position in a buffer: a fixed part plus an optional run-time part.
#[derive(Clone, Debug, Default)]
pub(crate) struct Offset {
    pub(crate) constant: u64,
    pub(crate) dynamic: Option<String>,
    /// The size of each step that the run-time part is made of.
    pub(crate) strides: Vec<u64>,
}

impl Offset {
    pub(crate) fn add(&self, bytes: u64) -> Self {
        Self {
            constant: self.constant.saturating_add(bytes),
            dynamic: self.dynamic.clone(),
            strides: self.strides.clone(),
        }
    }

    /// Adds `index * stride`, folding it into the fixed part when `index` is a literal.
    pub(crate) fn add_scaled(&self, index: &str, stride: u64) -> Self {
        if let Ok(literal) = index.trim_end_matches('u').parse::<u64>() {
            return self.add(literal.saturating_mul(stride));
        }
        let term = format!("int({index}) * {stride}");
        Self {
            constant: self.constant,
            dynamic: Some(match &self.dynamic {
                Some(before) => format!("{before} + {term}"),
                None => term,
            }),
            strides: self.strides.iter().copied().chain([stride]).collect(),
        }
    }

    pub(crate) fn render(&self) -> String {
        match &self.dynamic {
            None => self.constant.to_string(),
            Some(dynamic) if self.constant == 0 => format!("({dynamic})"),
            Some(dynamic) => format!("({dynamic} + {})", self.constant),
        }
    }
}

/// The GLSL array that backs one Metal buffer.
#[derive(Clone, Debug)]
pub(crate) struct Words {
    pub(crate) name: String,
    /// True for a `uvec4` uniform array, false for a `uint` storage array.
    pub(crate) vectors: bool,
    /// Whether a uniform says where the buffer starts, because OpenGL cannot start one anywhere.
    pub(crate) has_start: bool,
}

impl Words {
    /// A GLSL expression that reads a value of `shape` at `offset`.
    pub(crate) fn load(&self, shape: &Shape, offset: &Offset) -> String {
        match shape {
            Shape::Scalar(scalar) => self.load_scalar(*scalar, offset),
            Shape::Vector(scalar, lanes) | Shape::Packed(scalar, lanes) => {
                let items: Vec<String> = (0..u64::from(*lanes))
                    .map(|lane| self.load_scalar(*scalar, &offset.add(lane * scalar.size())))
                    .collect();
                format!("{}({})", shape.glsl(), items.join(", "))
            }
            Shape::Matrix(scalar, columns, rows) => {
                let column = Shape::Vector(*scalar, *rows);
                let items: Vec<String> = (0..u64::from(*columns))
                    .map(|index| self.load(&column, &offset.add(index * shape.alignment())))
                    .collect();
                format!("{}({})", shape.glsl(), items.join(", "))
            }
            Shape::Array(element, count) => {
                let items: Vec<String> = (0..u64::from(*count))
                    .map(|index| self.load(element, &offset.add(index * element.stride())))
                    .collect();
                format!("{}({})", shape.glsl(), items.join(", "))
            }
            Shape::Struct(fields) => {
                let items: Vec<String> = fields
                    .fields
                    .iter()
                    .zip(Shape::field_offsets(fields))
                    .map(|((_, field), start)| self.load(field, &offset.add(start)))
                    .collect();
                format!("{}({})", fields.name, items.join(", "))
            }
        }
    }

    /// GLSL statements that write `value` (best a plain variable) of `shape` at `offset`.
    pub(crate) fn store(&self, shape: &Shape, offset: &Offset, value: &str) -> Vec<String> {
        match shape {
            Shape::Scalar(scalar) => vec![self.store_scalar(*scalar, offset, value)],
            Shape::Vector(scalar, lanes) | Shape::Packed(scalar, lanes) => (0..*lanes)
                .map(|lane| {
                    let at = offset.add(u64::from(lane) * scalar.size());
                    self.store_scalar(*scalar, &at, &format!("({value})[{lane}]"))
                })
                .collect(),
            Shape::Matrix(scalar, columns, rows) => (0..*columns)
                .flat_map(|index| {
                    let at = offset.add(u64::from(index) * shape.alignment());
                    self.store(&Shape::Vector(*scalar, *rows), &at, &format!("({value})[{index}]"))
                })
                .collect(),
            Shape::Array(element, count) => (0..*count)
                .flat_map(|index| {
                    let at = offset.add(u64::from(index) * element.stride());
                    self.store(element, &at, &format!("({value})[{index}]"))
                })
                .collect(),
            Shape::Struct(fields) => fields
                .fields
                .iter()
                .zip(Shape::field_offsets(fields))
                .flat_map(|((name, field), start)| self.store(field, &offset.add(start), &format!("({value}).{name}")))
                .collect(),
        }
    }

    /// The word that holds the byte at `offset`.
    pub(crate) fn word(&self, offset: &Offset) -> String {
        let name = &self.name;
        let start = if self.has_start {
            format!("{name}{STORAGE_START} + ")
        } else {
            String::new()
        };
        if offset.dynamic.is_none() {
            let index = offset.constant / 4;
            return if self.vectors {
                format!("{name}[{}][{}]", index / 4, index % 4)
            } else {
                format!("{name}[{start}{index}]")
            };
        }
        let at = offset.render();
        if self.vectors {
            format!("{name}[{at} >> 4][({at} >> 2) & 3]")
        } else {
            format!("{name}[{start}({at} >> 2)]")
        }
    }

    fn load_scalar(&self, scalar: Scalar, offset: &Offset) -> String {
        let word = self.word(offset);
        let narrow = format!("({word} >> {})", shift(offset, scalar.size()));
        match scalar {
            Scalar::Float => format!("uintBitsToFloat({word})"),
            Scalar::Uint => word,
            Scalar::Int => format!("int({word})"),
            Scalar::Half => format!("unpackHalf2x16({narrow}).x"),
            Scalar::Short => format!("((int({narrow}) << 16) >> 16)"),
            Scalar::Ushort => format!("({narrow} & 65535u)"),
            Scalar::Char => format!("((int({narrow}) << 24) >> 24)"),
            Scalar::Uchar => format!("({narrow} & 255u)"),
            Scalar::Bool => format!("(({narrow} & 255u) != 0u)"),
        }
    }

    fn store_scalar(&self, scalar: Scalar, offset: &Offset, value: &str) -> String {
        let word = self.word(offset);
        let bits = match scalar {
            Scalar::Float => format!("floatBitsToUint({value})"),
            Scalar::Half => format!("packHalf2x16(vec2({value}, 0.0))"),
            _ => format!("uint({value})"),
        };
        if scalar.size() == 4 {
            return format!("{word} = {bits};");
        }
        let mask = if scalar.size() == 2 { "65535u" } else { "255u" };
        let shift = shift(offset, scalar.size());
        format!("{word} = ({word} & ~({mask} << {shift})) | (({bits} & {mask}) << {shift});")
    }
}

/// The bit position of a 1- or 2-byte value inside its word.
fn shift(offset: &Offset, size: u64) -> String {
    let within = 4 - size;
    match offset.dynamic {
        None => format!("{}u", (offset.constant & within) * 8),
        Some(_) => format!("uint({} & {within}) * 8u", offset.render()),
    }
}
