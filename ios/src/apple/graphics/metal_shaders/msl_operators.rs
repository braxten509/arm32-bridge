//! MSL operators as typed GLSL ES terms: arithmetic, comparisons, assignments, and choices.
//!
//! Used by `msl_expressions.rs`. Uses `msl_scope`, `air_operators`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: one-sided operators, `++` in a buffer, two-sided ones, assignments,
//! `ternary`, `bitcast`, and the product of matrices.

use super::air_operators::{rearranged, unsigned_value};
use super::glsl_shapes::{Scalar, Shape};
use super::msl_expressions::is_default_constructible;
use super::msl_scope::{common_base, convert, Term, Translator};
use super::msl_types::{MslExpression, MslType};

impl Translator<'_> {
    pub(super) fn unary(&mut self, operator: &str, operand: &MslExpression, is_postfix: bool) -> Result<Term, String> {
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
            // Taking the address of a buffer place yields a buffer pointer; locals stay as variables.
            "&" => match term {
                Term::Place { buffer, offset, shape } => Ok(Term::Pointer {
                    buffer,
                    offset,
                    element: shape,
                }),
                other => Ok(other),
            },
            "++" | "--" => {
                if matches!(term, Term::Place { .. } | Term::Pointer { .. }) {
                    return self.step(operator, operand, is_postfix);
                }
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

    /// `++` and `--` on a number in a buffer or a mutable buffer pointer.
    fn step(&mut self, operator: &str, operand: &MslExpression, is_postfix: bool) -> Result<Term, String> {
        if let Term::Pointer { .. } = self.expression(operand)? {
            return self.step_pointer(operator, operand, is_postfix);
        }
        let one = MslExpression::IntLiteral("1".to_string());
        if !is_postfix {
            return self.assignment(&format!("{}=", &operator[..1]), operand, &one);
        }
        let (text, shape) = self.value_of(operand)?;
        let before = self.temporary();
        self.pending.push(format!("{} = {text};", shape.declare(&before)));
        self.assignment(&format!("{}=", &operator[..1]), operand, &one)?;
        Ok(Term::value(before, shape))
    }

    pub(super) fn binary(
        &mut self,
        operator: &str,
        left: &MslExpression,
        right: &MslExpression,
    ) -> Result<Term, String> {
        if matches!(operator, "+" | "-" | "==" | "!=") {
            let left_term = self.expression(left)?;
            let right_term = self.expression(right)?;
            if let Some(pointer) = self.pointer_arithmetic(operator, &left_term, &right_term)? {
                return Ok(pointer);
            }
            let (left, left_shape) = self.read(left_term)?;
            let (right, right_shape) = self.read(right_term)?;
            return self.binary_values(operator, left, left_shape, right, right_shape);
        }
        let (left, left_shape) = self.value_of(left)?;
        let (right, right_shape) = self.value_of(right)?;
        self.binary_values(operator, left, left_shape, right, right_shape)
    }

    fn binary_values(
        &mut self,
        operator: &str,
        left: String,
        left_shape: Shape,
        right: String,
        right_shape: Shape,
    ) -> Result<Term, String> {
        let infix = |first: &str, second: &str| format!("({first} {operator} {second})");
        let lanes = left_shape.lanes().max(right_shape.lanes());
        // GLSL has no `&`, `|` or `^` for yes-or-no values: one has other spellings, several go as numbers.
        let both_boolean = left_shape.base() == Some(Scalar::Bool) && right_shape.base() == Some(Scalar::Bool);
        let bitwise = both_boolean && matches!(operator, "&" | "|" | "^");
        if bitwise && lanes == 1 {
            let spelled = match operator {
                "&" => "&&",
                "|" => "||",
                _ => "^^",
            };
            let text = format!("({left} {spelled} {right})");
            return Ok(Term::value(text, Shape::Scalar(Scalar::Bool)));
        }
        if lanes > 1 && (bitwise || matches!(operator, "&&" | "||")) {
            // Both sides are worked out, and each lane answers for itself.
            let shape = Shape::of(Scalar::Bool, lanes);
            let (left, right) = (
                convert(left, &left_shape, &shape)?,
                convert(right, &right_shape, &shape)?,
            );
            let numbers = Shape::of(Scalar::Uint, lanes).glsl();
            let text = format!(
                "{}({numbers}({left}) {} {numbers}({right}))",
                shape.glsl(),
                &operator[..1]
            );
            return Ok(Term::value(text, shape));
        }
        if matches!(operator, "&&" | "||") {
            let shape = Shape::Scalar(Scalar::Bool);
            let text = infix(
                &convert(left, &left_shape, &shape)?,
                &convert(right, &right_shape, &shape)?,
            );
            return Ok(Term::value(text, shape));
        }
        // GLSL compares whole structs and arrays itself, where a shader brings its own operator for that.
        let whole = matches!(left_shape, Shape::Struct(_) | Shape::Array(..)) && left_shape == right_shape;
        if whole && matches!(operator, "==" | "!=") {
            return Ok(Term::value(infix(&left, &right), Shape::Scalar(Scalar::Bool)));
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
        // Sums of yes-or-no values count them, as whole numbers.
        let counts = matches!(operator, "+" | "-" | "*" | "/" | "%");
        let base = if both_boolean && counts {
            Scalar::Int
        } else if both_boolean {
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

    pub(super) fn assignment(
        &mut self,
        operator: &str,
        left: &MslExpression,
        right: &MslExpression,
    ) -> Result<Term, String> {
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
                if !self.buffers[buffer].is_storage {
                    self.needs_storage.insert(self.buffers[buffer].metal_index);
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
            Term::SwizzledPlace {
                buffer,
                offset,
                base,
                lanes,
            } => {
                if !self.buffers[buffer].writable {
                    return Err("writing to a read-only buffer".to_string());
                }
                if !self.buffers[buffer].is_storage {
                    self.needs_storage.insert(self.buffers[buffer].metal_index);
                }
                let shape = Shape::of(base, lanes.len() as u32);
                let value = self.assigned_value(operator, &shape, right)?;
                let value = match operator.strip_suffix('=') {
                    Some("") | None => value,
                    Some(operation) => {
                        let (current, _) = self.read(Term::SwizzledPlace {
                            buffer,
                            offset: offset.clone(),
                            base,
                            lanes: lanes.clone(),
                        })?;
                        format!("{current} {operation} ({value})")
                    }
                };
                let name = self.temporary();
                self.pending.push(format!("{} = {value};", shape.declare(&name)));
                let scalar = Shape::Scalar(base);
                for (position, lane) in lanes.iter().enumerate() {
                    let lane_offset = offset.add(u64::from(*lane) * base.size());
                    self.touch(buffer, &lane_offset, &scalar);
                    let source = if lanes.len() == 1 {
                        name.clone()
                    } else {
                        format!("({name})[{position}]")
                    };
                    let stores = self.buffers[buffer].words.store(&scalar, &lane_offset, &source);
                    self.pending.extend(stores);
                }
                Ok(Term::value(name, shape))
            }
            Term::UnboundPointer { offset_var, element } if operator == "=" => {
                self.assign_unbound_pointer(left, right, offset_var, element)
            }
            Term::Pointer {
                buffer,
                offset,
                element,
            } => self.assign_pointer(operator, right, buffer, offset, element),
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

    pub(super) fn ternary(
        &mut self,
        condition: &MslExpression,
        when_true: &MslExpression,
        when_false: &MslExpression,
    ) -> Result<Term, String> {
        let condition = self.condition(condition)?;
        let outer_pending = std::mem::take(&mut self.pending);
        let true_default = is_default_constructible(when_true);
        let false_default = is_default_constructible(when_false);
        let (true_term, true_pending, false_term, false_pending) = if true_default && !false_default {
            let false_term = self.expression(when_false);
            let false_pending = std::mem::replace(&mut self.pending, outer_pending);
            let false_term = false_term?;
            let (false_text, shape) = self.read(false_term)?;
            (
                Term::value(shape.zero(), shape.clone()),
                Vec::new(),
                Term::value(false_text, shape),
                false_pending,
            )
        } else if false_default && !true_default {
            let true_term = self.expression(when_true);
            let true_pending = std::mem::replace(&mut self.pending, outer_pending);
            let true_term = true_term?;
            let (true_text, shape) = self.read(true_term)?;
            (
                Term::value(true_text, shape.clone()),
                true_pending,
                Term::value(shape.zero(), shape),
                Vec::new(),
            )
        } else {
            let true_term = self.expression(when_true);
            let true_pending = std::mem::take(&mut self.pending);
            let false_term = self.expression(when_false);
            let false_pending = std::mem::replace(&mut self.pending, outer_pending);
            (true_term?, true_pending, false_term?, false_pending)
        };

        let is_void = matches!(true_term, Term::Nothing(_)) || matches!(false_term, Term::Nothing(_));
        if is_void {
            let mut true_statements = true_pending;
            if let Some(last) = term_as_statement(true_term) {
                true_statements.push(last);
            }
            let mut false_statements = false_pending;
            if let Some(last) = term_as_statement(false_term) {
                false_statements.push(last);
            }
            if !true_statements.is_empty() && !false_statements.is_empty() {
                self.pending.push(format!(
                    "if ({condition}) {{ {} }} else {{ {} }}",
                    true_statements.join(" "),
                    false_statements.join(" ")
                ));
            } else if !true_statements.is_empty() {
                self.pending
                    .push(format!("if ({condition}) {{ {} }}", true_statements.join(" ")));
            } else if !false_statements.is_empty() {
                self.pending
                    .push(format!("if (!({condition})) {{ {} }}", false_statements.join(" ")));
            }
            return Ok(Term::Nothing(String::new()));
        }

        let (mut when_true, true_shape) = self.read(true_term)?;
        let (mut when_false, false_shape) = self.read(false_term)?;
        let mut shape = true_shape.clone();
        if let (Some(left), Some(right)) = (true_shape.base(), false_shape.base()) {
            if true_shape.glsl() != false_shape.glsl() {
                shape = Shape::of(common_base(left, right), true_shape.lanes().max(false_shape.lanes()));
                when_true = convert(when_true, &true_shape, &shape)?;
                when_false = convert(when_false, &false_shape, &shape)?;
            }
        }
        if !true_pending.is_empty() || !false_pending.is_empty() {
            let result = self.temporary();
            self.pending.push(format!("{};", shape.declare(&result)));
            let mut true_body = true_pending;
            true_body.push(format!("{result} = {when_true};"));
            let mut false_body = false_pending;
            false_body.push(format!("{result} = {when_false};"));
            self.pending.push(format!(
                "if ({condition}) {{ {} }} else {{ {} }}",
                true_body.join(" "),
                false_body.join(" ")
            ));
            return Ok(Term::value(result, shape));
        }
        Ok(Term::value(
            format!("(({condition}) ? ({when_true}) : ({when_false}))"),
            shape,
        ))
    }

    pub(super) fn bitcast(&mut self, target: &MslType, inner: &MslExpression) -> Result<Term, String> {
        let shape = self.resolve(target)?;
        let (text, source) = self.value_of(inner)?;
        let (Some(from), Some(to)) = (source.base(), shape.base()) else {
            return Err(format!("as_type from {} to {}", source.glsl(), shape.glsl()));
        };
        if from == Scalar::Bool || to == Scalar::Bool || source.size() != shape.size() {
            return Err(format!("as_type from {} to {}", source.glsl(), shape.glsl()));
        }
        // The shared code holds whole numbers as `int`.
        let held = |shape: &Shape| match shape.base() {
            Some(base) if !base.is_float() => Shape::of(Scalar::Int, shape.lanes()).glsl(),
            _ => shape.glsl(),
        };
        let given = if from.is_float() {
            text
        } else {
            format!("{}({text})", held(&source))
        };
        let text = if source.lanes() == shape.lanes() && from.size() == 4 {
            match (from.is_float(), to.is_float()) {
                (true, false) => format!("floatBitsToInt({given})"),
                (false, true) => format!("intBitsToFloat({given})"),
                _ => given,
            }
        } else {
            rearranged(&source, &shape, &given)
        };
        let text = if to.is_unsigned() {
            unsigned_value(&shape, &text)
        } else {
            text
        };
        Ok(Term::value(text, shape))
    }
}

/// Formats a side-effecting term as a statement inside a lowered conditional branch.
fn term_as_statement(term: Term) -> Option<String> {
    match term {
        Term::Nothing(call) if !call.is_empty() => Some(format!("{call};")),
        Term::Value { text, .. } if !text.is_empty() && !text.starts_with("metal_value") => Some(format!("{text};")),
        _ => None,
    }
}

/// Whether an operator writes to what stands before it.
pub(super) fn is_assignment(operator: &str) -> bool {
    matches!(
        operator,
        "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>="
    )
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
        // Two matrices compare as a whole, to one yes or no.
        _ if matches!(operator, "==" | "!=") => Shape::Scalar(Scalar::Bool),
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
