//! MSL expressions as typed GLSL ES terms.
//!
//! Used by `msl_statements` and `msl_to_glsl`. Spells out MSL's automatic number conversions,
//! turns buffer accesses into byte positions, and maps Metal built-in functions. Uses
//! `msl_scope`, `msl_builtins`, `msl_textures`, `msl_statements`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: `expression` and `value_as`, then private translators for names,
//! members, indices, operators and calls, and the swizzle and matrix helpers.

use super::glsl_shapes::{float_literal, identifier, Scalar, Shape};
use super::msl_builtins::built_in;
use super::msl_scope::{common_base, convert, Term, Translator};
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
                if is_assignment(operator) {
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
            MslExpression::Call { callee, arguments } => self.call(callee, arguments),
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
                let (index, _) = self.value_of(index)?;
                self.index(receiver, &index)
            }
            MslExpression::Cast {
                target_type,
                expression: inner,
            } => {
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

    fn name(&mut self, name: &str) -> Result<Term, String> {
        if let Some(term) = self.lookup(name) {
            return Ok(term);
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
                    let base = *base;
                    let (text, _) = self.read(Term::Place { buffer, offset, shape })?;
                    Ok(Term::value(
                        format!("{text}.{field}"),
                        Shape::of(base, picked.len() as u32),
                    ))
                }
                _ => Err(format!("'{field}' used on a value without members")),
            },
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
            Term::Value {
                text,
                shape,
                assignable,
            } => {
                let (inner, _) = element_of(&shape)?;
                Ok(Term::Value {
                    text: format!("{text}[{index}]"),
                    shape: inner,
                    assignable,
                })
            }
            _ => Err("this value cannot be indexed".to_string()),
        }
    }

    fn unary(&mut self, operator: &str, operand: &MslExpression, is_postfix: bool) -> Result<Term, String> {
        let term = self.expression(operand)?;
        match operator {
            "*" => match term {
                Term::Pointer {
                    buffer,
                    offset,
                    element,
                } => Ok(Term::Place {
                    buffer,
                    offset,
                    shape: element,
                }),
                other => Ok(other),
            },
            // Helpers take `inout` arguments, so an address is just the variable.
            "&" => Ok(term),
            "++" | "--" => {
                let Term::Value {
                    text,
                    shape,
                    assignable: true,
                } = term
                else {
                    return Err(format!("'{operator}' on this value is not supported"));
                };
                let text = if is_postfix {
                    format!("({text}{operator})")
                } else {
                    format!("({operator}{text})")
                };
                Ok(Term::value(text, shape))
            }
            _ => {
                let (text, shape) = self.read(term)?;
                let text = match (operator, shape.lanes()) {
                    ("!", 1) => format!("(!bool({text}))"),
                    ("!", _) => format!("not({text})"),
                    _ => format!("({operator}{text})"),
                };
                let shape = if operator == "!" {
                    Shape::of(Scalar::Bool, shape.lanes())
                } else {
                    shape
                };
                Ok(Term::value(text, shape))
            }
        }
    }

    fn binary(&mut self, operator: &str, left: &MslExpression, right: &MslExpression) -> Result<Term, String> {
        let (left, left_shape) = self.value_of(left)?;
        let (right, right_shape) = self.value_of(right)?;
        let infix = |first: &str, second: &str| format!("({first} {operator} {second})");
        if matches!(operator, "&&" | "||") {
            let shape = Shape::Scalar(Scalar::Bool);
            let text = infix(
                &convert(left, &left_shape, &shape)?,
                &convert(right, &right_shape, &shape)?,
            );
            return Ok(Term::value(text, shape));
        }
        if matches!(left_shape, Shape::Matrix(..)) || matches!(right_shape, Shape::Matrix(..)) {
            return matrix_operation(operator, left, &left_shape, right, &right_shape);
        }
        let (Some(left_base), Some(right_base)) = (left_shape.base(), right_shape.base()) else {
            return Err(format!("'{operator}' needs numbers"));
        };
        if matches!(operator, "<<" | ">>") {
            return Ok(Term::value(infix(&left, &right), left_shape));
        }
        let comparison = matches!(operator, "==" | "!=" | "<" | "<=" | ">" | ">=");
        let base = if left_base == Scalar::Bool && right_base == Scalar::Bool {
            Scalar::Bool
        } else {
            common_base(left_base, right_base)
        };
        if operator == "%" && base.is_float() {
            return Err("'%' needs integers".to_string());
        }
        let lanes = left_shape.lanes().max(right_shape.lanes());
        // Vector comparisons take two vectors of equal size; arithmetic also takes a scalar.
        let width = |shape: &Shape| if comparison { lanes } else { shape.lanes() };
        let left = convert(left, &left_shape, &Shape::of(base, width(&left_shape)))?;
        let right = convert(right, &right_shape, &Shape::of(base, width(&right_shape)))?;
        if !comparison {
            return Ok(Term::value(infix(&left, &right), Shape::of(base, lanes)));
        }
        let shape = Shape::of(Scalar::Bool, lanes);
        if lanes == 1 {
            return Ok(Term::value(infix(&left, &right), shape));
        }
        let function = match operator {
            "==" => "equal",
            "!=" => "notEqual",
            "<" => "lessThan",
            "<=" => "lessThanEqual",
            ">" => "greaterThan",
            _ => "greaterThanEqual",
        };
        Ok(Term::value(format!("{function}({left}, {right})"), shape))
    }

    fn assignment(&mut self, operator: &str, left: &MslExpression, right: &MslExpression) -> Result<Term, String> {
        let target = self.expression(left)?;
        match target {
            Term::Value {
                text,
                shape,
                assignable: true,
            } => {
                let value = self.assigned_value(operator, &shape, right)?;
                Ok(Term::value(format!("{text} {operator} {value}"), shape))
            }
            Term::Place { buffer, offset, shape } => {
                if !self.buffers[buffer].writable {
                    return Err("writing to a read-only buffer".to_string());
                }
                let value = self.assigned_value(operator, &shape, right)?;
                let value = match operator.strip_suffix('=') {
                    Some("") | None => value,
                    Some(operation) => {
                        let (current, _) = self.read(Term::Place {
                            buffer,
                            offset: offset.clone(),
                            shape: shape.clone(),
                        })?;
                        format!("{current} {operation} ({value})")
                    }
                };
                self.touch(buffer, &offset, &shape);
                let name = self.temporary();
                self.pending.push(format!("{} = {value};", shape.declare(&name)));
                let stores = self.buffers[buffer].words.store(&shape, &offset, &name);
                self.pending.extend(stores);
                Ok(Term::value(name, shape))
            }
            _ => Err("this cannot be assigned to".to_string()),
        }
    }

    fn assigned_value(&mut self, operator: &str, target: &Shape, right: &MslExpression) -> Result<String, String> {
        if operator == "=" {
            return self.value_as(right, target);
        }
        let (value, shape) = self.value_of(right)?;
        if matches!(operator, "<<=" | ">>=") || matches!(shape, Shape::Matrix(..)) {
            return Ok(value);
        }
        // A scalar operand stays scalar; it only takes the target's number kind.
        let base = target
            .base()
            .or(match target {
                Shape::Matrix(..) => Some(Scalar::Float),
                _ => None,
            })
            .ok_or_else(|| format!("'{operator}' needs numbers"))?;
        let wanted = Shape::of(base, shape.lanes());
        convert(value, &shape, &wanted)
    }

    fn ternary(
        &mut self,
        condition: &MslExpression,
        when_true: &MslExpression,
        when_false: &MslExpression,
    ) -> Result<Term, String> {
        let condition = self.condition(condition)?;
        let (mut when_true, true_shape) = self.value_of(when_true)?;
        let (mut when_false, false_shape) = self.value_of(when_false)?;
        let mut shape = true_shape.clone();
        if let (Some(left), Some(right)) = (true_shape.base(), false_shape.base()) {
            if true_shape.glsl() != false_shape.glsl() {
                shape = Shape::of(common_base(left, right), true_shape.lanes().max(false_shape.lanes()));
                when_true = convert(when_true, &true_shape, &shape)?;
                when_false = convert(when_false, &false_shape, &shape)?;
            }
        }
        Ok(Term::value(
            format!("(({condition}) ? ({when_true}) : ({when_false}))"),
            shape,
        ))
    }

    fn bitcast(&mut self, target: &MslType, inner: &MslExpression) -> Result<Term, String> {
        let shape = self.resolve(target)?;
        let (text, source) = self.value_of(inner)?;
        let function = match (source.base(), shape.base()) {
            (Some(Scalar::Float), Some(Scalar::Uint)) => "floatBitsToUint",
            (Some(Scalar::Float), Some(Scalar::Int)) => "floatBitsToInt",
            (Some(Scalar::Uint), Some(Scalar::Float)) => "uintBitsToFloat",
            (Some(Scalar::Int), Some(Scalar::Float)) => "intBitsToFloat",
            (Some(Scalar::Int), Some(Scalar::Uint)) | (Some(Scalar::Uint), Some(Scalar::Int)) => "",
            _ => return Err(format!("as_type from {} to {}", source.glsl(), shape.glsl())),
        };
        if source.lanes() != shape.lanes() {
            return Err("as_type that changes the lane count is not supported".to_string());
        }
        let function = if function.is_empty() {
            shape.glsl()
        } else {
            function.to_string()
        };
        Ok(Term::value(format!("{function}({text})"), shape))
    }

    fn call(&mut self, callee: &str, arguments: &[MslExpression]) -> Result<Term, String> {
        let mut name = callee;
        for prefix in ["metal::", "fast::", "precise::", "simd::"] {
            name = name.strip_prefix(prefix).unwrap_or(name);
        }
        if self
            .program
            .functions
            .iter()
            .any(|function| function.stage.is_none() && function.name == name)
        {
            return self.helper_call(name, arguments);
        }
        if let ("is_function_constant_defined", [MslExpression::Ident(wanted)]) = (name, arguments) {
            let mut constants = self.program.constants.iter();
            let given = constants.any(|item| item.constant.name == *wanted && item.given.is_some());
            return Ok(Term::value(given.to_string(), Shape::Scalar(Scalar::Bool)));
        }
        if matches!(name, "threadgroup_barrier" | "simdgroup_barrier") {
            self.pending.push("memoryBarrierShared();".to_string());
            return Ok(Term::Nothing("barrier()".to_string()));
        }
        let declared = MslType {
            name: name.to_string(),
            template_arguments: Vec::new(),
            is_pointer: false,
            is_reference: false,
            array_length: None,
        };
        let is_type = Shape::parse(name).is_some()
            || self.program.type_aliases.contains_key(name)
            || self.program.structs.iter().any(|item| item.name == name);
        if is_type {
            let shape = self.resolve(&declared)?;
            let text = self.construct(&shape, arguments)?;
            return Ok(Term::value(text, shape));
        }
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            values.push(self.value_of(argument)?);
        }
        built_in(name, values)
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

fn is_assignment(operator: &str) -> bool {
    matches!(
        operator,
        "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>="
    )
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

fn matrix_operation(
    operator: &str,
    left: String,
    left_shape: &Shape,
    right: String,
    right_shape: &Shape,
) -> Result<Term, String> {
    let float = Shape::Scalar(Scalar::Float);
    let shape = match (left_shape, right_shape) {
        (Shape::Matrix(element, _, rows), Shape::Matrix(_, columns, _)) if operator == "*" => {
            Shape::Matrix(*element, *columns, *rows)
        }
        (Shape::Matrix(element, _, rows), Shape::Vector(..)) => Shape::Vector(*element, *rows),
        (Shape::Vector(..), Shape::Matrix(element, columns, _)) => Shape::Vector(*element, *columns),
        (Shape::Matrix(..), _) => left_shape.clone(),
        _ => right_shape.clone(),
    };
    let left = match left_shape {
        Shape::Scalar(_) => convert(left, left_shape, &float)?,
        _ => left,
    };
    let right = match right_shape {
        Shape::Scalar(_) => convert(right, right_shape, &float)?,
        _ => right,
    };
    Ok(Term::value(format!("({left} {operator} {right})"), shape))
}
