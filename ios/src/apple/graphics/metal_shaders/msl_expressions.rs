//! MSL expressions as typed GLSL ES terms.
//!
//! Used by `msl_statements`, `msl_operators` and `msl_to_glsl`. Spells out MSL's automatic number conversions,
//! turns buffer accesses into byte positions, and maps Metal built-in functions. Uses
//! `msl_scope`, `msl_builtins`, `msl_textures`, `msl_statements`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: `expression` and `value_as`, then private translators for names,
//! members, indices and calls, `construct`, and the swizzle helper.

use super::glsl_memory::Offset;
use super::glsl_shapes::{float_literal, identifier, Scalar, Shape};
use super::msl_builtins::built_in;
use super::msl_operators::is_assignment;
use super::msl_scope::{convert, Term, Translator};
use super::msl_templates::{type_from_text, Bound};
use super::msl_types::{MslExpression, MslType};

impl Translator<'_> {
    /// Translates an expression and converts the result to the wanted shape.
    pub(crate) fn value_as(&mut self, expression: &MslExpression, wanted: &Shape) -> Result<String, String> {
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

    fn member(&mut self, receiver: Term, field: &str) -> Result<Term, String> {
        match receiver {
            Term::ArgumentBuffer {
                buffer_index,
                buffer_slot,
                struct_name,
                base_offset,
            } => self.argument_member(buffer_index, buffer_slot, &struct_name, base_offset, field),
            Term::Pointer {
                buffer,
                offset,
                element,
            } => {
                let first = Term::Place {
                    buffer,
                    offset,
                    shape: element,
                };
                self.member(first, field)
            }
            Term::Place { buffer, offset, shape } => match &shape {
                Shape::Struct(fields) => {
                    let wanted = identifier(field);
                    let (position, (_, inner)) = fields
                        .fields
                        .iter()
                        .enumerate()
                        .find(|(_, (name, _))| *name == wanted)
                        .ok_or_else(|| format!("no member '{field}' in {}", fields.name))?;
                    Ok(Term::Place {
                        buffer,
                        offset: offset.add(Shape::field_offsets(fields)[position]),
                        shape: inner.clone(),
                    })
                }
                Shape::Vector(base, lanes) | Shape::Packed(base, lanes) => {
                    let picked = swizzle(field, *lanes)?;
                    if let [lane] = picked[..] {
                        return Ok(Term::Place {
                            buffer,
                            offset: offset.add(u64::from(lane) * base.size()),
                            shape: Shape::Scalar(*base),
                        });
                    }
                    Ok(Term::SwizzledPlace {
                        buffer,
                        offset,
                        base: *base,
                        lanes: picked,
                    })
                }
                Shape::Matrix(base, columns, rows) if field == "columns" => {
                    let column = Shape::Vector(*base, *rows);
                    let shape = Shape::Array(Box::new(column), *columns);
                    Ok(Term::Place { buffer, offset, shape })
                }
                _ => Err(format!("'{field}' used on a value without members")),
            },
            Term::Value {
                text,
                shape: Shape::Matrix(base, columns, rows),
                assignable,
            } if field == "columns" => Ok(Term::Value {
                text,
                shape: Shape::Array(Box::new(Shape::Vector(base, rows)), columns),
                assignable,
            }),
            Term::Value {
                text,
                shape,
                assignable,
            } => {
                let (suffix, shape) = match &shape {
                    Shape::Struct(fields) => {
                        let wanted = identifier(field);
                        let (_, inner) = fields
                            .fields
                            .iter()
                            .find(|(name, _)| *name == wanted)
                            .ok_or_else(|| format!("no member '{field}' in {}", fields.name))?;
                        (wanted, inner.clone())
                    }
                    Shape::Vector(base, lanes) | Shape::Packed(base, lanes) => {
                        let picked = swizzle(field, *lanes)?;
                        (field.to_string(), Shape::of(*base, picked.len() as u32))
                    }
                    _ => return Err(format!("'{field}' used on a value without members")),
                };
                Ok(Term::Value {
                    text: format!("{text}.{suffix}"),
                    shape,
                    assignable,
                })
            }
            _ => Err(format!("'{field}' used on a value without members")),
        }
    }

    fn index(&mut self, receiver: Term, index: &str) -> Result<Term, String> {
        match receiver {
            Term::Pointer {
                buffer,
                offset,
                element,
            } => Ok(Term::Place {
                buffer,
                offset: offset.add_scaled(index, element.stride()),
                shape: element,
            }),
            Term::Place { buffer, offset, shape } => {
                let (inner, stride) = element_of(&shape)?;
                Ok(Term::Place {
                    buffer,
                    offset: offset.add_scaled(index, stride),
                    shape: inner,
                })
            }
            Term::LocalPointer {
                array,
                array_element,
                byte_offset,
                view_element,
                assignable,
            } => {
                if view_element.glsl() != array_element.glsl() || view_element.stride() != array_element.stride() {
                    return Err(format!(
                        "indexing a local {} array through a {} pointer is not supported",
                        array_element.glsl(),
                        view_element.glsl()
                    ));
                }
                let stride = array_element.stride();
                let total_bytes = byte_offset.add_scaled(index, stride);
                let element_index = if total_bytes.dynamic.is_none() {
                    (total_bytes.constant / stride).to_string()
                } else {
                    format!("(({}) / {stride})", total_bytes.render())
                };
                Ok(Term::Value {
                    text: format!("{array}[{element_index}]"),
                    shape: array_element,
                    assignable,
                })
            }
            Term::Value {
                text,
                shape,
                assignable,
            } => match element_of(&shape) {
                Ok((inner, _)) => Ok(Term::Value {
                    text: format!("{text}[{index}]"),
                    shape: inner,
                    assignable,
                }),
                // `&values[k]` kept as a pointer: indexing it counts on from that element.
                Err(reason) => match last_element(&text) {
                    Some((array, start)) => Ok(Term::Value {
                        text: format!("{array}[int({start}) + int({index})]"),
                        shape,
                        assignable,
                    }),
                    None => Err(reason),
                },
            },
            _ => Err("this value cannot be indexed".to_string()),
        }
    }

    fn call(&mut self, callee: &str, open: &[String], arguments: &[MslExpression]) -> Result<Term, String> {
        let mut name = callee;
        for prefix in ["metal::", "fast::", "precise::", "simd::"] {
            name = name.strip_prefix(prefix).unwrap_or(name);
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

    /// A constructor call or braced initializer for a shape.
    pub(crate) fn construct(&mut self, shape: &Shape, items: &[MslExpression]) -> Result<String, String> {
        if items.is_empty() {
            return Ok(shape.zero());
        }
        let mut parts = Vec::with_capacity(items.len());
        match shape {
            Shape::Struct(fields) if matches!(items[0], MslExpression::NamedInitializer { .. }) => {
                parts.extend(fields.fields.iter().map(|(_, field)| field.zero()));
                for item in items {
                    let MslExpression::NamedInitializer { field, value } = item else {
                        return Err(format!("{} mixes named and unnamed members", fields.name));
                    };
                    let place = fields.fields.iter().position(|(name, _)| name == field);
                    let place = place.ok_or_else(|| format!("{} has no member {field}", fields.name))?;
                    parts[place] = self.value_as(value, &fields.fields[place].1)?;
                }
            }
            Shape::Struct(fields) => {
                if items.len() != fields.fields.len() {
                    return Err(format!("{} needs every member in its initializer", fields.name));
                }
                for (item, (_, field)) in items.iter().zip(&fields.fields) {
                    parts.push(self.value_as(item, field)?);
                }
            }
            Shape::Array(element, count) => {
                if items.len() > *count as usize {
                    return Err("too many array initializers".to_string());
                }
                for item in items {
                    parts.push(self.value_as(item, element)?);
                }
                parts.resize(*count as usize, element.zero());
            }
            Shape::Matrix(..) if items.len() == 1 => {
                let (text, from) = self.value_of(&items[0])?;
                if let Ok(converted) = convert(text.clone(), &from, shape) {
                    return Ok(converted);
                }
                parts.push(text);
            }
            // GLSL vector and matrix constructors convert their arguments themselves.
            _ => {
                for item in items {
                    parts.push(self.value_of(item)?.0);
                }
            }
        }
        Ok(format!("{}({})", shape.glsl(), parts.join(", ")))
    }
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

/// Splits `values[start]` into the array and the place in it.
fn last_element(text: &str) -> Option<(&str, &str)> {
    let inner = text.strip_suffix(']')?;
    let mut depth = 0;
    let (open, _) = inner.char_indices().rev().find(|(_, letter)| {
        depth += i32::from(*letter == ']') - i32::from(*letter == '[');
        depth < 0
    })?;
    Some((&inner[..open], &inner[open + 1..]))
}

/// The element shape and stride behind `value[index]`.
fn element_of(shape: &Shape) -> Result<(Shape, u64), String> {
    Ok(match shape {
        Shape::Array(element, _) => ((**element).clone(), element.stride()),
        Shape::Vector(base, _) | Shape::Packed(base, _) => (Shape::Scalar(*base), base.size()),
        Shape::Matrix(base, _, rows) => (Shape::Vector(*base, *rows), shape.alignment()),
        _ => return Err("this value cannot be indexed".to_string()),
    })
}

/// The lanes a swizzle such as `xyz` or `rgb` picks.
fn swizzle(field: &str, lanes: u32) -> Result<Vec<u32>, String> {
    let picked: Option<Vec<u32>> = field
        .chars()
        .map(|letter| match letter {
            'x' | 'r' => Some(0),
            'y' | 'g' => Some(1),
            'z' | 'b' => Some(2),
            'w' | 'a' => Some(3),
            _ => None,
        })
        .collect();
    picked
        .filter(|picked| (1..=4).contains(&picked.len()) && picked.iter().all(|&lane| lane < lanes))
        .ok_or_else(|| format!("'{field}' is not a swizzle of a {lanes}-lane vector"))
}
