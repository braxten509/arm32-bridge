//! MSL operators as typed GLSL ES terms: arithmetic, comparisons, assignments, and choices.
//!
//! Used by `msl_expressions.rs`. Uses `msl_scope`, `air_operators`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: one-sided operators, `++` in a buffer, two-sided ones, assignments,
//! `ternary`, `bitcast`, and the product of matrices.

use super::air_operators::{rearranged, unsigned_value};
use super::glsl_shapes::{Scalar, Shape};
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
            // Helpers take `inout` arguments, so an address is just the variable.
            "&" => Ok(term),
            "++" | "--" => {
                if matches!(term, Term::Place { .. }) {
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

    /// `++` and `--` on a number in a buffer.
    fn step(&mut self, operator: &str, operand: &MslExpression, is_postfix: bool) -> Result<Term, String> {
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
        let (left, left_shape) = self.value_of(left)?;
        let (right, right_shape) = self.value_of(right)?;
        let infix = |first: &str, second: &str| format!("({first} {operator} {second})");
        let lanes = left_shape.lanes().max(right_shape.lanes());
        if lanes > 1 && matches!(operator, "&&" | "||") {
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

    pub(super) fn ternary(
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
