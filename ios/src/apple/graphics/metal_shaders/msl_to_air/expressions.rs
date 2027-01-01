//! Expressions: names, literals, members, indices, assignments and the other operators.
//!
//! Used by `statements` and the other writers. Uses `value`, `operators`, `convert`, `calls` and
//! `constants`. An expression gives a value, or a place when it names something that is kept.
//!
//! Main parts, in order: `expression`, literals and names, unary and binary operators, the
//! conditional operator, then members, swizzles and indices.

use super::super::msl_types::{MslExpression, MslType};
use super::folding::integer_from_text;
use super::resolve::Bound;
use super::types::{Scalar, Type};
use super::value::{Lowerer, Operand, Place, Value};

/// The lane a swizzle letter names.
fn lane_of(letter: char) -> Option<(u32, bool)> {
    let lane = "xyzw".find(letter).map(|lane| (lane as u32, false));
    lane.or_else(|| "rgba".find(letter).map(|lane| (lane as u32, true)))
}

/// The lanes `.xzy` or `.rgb` names, among the first `count`.
fn swizzle(field: &str, count: u32) -> Option<Vec<u32>> {
    let lanes: Vec<(u32, bool)> = field.chars().map(lane_of).collect::<Option<_>>()?;
    let same_set = lanes.windows(2).all(|pair| pair[0].1 == pair[1].1);
    let fits = lanes.iter().all(|&(lane, _)| lane < count);
    (same_set && fits && (1..=4).contains(&lanes.len())).then(|| lanes.iter().map(|&(lane, _)| lane).collect())
}

impl Lowerer<'_> {
    /// An expression whose value nothing reads.
    pub(super) fn discarded(&mut self, expression: &MslExpression) -> Result<(), String> {
        self.expression(expression, None).map(drop)
    }

    /// The value of an initializer or other expression as `kind`.
    pub(super) fn initial(&mut self, expression: &MslExpression, kind: &Type) -> Result<Value, String> {
        use MslExpression as E;
        match expression {
            E::InitializerList(items) => self.list(kind, items),
            _ => {
                let value = self.expression(expression, Some(kind))?;
                if let (Operand::Place(place), Type::Array(..)) = (&value, kind) {
                    if place.kind == *kind {
                        // The whole array, not a pointer to it.
                        let place = place.clone();
                        let type_index = self.builder.value_type(kind);
                        let id = self.body.load(type_index, place.address, 0);
                        return Ok(Value::new(id, kind.clone()));
                    }
                }
                let value = self.read(value)?;
                if matches!(kind, Type::Void) {
                    return Ok(value);
                }
                self.convert(value, &kind.loaded())
            }
        }
    }

    /// The type an expression has, leaving nothing of it behind: no instruction, no change.
    pub(super) fn kind_of(&mut self, expression: &MslExpression, expected: Option<&Type>) -> Result<Type, String> {
        let mark = self.body.mark();
        let operand = self.expression(expression, expected);
        self.body.rewind(mark);
        Ok(match operand? {
            Operand::Value(value) => value.kind,
            Operand::Place(place) if place.lanes.is_some() => place_value_kind(&place),
            Operand::Place(place) => place.kind,
        })
    }

    pub(super) fn value_of(&mut self, expression: &MslExpression) -> Result<Value, String> {
        let operand = self.expression(expression, None)?;
        self.read(operand)
    }

    pub(super) fn expression(
        &mut self,
        expression: &MslExpression,
        expected: Option<&Type>,
    ) -> Result<Operand, String> {
        use MslExpression as E;
        if self.body.too_large() {
            return Err("the shader grows too large".to_string());
        }
        Ok(match expression {
            E::IntLiteral(text) => Operand::Value(self.integer_literal(text)?),
            E::FloatLiteral(text) => Operand::Value(self.float_literal(text)?),
            E::BoolLiteral(value) => {
                let id = self.builder.truth(*value);
                Operand::Value(Value::new(id, Type::Scalar(Scalar::Bool)))
            }
            E::Ident(name) => self.named_value(name)?,
            E::Unary {
                operator,
                operand,
                is_postfix,
            } => self.unary(operator, operand, *is_postfix)?,
            E::Binary { operator, left, right } => self.binary_expression(operator, left, right, expected)?,
            E::Ternary {
                condition,
                then_expression,
                else_expression,
            } => self.choose(condition, then_expression, else_expression, expected)?,
            E::Call {
                callee,
                template_arguments,
                arguments,
            } => self.call(callee, template_arguments, arguments, expected)?,
            E::MethodCall {
                receiver,
                method,
                arguments,
            } => self.method(receiver, method, arguments)?,
            E::Member { receiver, field } => self.member(receiver, field)?,
            E::Index { receiver, index } => self.index(receiver, index)?,
            E::Cast {
                target_type,
                expression,
            } if target_type.is_reference => self.reference_cast(target_type, expression)?,
            E::Cast {
                target_type,
                expression,
            } => Operand::Value(self.written_cast(target_type, expression)?),
            E::Bitcast {
                target_type,
                expression,
            } => Operand::Value(self.bitcast_to(target_type, expression)?),
            E::InitializerList(items) => {
                let kind = expected.ok_or("a braced list of no known type")?.clone();
                Operand::Value(self.list(&kind, items)?)
            }
            E::NamedInitializer { field, .. } => return Err(format!("'.{field}' outside a braced list")),
        })
    }

    fn integer_literal(&mut self, text: &str) -> Result<Value, String> {
        let (number, scalar) = integer_from_text(text).ok_or_else(|| format!("'{text}' is no whole number"))?;
        let type_index = self.builder.scalar_type(scalar);
        let mask = match scalar.bits() {
            64 => u64::MAX,
            bits => (1u64 << bits) - 1,
        };
        let id = self.builder.number(type_index, number as u64 & mask);
        Ok(Value::new(id, Type::Scalar(scalar)))
    }

    fn float_literal(&mut self, text: &str) -> Result<Value, String> {
        let (digits, scalar) = match text.strip_suffix(['h', 'H']) {
            Some(digits) => (digits, Scalar::Half),
            None => (text.trim_end_matches(['f', 'F', 'l', 'L']), Scalar::Float),
        };
        let number: f32 = digits.parse().map_err(|_| format!("'{text}' is no number"))?;
        Ok(self.float_constant(scalar, number))
    }

    pub(super) fn float_constant(&mut self, scalar: Scalar, number: f32) -> Value {
        let type_index = self.builder.scalar_type(scalar);
        let id = self.builder.number(type_index, u64::from(number.to_bits()));
        Value::new(id, Type::Scalar(scalar))
    }

    pub(super) fn int_constant(&mut self, scalar: Scalar, number: i64) -> Value {
        if scalar.is_float() {
            return self.float_constant(scalar, number as f32);
        }
        let type_index = self.builder.scalar_type(scalar);
        let mask = match scalar.bits() {
            64 => u64::MAX,
            bits => (1u64 << bits) - 1,
        };
        let id = self.builder.number(type_index, number as u64 & mask);
        Value::new(id, Type::Scalar(scalar))
    }

    pub(super) fn numeric_limit(&mut self, limit: &str, scalar: Scalar) -> Result<Value, String> {
        Ok(match (limit, scalar) {
            ("infinity", Scalar::Float | Scalar::Half | Scalar::Bfloat) => self.float_constant(scalar, f32::INFINITY),
            ("quiet_NaN" | "signaling_NaN", Scalar::Float | Scalar::Half | Scalar::Bfloat) => {
                self.float_constant(scalar, f32::NAN)
            }
            ("epsilon", Scalar::Half) => self.float_constant(scalar, f32::from_bits(0x3a80_0000)),
            ("epsilon", Scalar::Bfloat) => self.float_constant(scalar, f32::from_bits(0x3c00_0000)),
            ("epsilon", Scalar::Float) => self.float_constant(scalar, f32::EPSILON),
            ("denorm_min", Scalar::Half) => self.float_constant(scalar, f32::from_bits(0x3380_0000)),
            ("denorm_min", Scalar::Bfloat) => self.float_constant(scalar, f32::from_bits(0x0001_0000)),
            ("denorm_min", Scalar::Float) => self.float_constant(scalar, f32::from_bits(1)),
            ("max", Scalar::Half) => self.float_constant(scalar, 65504.0),
            ("lowest", Scalar::Half) => self.float_constant(scalar, -65504.0),
            ("min", Scalar::Half) => self.float_constant(scalar, f32::from_bits(0x3880_0000)),
            ("max", Scalar::Bfloat) => self.float_constant(scalar, f32::from_bits(0x7f7f_0000)),
            ("lowest", Scalar::Bfloat) => self.float_constant(scalar, f32::from_bits(0xff7f_0000)),
            ("min", Scalar::Bfloat) => self.float_constant(scalar, f32::from_bits(0x0080_0000)),
            ("max", Scalar::Float) => self.float_constant(scalar, f32::MAX),
            ("lowest", Scalar::Float) => self.float_constant(scalar, f32::MIN),
            ("min", Scalar::Float) => self.float_constant(scalar, f32::MIN_POSITIVE),
            ("max", Scalar::Bool) => self.int_constant(Scalar::Bool, 1),
            ("max", Scalar::Char) => self.int_constant(Scalar::Char, i64::from(i8::MAX)),
            ("min" | "lowest", Scalar::Char) => self.int_constant(Scalar::Char, i64::from(i8::MIN)),
            ("max", Scalar::Uchar) => self.int_constant(Scalar::Uchar, i64::from(u8::MAX)),
            ("max", Scalar::Short) => self.int_constant(Scalar::Short, i64::from(i16::MAX)),
            ("min" | "lowest", Scalar::Short) => self.int_constant(Scalar::Short, i64::from(i16::MIN)),
            ("max", Scalar::Ushort) => self.int_constant(Scalar::Ushort, i64::from(u16::MAX)),
            ("max", Scalar::Int) => self.int_constant(Scalar::Int, i64::from(i32::MAX)),
            ("min" | "lowest", Scalar::Int) => self.int_constant(Scalar::Int, i64::from(i32::MIN)),
            ("max", Scalar::Uint) => self.int_constant(Scalar::Uint, i64::from(u32::MAX)),
            ("max", Scalar::Long) => self.int_constant(Scalar::Long, i64::MAX),
            ("min" | "lowest", Scalar::Long) => self.int_constant(Scalar::Long, i64::MIN),
            ("max", Scalar::Ulong) => self.int_constant(Scalar::Ulong, u64::MAX as i64),
            ("min" | "lowest", Scalar::Bool | Scalar::Uchar | Scalar::Ushort | Scalar::Uint | Scalar::Ulong) => {
                self.int_constant(scalar, 0)
            }
            ("epsilon" | "denorm_min" | "infinity" | "quiet_NaN" | "signaling_NaN", _) => self.int_constant(scalar, 0),
            _ => return Err(format!("'numeric_limits::{limit}' is not supported")),
        })
    }

    fn named_value(&mut self, name: &str) -> Result<Operand, String> {
        if let Some(local) = self.find(name) {
            return Ok(local.clone());
        }
        match self.names.get(name) {
            Some(&Bound::Number(number)) => return Ok(Operand::Value(self.int_constant(Scalar::Int, number))),
            Some(Bound::Type(_)) => return Err(format!("the type '{name}' used as a value")),
            None => {}
        }
        if let Some(found) = self.program_value(name)? {
            return Ok(found);
        }
        if let Some(value) = self.library_constant(name) {
            return Ok(Operand::Value(value));
        }
        Err(format!("'{name}' is not known"))
    }

    fn unary(&mut self, operator: &str, operand: &MslExpression, is_postfix: bool) -> Result<Operand, String> {
        match operator {
            "++" | "--" => {
                let target = self.expression(operand, None)?;
                let place = self.place_of(target)?;
                let old = self.load_place(&place)?;
                let new = match &old.kind {
                    Type::Pointer(..) => {
                        let step = self.builder.long(match operator {
                            "++" => 1,
                            _ => u64::MAX,
                        });
                        let moved = self.pointed(&old, step)?;
                        Value::new(moved.address, old.kind.clone())
                    }
                    _ => {
                        let one = self.int_constant(Scalar::Int, 1);
                        let symbol = if operator == "++" { "+" } else { "-" };
                        self.operate(symbol, old.clone(), one)?
                    }
                };
                self.store_place(&place, &new)?;
                Ok(match is_postfix {
                    true => Operand::Value(old),
                    false => Operand::Place(place),
                })
            }
            "*" => {
                let value = self.value_of(operand)?;
                Ok(Operand::Place(self.dereference(&value)?))
            }
            "&" => {
                let target = self.expression(operand, None)?;
                let place = self.place_of(target)?;
                if place.lanes.is_some() {
                    return Err("the address of a swizzle".to_string());
                }
                let kind = Type::pointer(place.kind.clone(), place.space);
                Ok(Operand::Value(Value::new(place.address, kind)))
            }
            _ => {
                let value = self.value_of(operand)?;
                Ok(Operand::Value(self.signed_value(operator, value)?))
            }
        }
    }

    fn binary_expression(
        &mut self,
        operator: &str,
        left: &MslExpression,
        right: &MslExpression,
        expected: Option<&Type>,
    ) -> Result<Operand, String> {
        match operator {
            "," => {
                self.discarded(left)?;
                self.expression(right, expected)
            }
            "=" => {
                let target = self.expression(left, None)?;
                if let Operand::Value(value) = &target {
                    // Writing into a texture's texel is written `write`; nothing else is assignable.
                    return Err(format!("a value of '{}' assigned to", value.kind.metal_name()));
                }
                let place = self.place_of(target)?;
                let value = self.initial(right, &place_value_kind(&place))?;
                self.store_place(&place, &value)?;
                Ok(Operand::Place(place))
            }
            "&&" | "||" => Ok(Operand::Value(self.short_circuit(operator == "&&", left, right)?)),
            "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                let (left, right) = (self.value_of(left)?, self.value_of(right)?);
                Ok(Operand::Value(self.compare_values(operator, left, right)?))
            }
            _ => {
                if let Some(symbol) = operator.strip_suffix('=') {
                    let target = self.expression(left, None)?;
                    let place = self.place_of(target)?;
                    let old = self.load_place(&place)?;
                    let right = self.value_of(right)?;
                    let new = self.operate(symbol, old, right)?;
                    let new = self.convert(new, &place_value_kind(&place))?;
                    self.store_place(&place, &new)?;
                    return Ok(Operand::Place(place));
                }
                let (left, right) = (self.value_of(left)?, self.value_of(right)?);
                Ok(Operand::Value(self.operate(operator, left, right)?))
            }
        }
    }

    /// `a && b` and `a || b`, where `b` runs only when it matters.
    fn short_circuit(&mut self, both: bool, left: &MslExpression, right: &MslExpression) -> Result<Value, String> {
        let first = self.value_of(left)?;
        if let Some((_, count @ 2..)) = first.kind.numbers() {
            let kind = Type::Vector(Scalar::Bool, count);
            let first = self.convert(first, &kind)?;
            let second = self.value_of(right)?;
            let second = self.convert(second, &kind)?;
            return self.operate(if both { "&" } else { "|" }, first, second);
        }
        let truth = Type::Scalar(Scalar::Bool);
        let first = self.convert(first, &truth)?;
        let place = self.variable(&truth);
        self.store_place(&place, &first)?;
        let more = self.body.new_block();
        let after = self.body.new_block();
        match both {
            true => self.body.branch(first.id, more, after),
            false => self.body.branch(first.id, after, more),
        }
        self.body.switch_to(more);
        let second = self.value_of(right)?;
        let second = self.convert(second, &truth)?;
        self.store_place(&place, &second)?;
        self.body.jump(after);
        self.body.switch_to(after);
        self.load_place(&place)
    }

    fn choose(
        &mut self,
        condition: &MslExpression,
        then_expression: &MslExpression,
        else_expression: &MslExpression,
        expected: Option<&Type>,
    ) -> Result<Operand, String> {
        let chosen = self.value_of(condition)?;
        if let Some((_, count @ 2..)) = chosen.kind.numbers() {
            // A vector of choices picks lane by lane, as `select` does.
            let yes = self.value_of(then_expression)?;
            let no = self.value_of(else_expression)?;
            let yes = match yes.kind.numbers() {
                Some((_, 1)) => self.splat(&yes, count)?,
                _ => yes,
            };
            let no = self.convert(no, &yes.kind)?;
            let chosen = self.convert(chosen, &Type::Vector(Scalar::Bool, count))?;
            let type_index = self.builder.value_type(&yes.kind);
            let id = self.body.select(type_index, chosen.id, yes.id, no.id);
            return Ok(Operand::Value(Value::new(id, yes.kind)));
        }
        let chosen = self.convert(chosen, &Type::Scalar(Scalar::Bool))?;
        let yes = self.body.new_block();
        let no = self.body.new_block();
        let after = self.body.new_block();
        self.body.branch(chosen.id, yes, no);
        let inferred_from_else =
            if expected.is_none() && super::super::msl_expressions::is_default_constructible(then_expression) {
                Some(self.kind_of(else_expression, None)?)
            } else {
                None
            };
        let then_expected = expected.or(inferred_from_else.as_ref());
        self.body.switch_to(yes);
        let first = self.expression(then_expression, then_expected)?;
        let first = self.read(first)?;
        let yes_end = self.body.current;
        self.body.switch_to(no);
        let second = self.expression(else_expression, expected.or(Some(&first.kind)))?;
        let second = self.read(second)?;
        let no_end = self.body.current;
        if first.kind == Type::Void || second.kind == Type::Void {
            self.body.switch_to(yes_end);
            self.body.jump(after);
            self.body.switch_to(no_end);
            self.body.jump(after);
            self.body.switch_to(after);
            return Ok(Operand::Value(first));
        }
        let kind = self.meeting_type(&first.kind, &second.kind)?;
        let place = self.variable(&kind);
        for (end, value) in [(yes_end, first), (no_end, second)] {
            self.body.switch_to(end);
            let value = self.convert(value, &kind)?;
            self.store_place(&place, &value)?;
            self.body.jump(after);
        }
        self.body.switch_to(after);
        Ok(Operand::Value(self.load_place(&place)?))
    }

    fn member(&mut self, receiver: &MslExpression, field: &str) -> Result<Operand, String> {
        let mut target = self.expression(receiver, None)?;
        // `->` reads as `.`, so a pointer is followed first.
        let pointer = match &target {
            Operand::Value(value) => matches!(value.kind, Type::Pointer(..)),
            Operand::Place(place) => matches!(place.kind, Type::Pointer(..)),
        };
        if pointer {
            let value = self.read(target)?;
            target = Operand::Place(self.dereference(&value)?);
        }
        let kind = match &target {
            Operand::Value(value) => value.kind.clone(),
            Operand::Place(place) => place.kind.clone(),
        };
        if let Type::Struct(fields) = &kind {
            let (number, _) = fields
                .field(field)
                .ok_or_else(|| format!("'{}' has no member '{field}'", fields.name))?;
            let place = self.place_of(target)?;
            return Ok(Operand::Place(self.member_place(&place, number)?));
        }
        // SPIRV-Cross's array wrapper keeps its values in `elements`; here it is the array itself.
        if matches!(kind, Type::Array(..)) && field == "elements" {
            return Ok(target);
        }
        let Some((_, count)) = kind.numbers() else {
            return Err(format!("'{}' has no member '{field}'", kind.metal_name()));
        };
        let width = match &target {
            Operand::Place(Place { lanes: Some(named), .. }) => named.len() as u32,
            _ => count,
        };
        let lanes = swizzle(field, width).ok_or_else(|| format!("no lanes '{field}' in '{}'", kind.metal_name()))?;
        match target {
            Operand::Place(place) => {
                let lanes: Vec<u32> = match &place.lanes {
                    Some(outer) => lanes.iter().map(|&lane| outer[lane as usize]).collect(),
                    None => lanes,
                };
                if count == 1 {
                    let value = self.load_place(&place)?;
                    return Ok(Operand::Value(self.lanes_of_value(&value, &lanes)?));
                }
                let whole = Place { lanes: None, ..place };
                if let [lane] = lanes[..] {
                    let index = self.builder.int(i64::from(lane));
                    return Ok(Operand::Place(self.index_place(&whole, index)?));
                }
                Ok(Operand::Place(Place {
                    lanes: Some(lanes),
                    ..whole
                }))
            }
            Operand::Value(value) => Ok(Operand::Value(self.lanes_of_value(&value, &lanes)?)),
        }
    }

    /// An index as a 64-bit number, a known one staying a constant.
    pub(super) fn index_number(&mut self, expression: &MslExpression) -> Result<usize, String> {
        let names = self.names.clone();
        if matches!(expression, MslExpression::IntLiteral(_)) {
            if let Some(number) = self.types.number(expression, &names, 0) {
                return Ok(self.builder.long(number as u64));
            }
        }
        let value = self.value_of(expression)?;
        let Some((scalar, 1)) = value.kind.numbers() else {
            return Err("an index that is no number".to_string());
        };
        let wide = match scalar.is_signed() {
            true => Scalar::Long,
            false => Scalar::Ulong,
        };
        Ok(self.convert(value, &Type::Scalar(wide))?.id)
    }

    fn index(&mut self, receiver: &MslExpression, index: &MslExpression) -> Result<Operand, String> {
        let target = self.expression(receiver, None)?;
        let index = self.index_number(index)?;
        let kind = match &target {
            Operand::Value(value) => value.kind.clone(),
            Operand::Place(place) => place.kind.clone(),
        };
        match kind {
            Type::Pointer(..) => {
                let pointer = self.read(target)?;
                Ok(Operand::Place(self.pointed(&pointer, index)?))
            }
            Type::Vector(scalar, _) | Type::Packed(scalar, _) => {
                if let Operand::Value(value) = &target {
                    let type_index = self.builder.scalar_type(scalar);
                    let id = self.body.extract(type_index, value.id, index);
                    return Ok(Operand::Value(Value::new(id, Type::Scalar(scalar))));
                }
                let place = self.place_of(target)?;
                Ok(Operand::Place(self.index_place(&place, index)?))
            }
            Type::Array(..) | Type::Matrix(..) => {
                let place = self.place_of(target)?;
                Ok(Operand::Place(self.index_place(&place, index)?))
            }
            other => Err(format!("an index into '{}'", other.metal_name())),
        }
    }

    pub(super) fn resolved(&mut self, written: &MslType) -> Result<Type, String> {
        let names = self.names.clone();
        self.types
            .resolve(written, super::super::msl_types::AddressSpace::None, &names)
    }

    fn reference_cast(&mut self, target: &MslType, expression: &MslExpression) -> Result<Operand, String> {
        let kind = self.resolved(target)?;
        let operand = self.expression(expression, None)?;
        match operand {
            Operand::Place(place) if place.lanes.is_none() => Ok(Operand::Place(Place { kind, ..place })),
            other => {
                let value = self.read(other)?;
                match (&kind, &value.kind) {
                    (Type::Texture(_), Type::Texture(_)) => Ok(Operand::Value(Value::new(value.id, kind))),
                    _ => Ok(Operand::Value(self.construct(&kind, vec![value])?)),
                }
            }
        }
    }

    fn written_cast(&mut self, target: &MslType, expression: &MslExpression) -> Result<Value, String> {
        let kind = self.resolved(target)?;
        let value = self.value_of(expression)?;
        if matches!(kind, Type::Void) {
            return Ok(Value::new(0, Type::Void));
        }
        if let Type::Pointer(to, _) = &kind {
            // The words naming the space are not kept, and a cast cannot leave it anyway.
            return match &value.kind {
                Type::Pointer(_, space) => Ok(Value::new(value.id, Type::Pointer(to.clone(), *space))),
                _ => self.convert(value, &kind),
            };
        }
        // A depth texture cast from a plain one, or back, is the same texture.
        if matches!((&kind, &value.kind), (Type::Texture(_), Type::Texture(_))) {
            return Ok(Value::new(value.id, kind));
        }
        self.construct(&kind, vec![value])
    }

    fn bitcast_to(&mut self, target: &MslType, expression: &MslExpression) -> Result<Value, String> {
        let kind = self.resolved(target)?.loaded();
        let value = self.value_of(expression)?;
        if value.kind == kind {
            return Ok(value);
        }
        if value.kind.size() != kind.size() && value.kind.numbers().map(bits_of) != kind.numbers().map(bits_of) {
            return Err(format!(
                "'as_type' from '{}' to '{}'",
                value.kind.metal_name(),
                kind.metal_name()
            ));
        }
        let type_index = self.builder.value_type(&kind);
        let id = self.body.cast(type_index, super::operators::BITCAST, value.id);
        Ok(Value::new(id, kind))
    }
}

fn bits_of((scalar, count): (Scalar, u32)) -> u32 {
    scalar.bits() * count
}

fn place_value_kind(place: &Place) -> Type {
    match (&place.lanes, place.kind.numbers()) {
        (Some(lanes), Some((scalar, _))) => Type::vector(scalar, lanes.len() as u32),
        _ => place.kind.loaded(),
    }
}
