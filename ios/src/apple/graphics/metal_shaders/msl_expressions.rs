//! MSL expressions as typed GLSL ES terms.
//!
//! Used by `msl_statements`, `msl_operators` and `msl_to_glsl`. Spells out MSL's automatic number conversions,
//! turns buffer accesses into byte positions, and maps Metal built-in functions. Uses
//! `msl_scope`, `msl_builtins`, `msl_textures`, `msl_statements`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: `expression` and `value_as`, then private translators for names
//! and calls, and `construct`.

use std::iter::Peekable;

use super::glsl_memory::Offset;
use super::glsl_shapes::{float_literal, Scalar, Shape};
use super::msl_builtins::built_in;
use super::msl_operators::is_assignment;
use super::msl_scope::{convert, Term, Translator};
use super::msl_templates::{type_from_text, Bound};
use super::msl_types::{MslExpression, MslType};

impl Translator<'_> {
    /// Translates an expression and converts the result to the wanted shape.
    pub(crate) fn value_as(&mut self, expression: &MslExpression, wanted: &Shape) -> Result<String, String> {
        if is_default_constructible(expression) {
            return Ok(wanted.zero());
        }
        if let MslExpression::InitializerList(items) = expression {
            return self.construct(wanted, items);
        }
        let (text, shape) = self.value_of(expression)?;
        convert(text, &shape, wanted)
    }

    /// Translates an expression into a plain value and its shape.
    pub(crate) fn value_of(&mut self, expression: &MslExpression) -> Result<(String, Shape), String> {
        let term = self.expression(expression)?;
        self.read(term)
    }

    /// Translates a condition into a GLSL `bool`.
    pub(crate) fn condition(&mut self, expression: &MslExpression) -> Result<String, String> {
        let (text, shape) = self.value_of(expression)?;
        match shape {
            Shape::Scalar(Scalar::Bool) => Ok(text),
            Shape::Scalar(_) => Ok(format!("bool({text})")),
            _ => Err("a condition must be a single value".to_string()),
        }
    }

    /// Translates an expression, keeping buffer positions and textures as such.
    pub(crate) fn expression(&mut self, expression: &MslExpression) -> Result<Term, String> {
        match expression {
            MslExpression::IntLiteral(raw) => integer(raw),
            MslExpression::FloatLiteral(raw) => {
                let value: f32 = raw
                    .trim_end_matches(['f', 'F', 'h', 'H'])
                    .parse()
                    .map_err(|_| format!("bad number '{raw}'"))?;
                Ok(Term::value(float_literal(value), Shape::Scalar(Scalar::Float)))
            }
            MslExpression::BoolLiteral(flag) => Ok(Term::value(flag.to_string(), Shape::Scalar(Scalar::Bool))),
            MslExpression::Ident(name) => self.name(name),
            MslExpression::Unary {
                operator,
                operand,
                is_postfix,
            } => self.unary(operator, operand, *is_postfix),
            MslExpression::Binary { operator, left, right } => {
                if operator == "," {
                    self.sequence(left, right)
                } else if is_assignment(operator) {
                    self.assignment(operator, left, right)
                } else {
                    self.binary(operator, left, right)
                }
            }
            MslExpression::Ternary {
                condition,
                then_expression,
                else_expression,
            } => self.ternary(condition, then_expression, else_expression),
            MslExpression::Call {
                callee,
                template_arguments,
                arguments,
            } => self.call(callee, template_arguments, arguments),
            MslExpression::MethodCall {
                receiver,
                method,
                arguments,
            } => {
                let receiver = self.expression(receiver)?;
                self.method(receiver, method, arguments)
            }
            MslExpression::Member { receiver, field } => {
                let receiver = self.expression(receiver)?;
                self.member(receiver, field)
            }
            MslExpression::Index { receiver, index } => {
                let receiver = self.expression(receiver)?;
                if let Some(indexed) = self.index_resource(&receiver, index)? {
                    return Ok(indexed);
                }
                let (index, _) = self.value_of(index)?;
                self.index(receiver, &index)
            }
            MslExpression::Cast {
                target_type,
                expression: inner,
            } => {
                if target_type.is_pointer || target_type.is_reference {
                    return self.other_view(target_type, inner);
                }
                if target_type.name == "void" {
                    if let Some(effect) = self.effect(inner)? {
                        if !effect.bytes().all(|byte| byte.is_ascii_digit()) {
                            self.pending.push(format!("{effect};"));
                        }
                    }
                    return Ok(Term::Nothing(String::new()));
                }
                let shape = self.resolve(target_type)?;
                let text = match inner.as_ref() {
                    MslExpression::InitializerList(items) => self.construct(&shape, items)?,
                    inner => format!("{}({})", shape.glsl(), self.value_of(inner)?.0),
                };
                Ok(Term::value(text, shape))
            }
            MslExpression::Bitcast {
                target_type,
                expression: inner,
            } => self.bitcast(target_type, inner),
            MslExpression::InitializerList(_) | MslExpression::NamedInitializer { .. } => {
                Err("a braced list needs a known type".to_string())
            }
        }
    }

    /// Two expressions worked out one after another; the second is the answer.
    fn sequence(&mut self, left: &MslExpression, right: &MslExpression) -> Result<Term, String> {
        let first = self.effect(left)?;
        let before_second = self.pending.len();
        let second = self.expression(right)?;
        let Some(first) = first else {
            return Ok(second);
        };
        if matches!(second, Term::Nothing(_)) || self.pending.len() > before_second {
            self.pending.insert(before_second, format!("{first};"));
            return Ok(second);
        }
        let (text, shape) = self.read(second)?;
        Ok(Term::value(format!("({first}, {text})"), shape))
    }

    /// `(device uint*)&place`: the same place seen as another type.
    fn other_view(&mut self, target: &MslType, inner: &MslExpression) -> Result<Term, String> {
        let mut element = target.clone();
        (element.is_pointer, element.is_reference) = (false, false);
        let element = self.pointed_at(&element)?;
        match self.expression(inner)? {
            Term::Place { buffer, offset, .. } | Term::Pointer { buffer, offset, .. } if target.is_pointer => {
                Ok(Term::Pointer {
                    buffer,
                    offset,
                    element,
                })
            }
            Term::LocalPointer {
                array,
                array_element,
                byte_offset,
                assignable,
                ..
            } if target.is_pointer => Ok(Term::LocalPointer {
                array,
                array_element,
                byte_offset,
                view_element: element,
                assignable,
            }),
            Term::Value {
                text,
                shape: Shape::Array(array_element, _),
                assignable,
            } if target.is_pointer => Ok(Term::LocalPointer {
                array: text,
                array_element: *array_element,
                byte_offset: Offset::default(),
                view_element: element,
                assignable,
            }),
            Term::Place { buffer, offset, .. } => Ok(Term::Place {
                buffer,
                offset,
                shape: element,
            }),
            // A vector's lanes, or the value itself, seen through its address.
            Term::Value {
                text,
                shape,
                assignable,
            } if shape.glsl() == element.glsl()
                || shape
                    .base()
                    .is_some_and(|base| Shape::Scalar(base).glsl() == element.glsl()) =>
            {
                Ok(Term::Value {
                    text,
                    shape,
                    assignable,
                })
            }
            _ => Err(format!("a local value seen as {} is not supported", element.glsl())),
        }
    }

    fn name(&mut self, name: &str) -> Result<Term, String> {
        if let Some(term) = self.lookup(name) {
            return Ok(term);
        }
        if name == "nullptr" {
            return Ok(Term::NullPointer);
        }
        if let Some(Bound::Number(number)) = self.bounds.get(name) {
            return Ok(Term::value(format!("{number}u"), Shape::Scalar(Scalar::Uint)));
        }
        let constant = match name.strip_prefix("metal::").unwrap_or(name) {
            "M_PI_F" | "M_PI_H" => std::f32::consts::PI,
            "M_PI_2_F" => std::f32::consts::FRAC_PI_2,
            "M_1_PI_F" => std::f32::consts::FRAC_1_PI,
            "M_E_F" => std::f32::consts::E,
            "FLT_MAX" | "MAXFLOAT" | "HALF_MAX" => f32::MAX,
            "FLT_MIN" => f32::MIN_POSITIVE,
            "FLT_EPSILON" => f32::EPSILON,
            "INFINITY" | "HUGE_VALF" => f32::INFINITY,
            "NAN" => f32::NAN,
            _ => return Err(format!("'{name}' is not declared")),
        };
        Ok(Term::value(float_literal(constant), Shape::Scalar(Scalar::Float)))
    }

    fn call(&mut self, callee: &str, open: &[String], arguments: &[MslExpression]) -> Result<Term, String> {
        let mut name = callee;
        for prefix in ["metal::", "fast::", "precise::", "simd::"] {
            name = name.strip_prefix(prefix).unwrap_or(name);
        }
        if let Some(limit) = name.strip_prefix("numeric_limits::") {
            let target = open
                .first()
                .map(|text| self.resolve(&type_from_text(text)))
                .transpose()?
                .unwrap_or(Shape::Scalar(Scalar::Float));
            return numeric_limit(limit, &target);
        }
        if name == "sizeof" {
            let [target] = arguments else {
                return Err("'sizeof' takes one argument".to_string());
            };
            if let MslExpression::Ident(type_name) = target {
                if let Ok(shape) = self.resolve(&type_from_text(type_name)) {
                    return Ok(Term::value(format!("{}u", shape.size()), Shape::Scalar(Scalar::Uint)));
                }
            }
            let pending = self.pending.clone();
            let size = match self.expression(target)? {
                Term::Value { shape, .. } | Term::Place { shape, .. } => shape.size(),
                Term::SwizzledPlace { base, lanes, .. } => base.size() * lanes.len() as u64,
                Term::Pointer { .. } | Term::UnboundPointer { .. } | Term::LocalPointer { .. } => 8,
                _ => return Err("cannot determine size of this expression".to_string()),
            };
            self.pending = pending;
            return Ok(Term::value(format!("{size}u"), Shape::Scalar(Scalar::Uint)));
        }
        if matches!(
            name,
            "spvDepthCast"
                | "spvTextureCast"
                | "spvGatherSwizzle"
                | "spvGatherCompareSwizzle"
                | "spvGatherConstOffsets"
                | "spvGatherCompareConstOffsets"
        ) {
            // What SPIRV-Cross writes for these goes through textures or variadic templates.
            if let Some(answer) = self.special_call(name, arguments)? {
                return Ok(answer);
            }
        }
        if self
            .program
            .functions
            .iter()
            .any(|function| function.stage.is_none() && function.name == name)
        {
            return self.helper_call(name, open, arguments);
        }
        if let Some(reason) = self.program.unread.get(name) {
            return Err(format!("'{name}': {reason}"));
        }
        if let ("is_function_constant_defined", [MslExpression::Ident(wanted)]) = (name, arguments) {
            let mut constants = self.program.constants.iter();
            let given = constants.any(|item| item.constant.name == *wanted && item.given.is_some());
            return Ok(Term::value(given.to_string(), Shape::Scalar(Scalar::Bool)));
        }
        if let Some(barrier) = self.barrier_call(name, arguments) {
            return Ok(barrier);
        }
        if name == "discard_fragment" {
            self.pending.push("discard;".to_string());
            return Ok(Term::Nothing(String::new()));
        }
        if name == "simd_is_helper_thread" {
            return Ok(Term::value("gl_HelperInvocation", Shape::Scalar(Scalar::Bool)));
        }
        if name.starts_with("atomic_") {
            return self.atomic(name, arguments);
        }
        if let Some(answer) = self.special_call(name, arguments)? {
            return Ok(answer);
        }
        let mut declared = MslType::plain(name);
        declared.template_arguments = open.to_vec();
        if matches!(name, "array" | "spvUnsafeArray") {
            // `array<Kind, length>(...)`: the element first, then the length.
            let [element, length] = open else {
                return Err("an array needs a type and a length".to_string());
            };
            declared = type_from_text(element);
            declared.dimensions.insert(0, length.clone());
        }
        let is_type = Shape::parse(name).is_some()
            || matches!(
                name,
                "vec" | "matrix" | "array" | "spvUnsafeArray" | "gradient2d" | "gradientcube" | "gradient3d"
            )
            || self.bounds.contains_key(name)
            || self.program.type_aliases.contains_key(name)
            || self.program.structs.iter().any(|item| item.name == name);
        if is_type {
            let shape = self.resolve(&declared)?;
            // `array<float, 2>({ 1.0, 2.0 })` says the same without the inner braces.
            let items = match arguments {
                [MslExpression::InitializerList(items)] => items,
                _ => arguments,
            };
            let text = self.construct(&shape, items)?;
            return Ok(Term::value(text, shape));
        }
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            values.push(self.value_of(argument)?);
        }
        built_in(&mut self.helpers, name, values)
    }

    /// A constructor call or braced initializer for a shape, following C++ aggregate rules.
    pub(crate) fn construct(&mut self, shape: &Shape, items: &[MslExpression]) -> Result<String, String> {
        if items.is_empty() {
            return Ok(shape.zero());
        }
        match shape {
            Shape::Struct(_) | Shape::Array(..) => {
                let mut rest = items.iter().peekable();
                let built = self.construct_aggregate(shape, &mut rest, true)?;
                if rest.peek().is_some() {
                    return Err(format!("too many initializers for {}", shape.glsl()));
                }
                Ok(built)
            }
            Shape::Matrix(..) if items.len() == 1 => {
                let (text, from) = self.value_of(&items[0])?;
                if let Ok(converted) = convert(text.clone(), &from, shape) {
                    return Ok(converted);
                }
                Ok(format!("{}({text})", shape.glsl()))
            }
            Shape::Vector(base, lanes) | Shape::Packed(base, lanes) => {
                let mut parts = Vec::with_capacity(items.len());
                let mut supplied_lanes = 0u32;
                for item in items {
                    let (text, item_shape) = self.value_of(item)?;
                    supplied_lanes += item_shape.lanes();
                    parts.push(text);
                }
                if items.len() > 1 && supplied_lanes < *lanes {
                    let zero = Shape::Scalar(*base).zero();
                    for _ in supplied_lanes..*lanes {
                        parts.push(zero.clone());
                    }
                }
                Ok(format!("{}({})", shape.glsl(), parts.join(", ")))
            }
            // GLSL scalar and matrix constructors convert their arguments themselves.
            _ => {
                let mut parts = Vec::with_capacity(items.len());
                for item in items {
                    parts.push(self.value_of(item)?.0);
                }
                Ok(format!("{}({})", shape.glsl(), parts.join(", ")))
            }
        }
    }

    /// Consumes initializers for `shape` from `rest`, zero-filling omitted members and allowing
    /// nested structs/arrays with or without inner braces (C++ aggregate initialization).
    fn construct_aggregate<'e, I>(
        &mut self,
        shape: &Shape,
        rest: &mut Peekable<I>,
        braced: bool,
    ) -> Result<String, String>
    where
        I: Iterator<Item = &'e MslExpression>,
    {
        let Some(&next) = rest.peek() else {
            return Ok(shape.zero());
        };
        if !braced {
            if is_default_constructible(next) {
                rest.next();
                return Ok(shape.zero());
            }
            if let MslExpression::InitializerList(inner) = next {
                rest.next();
                return self.construct(shape, inner);
            }
            if !matches!(shape, Shape::Struct(_) | Shape::Array(..)) {
                rest.next();
                return self.value_as(next, shape);
            }
            if !matches!(next, MslExpression::NamedInitializer { .. }) {
                if let Some(whole) = self.try_whole_value(next, shape)? {
                    rest.next();
                    return Ok(whole);
                }
            }
        }
        match shape {
            Shape::Struct(fields) => {
                if braced && rest.size_hint() == (1, Some(1)) {
                    if let Some(&only) = rest.peek() {
                        if !matches!(
                            only,
                            MslExpression::InitializerList(_) | MslExpression::NamedInitializer { .. }
                        ) {
                            if let Some(whole) = self.try_whole_value(only, shape)? {
                                rest.next();
                                return Ok(whole);
                            }
                        }
                    }
                }
                if matches!(rest.peek(), Some(MslExpression::NamedInitializer { .. })) {
                    let mut parts: Vec<String> = fields.fields.iter().map(|(_, field)| field.zero()).collect();
                    for item in rest.by_ref() {
                        let MslExpression::NamedInitializer { field, value } = item else {
                            return Err(format!("{} mixes named and unnamed members", fields.name));
                        };
                        let place = fields.fields.iter().position(|(name, _)| name == field);
                        let place = place.ok_or_else(|| format!("{} has no member {field}", fields.name))?;
                        parts[place] = self.value_as(value, &fields.fields[place].1)?;
                    }
                    return Ok(format!("{}({})", shape.glsl(), parts.join(", ")));
                }
                let mut parts = Vec::with_capacity(fields.fields.len());
                for (_, field) in &fields.fields {
                    parts.push(self.construct_aggregate(field, rest, false)?);
                }
                Ok(format!("{}({})", shape.glsl(), parts.join(", ")))
            }
            Shape::Array(element, count) => {
                if braced && rest.size_hint() == (1, Some(1)) {
                    if let Some(&only) = rest.peek() {
                        if !matches!(only, MslExpression::InitializerList(_)) {
                            if let Some(whole) = self.try_whole_value(only, shape)? {
                                rest.next();
                                return Ok(whole);
                            }
                        }
                    }
                }
                let mut parts = Vec::with_capacity(*count as usize);
                for _ in 0..*count {
                    parts.push(self.construct_aggregate(element, rest, false)?);
                }
                Ok(format!("{}({})", shape.glsl(), parts.join(", ")))
            }
            _ => match rest.next() {
                Some(item) => self.value_as(item, shape),
                None => Ok(shape.zero()),
            },
        }
    }

    /// Evaluates `expression` as a whole aggregate value when its type already matches or converts to `wanted`.
    fn try_whole_value(&mut self, expression: &MslExpression, wanted: &Shape) -> Result<Option<String>, String> {
        let pending_before = self.pending.len();
        let temporaries_before = self.temporaries;
        let Ok((text, from)) = self.value_of(expression) else {
            self.pending.truncate(pending_before);
            self.temporaries = temporaries_before;
            return Ok(None);
        };
        if let Ok(converted) = convert(text, &from, wanted) {
            return Ok(Some(converted));
        }
        self.pending.truncate(pending_before);
        self.temporaries = temporaries_before;
        Ok(None)
    }
}

/// Whether `expression` is naga's `DefaultConstructible()` universal zero-value helper.
pub(crate) fn is_default_constructible(expression: &MslExpression) -> bool {
    matches!(
        expression,
        MslExpression::Call {
            callee,
            arguments,
            ..
        } if callee.strip_prefix("metal::").unwrap_or(callee) == "DefaultConstructible" && arguments.is_empty()
    )
}

fn numeric_limit(limit: &str, target: &Shape) -> Result<Term, String> {
    let base = target.base().unwrap_or(Scalar::Float);
    let text = match (limit, base) {
        ("infinity", Scalar::Float | Scalar::Half) => float_literal(f32::INFINITY),
        ("quiet_NaN" | "signaling_NaN", Scalar::Float | Scalar::Half) => float_literal(f32::NAN),
        ("epsilon", Scalar::Half) => float_literal(f32::from_bits(0x3a80_0000)),
        ("epsilon", Scalar::Float) => float_literal(f32::EPSILON),
        ("denorm_min", Scalar::Half) => float_literal(f32::from_bits(0x3380_0000)),
        ("denorm_min", Scalar::Float) => float_literal(f32::from_bits(1)),
        ("max", Scalar::Half) => float_literal(65504.0),
        ("lowest", Scalar::Half) => float_literal(-65504.0),
        ("min", Scalar::Half) => float_literal(f32::from_bits(0x3880_0000)),
        ("max", Scalar::Float) => float_literal(f32::MAX),
        ("lowest", Scalar::Float) => float_literal(f32::MIN),
        ("min", Scalar::Float) => float_literal(f32::MIN_POSITIVE),
        ("max", Scalar::Bool) => "true".to_string(),
        ("min" | "lowest" | "epsilon" | "denorm_min" | "infinity" | "quiet_NaN" | "signaling_NaN", Scalar::Bool) => {
            "false".to_string()
        }
        ("max", Scalar::Char) => i8::MAX.to_string(),
        ("min" | "lowest", Scalar::Char) => i8::MIN.to_string(),
        ("max", Scalar::Uchar) => format!("{}u", u8::MAX),
        ("max", Scalar::Short) => i16::MAX.to_string(),
        ("min" | "lowest", Scalar::Short) => i16::MIN.to_string(),
        ("max", Scalar::Ushort) => format!("{}u", u16::MAX),
        ("max", Scalar::Int) => i32::MAX.to_string(),
        ("min" | "lowest", Scalar::Int) => "(-2147483647 - 1)".to_string(),
        ("max", Scalar::Uint) => format!("{}u", u32::MAX),
        (
            "min" | "lowest" | "epsilon" | "denorm_min" | "infinity" | "quiet_NaN" | "signaling_NaN",
            Scalar::Uchar | Scalar::Ushort | Scalar::Uint,
        ) => "0u".to_string(),
        (
            "epsilon" | "denorm_min" | "infinity" | "quiet_NaN" | "signaling_NaN",
            Scalar::Char | Scalar::Short | Scalar::Int,
        ) => "0".to_string(),
        _ => return Err(format!("numeric_limits::{limit} is not supported")),
    };
    Ok(Term::value(text, Shape::Scalar(base)))
}

fn integer(raw: &str) -> Result<Term, String> {
    let unsigned = raw.contains(['u', 'U']);
    let digits = raw.trim_end_matches(['u', 'U', 'l', 'L']);
    let value = match digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => digits.parse::<u64>(),
    }
    .ok()
    .and_then(|value| u32::try_from(value).ok())
    .ok_or_else(|| format!("integer '{raw}' is too large"))?;
    // A constant too big for `int` is unsigned, as in C.
    Ok(if unsigned || value > i32::MAX as u32 {
        Term::value(format!("{value}u"), Shape::Scalar(Scalar::Uint))
    } else {
        Term::value(value.to_string(), Shape::Scalar(Scalar::Int))
    })
}
