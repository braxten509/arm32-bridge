//! Conversions between types, constructors and braced lists.
//!
//! Used by every writer. Uses `value`, `operators` and `resolve`. Numbers known beforehand are
//! converted here and now, so that a program's constants and indices stay constants.
//!
//! Main parts, in order: `convert`, one kind of number to another, constructors and lists.

use std::iter::Peekable;

use super::super::bitcode_model::AirConstant;
use super::super::msl_types::MslExpression;
use super::folding::Constant;
use super::operators::{NOT_EQUAL, NUMBER_TO_POINTER, POINTER_TO_NUMBER, SIGN_EXTEND, TRUNCATE, ZERO_EXTEND};
use super::types::{Scalar, StructType, Type};
use super::value::{Lowerer, Operand, Value};

/// A number known before the shader runs.
#[derive(Clone, Copy)]
pub(super) enum Known {
    Whole(i128),
    Float(f64),
}

impl Known {
    /// Whether the number can be had as a type here: what a float outside a whole type's range
    /// becomes is the chip's to say.
    fn fits(self, scalar: Scalar) -> bool {
        match self {
            Known::Float(number) if scalar.is_integer() => {
                Constant::new(scalar, number as i128).value == number as i128 && number.is_finite()
            }
            _ => true,
        }
    }
}

/// The part of a builtin's name that says a number's type, as `f.v4f32` or `u.i16`.
pub(super) fn builtin_type(scalar: Scalar, count: u32) -> String {
    let letter = match scalar {
        _ if scalar.is_float() => "f",
        _ if scalar.is_signed() => "s",
        _ => "u",
    };
    match count {
        1 => format!("{letter}.{}", scalar.builtin_name()),
        count => format!("{letter}.v{count}{}", scalar.builtin_name()),
    }
}

/// Whether a struct holds nothing but the columns of a matrix, in order.
fn wraps(fields: &StructType, scalar: Scalar, columns: u32, rows: u32) -> bool {
    let [only] = fields.fields.as_slice() else {
        return false;
    };
    match &only.value_type {
        Type::Array(element, count) => *count == u64::from(columns) && **element == Type::Vector(scalar, rows),
        _ => false,
    }
}

impl Lowerer<'_> {
    /// The number behind a constant value, read as its type says.
    pub(super) fn known(&self, value: &Value) -> Option<Known> {
        let (scalar, 1) = value.kind.numbers()? else {
            return None;
        };
        Some(match self.builder.module.constant(value.id)? {
            AirConstant::Integer { value, .. } => Known::Whole(Constant::new(scalar, i128::from(*value)).value),
            AirConstant::Float { value, .. } => Known::Float(f64::from(*value)),
            AirConstant::Zero { .. } if scalar.is_float() => Known::Float(0.0),
            AirConstant::Zero { .. } => Known::Whole(0),
            _ => return None,
        })
    }

    pub(super) fn known_constant(&mut self, scalar: Scalar, number: Known) -> Value {
        match number {
            Known::Whole(number) if scalar.is_float() => self.float_constant(scalar, number as f32),
            Known::Whole(number) if scalar == Scalar::Bool => self.int_constant(scalar, i64::from(number != 0)),
            Known::Whole(number) => self.int_constant(scalar, number as i64),
            Known::Float(number) if scalar.is_float() => self.float_constant(scalar, number as f32),
            Known::Float(number) if scalar == Scalar::Bool => self.int_constant(scalar, i64::from(number != 0.0)),
            Known::Float(number) if scalar.is_signed() => self.int_constant(scalar, number as i64),
            Known::Float(number) => self.int_constant(scalar, number as u64 as i64),
        }
    }

    /// A value as another type, as Metal converts it where nothing is written.
    pub(super) fn convert(&mut self, value: Value, target: &Type) -> Result<Value, String> {
        let target = target.loaded();
        let source = value.kind.loaded();
        if source == target {
            return Ok(Value { kind: target, ..value });
        }
        match (&source, &target) {
            (Type::Pointer(_, space), Type::Pointer(to, _)) => {
                Ok(Value::new(value.id, Type::Pointer(to.clone(), *space)))
            }
            (Type::Pointer(..), Type::Scalar(scalar)) if scalar.is_integer() => {
                let type_index = self.builder.scalar_type(*scalar);
                let id = self.body.cast(type_index, POINTER_TO_NUMBER, value.id);
                Ok(Value::new(id, target))
            }
            (Type::Scalar(scalar), Type::Pointer(..)) if scalar.is_integer() => {
                if matches!(self.known(&value), Some(Known::Whole(0))) {
                    return Ok(self.zero_value(&target));
                }
                let type_index = self.builder.value_type(&target);
                let id = self.body.cast(type_index, NUMBER_TO_POINTER, value.id);
                Ok(Value::new(id, target))
            }
            (Type::Texture(one), Type::Texture(two)) if one.kind == two.kind && one.depth == two.depth => {
                Ok(Value { kind: source, ..value })
            }
            (Type::Opaque(..), Type::Opaque(..)) | (Type::Sampler, Type::Sampler) => Ok(value),
            (Type::Matrix(_, columns, rows), Type::Matrix(scalar, other_columns, other_rows))
                if columns == other_columns && rows == other_rows =>
            {
                let (scalar, columns, rows) = (*scalar, *columns, *rows);
                let kind = Type::vector(scalar, rows);
                let parts = (0..columns)
                    .map(|column| {
                        let column = self.column(&value, column)?;
                        self.convert(column, &kind)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(self.matrix(scalar, &parts, rows))
            }
            (Type::Matrix(scalar, columns, rows), Type::Array(element, count))
                if **element == Type::Vector(*scalar, *rows) && *count == u64::from(*columns) =>
            {
                let parts = (0..*columns)
                    .map(|column| Ok(self.column(&value, column)?.id))
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(self.gather(&target, &parts))
            }
            (Type::Matrix(scalar, columns, rows), Type::Struct(fields)) if wraps(fields, *scalar, *columns, *rows) => {
                let parts = (0..*columns)
                    .map(|column| self.column(&value, column))
                    .collect::<Result<Vec<_>, String>>()?;
                let held = &fields.fields[0].value_type;
                let Type::Array(element, _) = held else {
                    unreachable!("checked by `wraps`");
                };
                let parts = parts
                    .into_iter()
                    .map(|column| self.member_value(element, column))
                    .collect::<Result<Vec<_>, _>>()?;
                let held = self.gather(held, &parts);
                Ok(self.gather(&target, &[held.id]))
            }
            (Type::Struct(fields), Type::Matrix(scalar, columns, rows)) if wraps(fields, *scalar, *columns, *rows) => {
                let held = &fields.fields[0].value_type;
                let held_type = self.builder.memory_type(held);
                let array = self.body.extract_value(held_type, value.id, vec![0]);
                let Type::Array(element, _) = held else {
                    unreachable!("checked by `wraps`");
                };
                let element_type = self.builder.memory_type(element);
                let parts = (0..*columns)
                    .map(|column| {
                        let part = self.body.extract_value(element_type, array, vec![u64::from(column)]);
                        Value::new(part, Type::Vector(*scalar, *rows))
                    })
                    .collect::<Vec<_>>();
                Ok(self.matrix(*scalar, &parts, *rows))
            }
            _ => match (source.numbers(), target.numbers()) {
                (Some((from, 1)), Some((to, count @ 2..))) => {
                    let one = self.convert_lanes(value, from, to, 1);
                    self.splat(&one, count)
                }
                (Some((from, count)), Some((to, other))) if count == other => {
                    Ok(self.convert_lanes(value, from, to, count))
                }
                _ => Err(format!(
                    "'{}' cannot be made into '{}'",
                    source.metal_name(),
                    target.metal_name()
                )),
            },
        }
    }

    fn convert_lanes(&mut self, value: Value, from: Scalar, to: Scalar, count: u32) -> Value {
        let kind = Type::vector(to, count);
        if from == to {
            return Value { kind, ..value };
        }
        if count == 1 {
            if let Some(known) = self.known(&value).filter(|known| known.fits(to)) {
                return self.known_constant(to, known);
            }
        }
        let type_index = self.builder.value_type(&kind);
        if to == Scalar::Bool {
            let source = self.builder.value_type(&value.kind);
            let zero = self.builder.zero(source);
            let code = match from.is_float() {
                true => super::operators::FLOAT_NOT_EQUAL,
                false => NOT_EQUAL,
            };
            let id = self.body.compare(type_index, code, value.id, zero);
            return Value::new(id, kind);
        }
        if !from.is_float() && !to.is_float() {
            if from.bits() == to.bits() {
                return Value { kind, ..value };
            }
            let code = match (from.bits() > to.bits(), from.is_signed()) {
                (true, _) => TRUNCATE,
                (false, true) => SIGN_EXTEND,
                (false, false) => ZERO_EXTEND,
            };
            let id = self.body.cast(type_index, code, value.id);
            return Value::new(id, kind);
        }
        let name = format!("air.convert.{}.{}", builtin_type(to, count), builtin_type(from, count));
        self.builtin(&name, &kind, &[&value])
    }

    /// The lanes of a vector or scalar value, one by one.
    fn lanes(&mut self, value: &Value, out: &mut Vec<Value>) -> Result<(), String> {
        let Some((_, count)) = value.kind.numbers() else {
            return Err(format!("'{}' in a vector's constructor", value.kind.metal_name()));
        };
        for lane in 0..count {
            out.push(self.lane(value, lane)?);
        }
        Ok(())
    }

    fn vector_from(&mut self, scalar: Scalar, count: u32, values: &[Value]) -> Result<Value, String> {
        let kind = Type::vector(scalar, count);
        if let [one] = values {
            match one.kind.numbers() {
                Some((_, 1)) => return self.convert(one.clone(), &kind),
                Some((_, lanes)) if lanes == count => return self.convert(one.clone(), &kind),
                _ => {}
            }
        }
        let mut lanes = Vec::new();
        for value in values {
            self.lanes(value, &mut lanes)?;
        }
        if lanes.len() < count as usize {
            return Err(format!("too few numbers for '{}'", kind.metal_name()));
        }
        let parts = lanes
            .into_iter()
            .take(count as usize)
            .map(|lane| Ok(self.convert(lane, &Type::Scalar(scalar))?.id))
            .collect::<Result<Vec<_>, String>>()?;
        Ok(self.gather_lanes(scalar, &parts))
    }

    fn matrix_from(&mut self, scalar: Scalar, columns: u32, rows: u32, values: &[Value]) -> Result<Value, String> {
        let column_kind = Type::vector(scalar, rows);
        let made = match values {
            [one] if one.kind.numbers().is_some_and(|numbers| numbers.1 == 1) => {
                // One number fills the diagonal.
                let number = self.convert(one.clone(), &Type::Scalar(scalar))?;
                let zero = self.float_constant(scalar, 0.0);
                (0..columns)
                    .map(|column| {
                        let parts: Vec<usize> = (0..rows)
                            .map(|row| if row == column { number.id } else { zero.id })
                            .collect();
                        Ok(self.gather_lanes(scalar, &parts))
                    })
                    .collect::<Result<Vec<_>, String>>()?
            }
            [one] if matches!(one.kind, Type::Matrix(..)) => {
                let Type::Matrix(_, from_columns, from_rows) = one.kind else {
                    unreachable!("matched above");
                };
                (0..columns)
                    .map(|column| {
                        let old = match column < from_columns {
                            true => Some(self.column(one, column)?),
                            false => None,
                        };
                        let parts = (0..rows)
                            .map(|row| {
                                Ok(match &old {
                                    Some(old) if row < from_rows => {
                                        let lane = self.lane(old, row)?;
                                        self.convert(lane, &Type::Scalar(scalar))?.id
                                    }
                                    _ => self.float_constant(scalar, if row == column { 1.0 } else { 0.0 }).id,
                                })
                            })
                            .collect::<Result<Vec<_>, String>>()?;
                        Ok(self.gather_lanes(scalar, &parts))
                    })
                    .collect::<Result<Vec<_>, String>>()?
            }
            _ if values.len() == columns as usize
                && values
                    .iter()
                    .all(|value| value.kind.numbers().is_some_and(|numbers| numbers.1 == rows)) =>
            {
                values
                    .iter()
                    .map(|value| self.convert(value.clone(), &column_kind))
                    .collect::<Result<Vec<_>, _>>()?
            }
            _ => {
                let mut lanes = Vec::new();
                for value in values {
                    self.lanes(value, &mut lanes)?;
                }
                if lanes.len() < (columns * rows) as usize {
                    return Err("too few numbers for a matrix".to_string());
                }
                lanes
                    .chunks(rows as usize)
                    .take(columns as usize)
                    .map(|chunk| self.vector_from(scalar, rows, chunk))
                    .collect::<Result<Vec<_>, _>>()?
            }
        };
        Ok(self.matrix(scalar, &made, rows))
    }

    /// `float4(a, b)`, `float3x3(c)`, `int(x)` or a struct given its members.
    pub(super) fn construct(&mut self, kind: &Type, values: Vec<Value>) -> Result<Value, String> {
        match kind {
            Type::Scalar(scalar) | Type::Atomic(scalar) => match values.as_slice() {
                [] => Ok(self.zero_value(kind)),
                [one] => {
                    let one = self.lane(one, 0)?;
                    self.convert(one, &Type::Scalar(*scalar))
                }
                _ => Err(format!("'{}' takes one value", kind.metal_name())),
            },
            Type::Vector(scalar, count) | Type::Packed(scalar, count) => match values.is_empty() {
                true => Ok(self.zero_value(kind)),
                false => self.vector_from(*scalar, *count, &values),
            },
            Type::Matrix(scalar, columns, rows) => match values.as_slice() {
                [] => Ok(self.zero_value(kind)),
                [one] if matches!(one.kind, Type::Struct(_)) => self.convert(one.clone(), kind),
                _ => self.matrix_from(*scalar, *columns, *rows, &values),
            },
            Type::Array(element, count) => {
                if let [one] = values.as_slice() {
                    if one.kind == *kind {
                        return Ok(one.clone());
                    }
                }
                let element = element.loaded();
                let parts = (0..*count as usize)
                    .map(|at| match values.get(at) {
                        Some(value) => Ok(self.convert(value.clone(), &element)?.id),
                        None => Ok(self.zero_value(&element).id),
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(self.gather(kind, &parts))
            }
            Type::Struct(fields) => {
                if let [one] = values.as_slice() {
                    if one.kind == *kind {
                        return Ok(one.clone());
                    }
                }
                let mut rest = values.into_iter().peekable();
                let mut parts = Vec::with_capacity(fields.fields.len());
                for field in &fields.fields {
                    let value = self.taken(&field.value_type, &mut rest)?;
                    parts.push(self.member_value(&field.value_type, value)?);
                }
                Ok(self.gather(kind, &parts))
            }
            _ => match values.into_iter().next() {
                Some(value) => self.convert(value, kind),
                None => Ok(self.zero_value(kind)),
            },
        }
    }

    /// The next member's value from those given one by one: braces around an array or struct may
    /// be left out, so it then takes as many as it holds.
    fn taken(&mut self, kind: &Type, rest: &mut Peekable<std::vec::IntoIter<Value>>) -> Result<Value, String> {
        let Some(next) = rest.peek() else {
            return Ok(self.zero_value(kind));
        };
        let number = next.kind.numbers().is_some_and(|numbers| numbers.1 == 1);
        match kind {
            Type::Array(element, count) if number && *count <= 4096 => {
                let (element, count) = (element.clone(), *count);
                let parts = (0..count)
                    .map(|_| {
                        let value = self.taken(&element, rest)?;
                        self.member_value(&element, value)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(self.gather(kind, &parts))
            }
            _ => Ok(rest.next().expect("seen above")),
        }
    }

    /// A value as a struct holds it: a yes-or-no is a byte there, a packed vector an array.
    pub(super) fn member_value(&mut self, kind: &Type, value: Value) -> Result<usize, String> {
        if let Type::Array(..) = kind {
            if let Type::Pointer(..) = value.kind {
                let room = self.variable(kind);
                self.store_place(&room, &value)?;
                let type_index = self.builder.value_type(kind);
                return Ok(self.body.load(type_index, room.address, 0));
            }
        }
        let value = self.convert(value, &kind.loaded())?;
        Ok(match kind {
            Type::Scalar(Scalar::Bool) | Type::Vector(Scalar::Bool, _) => {
                let bytes = self.builder.memory_type(kind);
                self.body.cast(bytes, ZERO_EXTEND, value.id)
            }
            Type::Packed(_, count) => {
                let array = self.builder.memory_type(kind);
                let mut whole = self.builder.zero(array);
                for lane in 0..*count {
                    let part = self.lane(&value, lane)?;
                    whole = self.body.insert_value(array, whole, part.id, vec![u64::from(lane)]);
                }
                whole
            }
            _ => value.id,
        })
    }

    /// A braced list filling a value of a known type; what it leaves out is zero.
    pub(super) fn list(&mut self, kind: &Type, items: &[MslExpression]) -> Result<Value, String> {
        let mut rest = items.iter().peekable();
        let value = self.fill(kind, &mut rest, true)?;
        match rest.next() {
            Some(_) => Err(format!("too many values for '{}'", kind.metal_name())),
            None => Ok(value),
        }
    }

    /// The value of an array or struct when the expression gives all of it at once.
    fn whole(&mut self, expression: &MslExpression, kind: &Type) -> Result<Option<Value>, String> {
        let found = self.kind_of(expression, Some(kind))?;
        if found != *kind && !(matches!(found, Type::Matrix(..)) && matches!(kind, Type::Struct(_))) {
            return Ok(None);
        }
        let operand = self.expression(expression, Some(kind))?;
        Ok(match operand {
            Operand::Place(place) if place.kind == *kind => {
                let type_index = self.builder.value_type(kind);
                let id = self.body.load(type_index, place.address, 0);
                Some(Value::new(id, kind.clone()))
            }
            Operand::Value(value) if value.kind == *kind => Some(value),
            // A matrix gives all of the struct that only wraps its columns.
            Operand::Value(value) if matches!(value.kind, Type::Matrix(..)) && matches!(kind, Type::Struct(_)) => {
                Some(self.convert(value, kind)?)
            }
            Operand::Place(place) if matches!(place.kind, Type::Matrix(..)) && matches!(kind, Type::Struct(_)) => {
                let value = self.load_place(&place)?;
                Some(self.convert(value, kind)?)
            }
            _ => None,
        })
    }

    /// Takes a type's value from the front of a list, whose inner braces may be left out.
    fn fill<'a, I>(&mut self, kind: &Type, items: &mut Peekable<I>, braced: bool) -> Result<Value, String>
    where
        I: Iterator<Item = &'a MslExpression>,
    {
        use MslExpression as E;
        if !braced {
            let Some(&next) = items.peek() else {
                return Ok(self.zero_value(kind));
            };
            if let E::InitializerList(inner) = next {
                items.next();
                return self.list(kind, inner);
            }
            if !matches!(kind, Type::Array(..) | Type::Struct(_)) {
                items.next();
                return self.initial(next, kind);
            }
            if !matches!(next, E::NamedInitializer { .. }) {
                if let Some(value) = self.whole(next, kind)? {
                    items.next();
                    return Ok(value);
                }
            }
        }
        match kind {
            Type::Array(element, count) => {
                if braced && items.len_is_one() {
                    if let Some(&only) = items.peek() {
                        // `T a[2] = {other}` copies an array, or starts the first element.
                        if !matches!(only, E::InitializerList(_)) && self.kind_of(only, Some(kind))? == *kind {
                            items.next();
                            return self.initial(only, kind);
                        }
                    }
                }
                if *count > 1 << 16 {
                    return Err("too long a list".to_string());
                }
                let element = element.clone();
                let mut parts = Vec::with_capacity(*count as usize);
                for _ in 0..*count {
                    let value = self.fill(&element, items, false)?;
                    parts.push(self.member_value(&element, value)?);
                }
                Ok(self.gather(kind, &parts))
            }
            Type::Struct(fields) => {
                if braced && items.len_is_one() {
                    if let Some(&only) = items.peek() {
                        if !matches!(only, E::InitializerList(_) | E::NamedInitializer { .. }) {
                            if let Some(value) = self.whole(only, kind)? {
                                items.next();
                                return Ok(value);
                            }
                        }
                    }
                }
                let fields = fields.clone();
                if let Some(E::NamedInitializer { .. }) = items.peek() {
                    let mut parts: Vec<Option<usize>> = vec![None; fields.fields.len()];
                    for item in items.by_ref() {
                        let E::NamedInitializer { field, value } = item else {
                            return Err("named and unnamed values mixed".to_string());
                        };
                        let (at, member) = fields
                            .field(field)
                            .ok_or_else(|| format!("'{}' has no member '{field}'", fields.name))?;
                        let value = self.initial(value, &member.value_type)?;
                        parts[at] = Some(self.member_value(&member.value_type, value)?);
                    }
                    let parts = parts
                        .into_iter()
                        .zip(&fields.fields)
                        .map(|(part, field)| match part {
                            Some(part) => Ok(part),
                            None => {
                                let zero = self.zero_value(&field.value_type);
                                self.member_value(&field.value_type, zero)
                            }
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    return Ok(self.gather(kind, &parts));
                }
                let mut parts = Vec::with_capacity(fields.fields.len());
                for field in &fields.fields {
                    let value = self.fill(&field.value_type, items, false)?;
                    parts.push(self.member_value(&field.value_type, value)?);
                }
                Ok(self.gather(kind, &parts))
            }
            Type::Matrix(..) | Type::Vector(..) | Type::Packed(..) => {
                let mut values = Vec::new();
                for item in items.by_ref() {
                    let value = match (item, kind) {
                        (E::InitializerList(inner), Type::Matrix(scalar, _, rows)) => {
                            self.list(&Type::vector(*scalar, *rows), inner)?
                        }
                        _ => self.value_of(item)?,
                    };
                    values.push(value);
                }
                self.construct(kind, values)
            }
            _ => match items.next() {
                Some(item) => self.initial(item, kind),
                None => Ok(self.zero_value(kind)),
            },
        }
    }
}

/// Whether a list has one item left.
trait OneLeft {
    fn len_is_one(&mut self) -> bool;
}

impl<I: Iterator> OneLeft for Peekable<I> {
    fn len_is_one(&mut self) -> bool {
        self.size_hint() == (1, Some(1))
    }
}
