//! MSL pointer arithmetic, mutable pointer assignment, and mutation scanning.
//!
//! Used by `msl_operators`, `msl_statements`, `msl_to_glsl`, and `msl_helpers` to translate
//! pointer offsets, pointer subtraction/comparison, mutable pointer stepping/assignment, and
//! pre-pass mutation detection for pointer variables.
//!
//! Uses `glsl_memory`, `glsl_shapes`, `msl_operators`, `msl_scope`, and `msl_types`.
//!
//! Main parts, in order: `Translator` pointer arithmetic, stepping, assignment and
//! materialization methods, followed by `collect_mutated_names` and AST mutation scanners.

use std::collections::HashSet;

use super::glsl_memory::Offset;
use super::glsl_shapes::{Scalar, Shape};
use super::msl_operators::is_assignment;
use super::msl_scope::{Term, Translator};
use super::msl_types::{MslExpression, MslStatement};

impl Translator<'_> {
    /// Evaluates `+`, `-`, `==`, and `!=` when at least one operand is a pointer or `nullptr`.
    pub(super) fn pointer_arithmetic(
        &mut self,
        operator: &str,
        left: &Term,
        right: &Term,
    ) -> Result<Option<Term>, String> {
        match (operator, left, right) {
            (
                "-",
                Term::Pointer {
                    buffer: left_buffer,
                    offset: left_offset,
                    element,
                },
                Term::Pointer {
                    buffer: right_buffer,
                    offset: right_offset,
                    ..
                },
            ) => {
                if left_buffer != right_buffer {
                    return Err("subtracting pointers into different buffers is not supported".to_string());
                }
                let stride = element.stride().max(1);
                let diff = format!(
                    "((int({}) - int({})) / {stride})",
                    left_offset.render(),
                    right_offset.render()
                );
                Ok(Some(Term::value(diff, Shape::Scalar(Scalar::Int))))
            }
            (
                "==" | "!=",
                Term::Pointer {
                    buffer: left_buffer,
                    offset: left_offset,
                    ..
                },
                Term::Pointer {
                    buffer: right_buffer,
                    offset: right_offset,
                    ..
                },
            ) => {
                if left_buffer != right_buffer {
                    return Err("comparing pointers into different buffers is not supported".to_string());
                }
                let text = format!(
                    "(int({}) {operator} int({}))",
                    left_offset.render(),
                    right_offset.render()
                );
                Ok(Some(Term::value(text, Shape::Scalar(Scalar::Bool))))
            }
            ("==" | "!=", Term::Pointer { .. } | Term::LocalPointer { .. }, Term::NullPointer)
            | ("==" | "!=", Term::NullPointer, Term::Pointer { .. } | Term::LocalPointer { .. }) => Ok(Some(
                Term::value((operator == "!=").to_string(), Shape::Scalar(Scalar::Bool)),
            )),
            ("==" | "!=", Term::NullPointer, Term::NullPointer) => Ok(Some(Term::value(
                (operator == "==").to_string(),
                Shape::Scalar(Scalar::Bool),
            ))),
            (
                "+" | "-",
                Term::Pointer {
                    buffer,
                    offset,
                    element,
                },
                other,
            ) => {
                let (delta, _) = self.read(other.clone())?;
                let signed_delta = if operator == "-" {
                    format!("(-int({delta}))")
                } else {
                    delta
                };
                Ok(Some(Term::Pointer {
                    buffer: *buffer,
                    offset: offset.add_scaled(&signed_delta, element.stride()),
                    element: element.clone(),
                }))
            }
            (
                "+",
                other,
                Term::Pointer {
                    buffer,
                    offset,
                    element,
                },
            ) => {
                let (delta, _) = self.read(other.clone())?;
                Ok(Some(Term::Pointer {
                    buffer: *buffer,
                    offset: offset.add_scaled(&delta, element.stride()),
                    element: element.clone(),
                }))
            }
            (
                "+" | "-",
                Term::LocalPointer {
                    array,
                    array_element,
                    byte_offset,
                    view_element,
                    assignable,
                },
                other,
            ) => {
                let (delta, _) = self.read(other.clone())?;
                let signed_delta = if operator == "-" {
                    format!("(-int({delta}))")
                } else {
                    delta
                };
                Ok(Some(Term::LocalPointer {
                    array: array.clone(),
                    array_element: array_element.clone(),
                    byte_offset: byte_offset.add_scaled(&signed_delta, view_element.stride()),
                    view_element: view_element.clone(),
                    assignable: *assignable,
                }))
            }
            (
                "+",
                other,
                Term::LocalPointer {
                    array,
                    array_element,
                    byte_offset,
                    view_element,
                    assignable,
                },
            ) => {
                let (delta, _) = self.read(other.clone())?;
                Ok(Some(Term::LocalPointer {
                    array: array.clone(),
                    array_element: array_element.clone(),
                    byte_offset: byte_offset.add_scaled(&delta, view_element.stride()),
                    view_element: view_element.clone(),
                    assignable: *assignable,
                }))
            }
            _ => Ok(None),
        }
    }

    /// Evaluates `++` and `--` on a mutable buffer pointer.
    pub(super) fn step_pointer(
        &mut self,
        operator: &str,
        operand: &MslExpression,
        is_postfix: bool,
    ) -> Result<Term, String> {
        let one = MslExpression::IntLiteral("1".to_string());
        let assign_operator = format!("{}=", &operator[..1]);
        if !is_postfix {
            return self.assignment(&assign_operator, operand, &one);
        }
        let before = self.expression(operand)?;
        let snapshot = if let Term::Pointer {
            buffer,
            offset,
            element,
        } = before
        {
            let saved = self.temporary();
            self.pending.push(format!("int {saved} = int({});", offset.render()));
            Term::Pointer {
                buffer,
                offset: Offset {
                    constant: 0,
                    dynamic: Some(saved),
                    strides: offset.strides,
                },
                element,
            }
        } else {
            before
        };
        self.assignment(&assign_operator, operand, &one)?;
        Ok(snapshot)
    }

    /// Binds a previously uninitialized pointer variable on its first assignment.
    pub(super) fn assign_unbound_pointer(
        &mut self,
        left: &MslExpression,
        right: &MslExpression,
        offset_var: String,
        element: Shape,
    ) -> Result<Term, String> {
        let MslExpression::Ident(variable_name) = left else {
            return Err("this cannot be assigned to".to_string());
        };
        let Term::Pointer { buffer, offset, .. } = self.expression(right)? else {
            return Err("pointer assignment requires a buffer pointer".to_string());
        };
        self.pending.push(format!("{offset_var} = int({});", offset.render()));
        let bound = Term::Pointer {
            buffer,
            offset: Offset {
                constant: 0,
                dynamic: Some(offset_var),
                strides: offset.strides,
            },
            element,
        };
        self.update_declared(variable_name, bound.clone());
        Ok(bound)
    }

    /// Applies `=`, `+=`, or `-=` to a mutable buffer pointer backed by a dynamic offset variable.
    pub(super) fn assign_pointer(
        &mut self,
        operator: &str,
        right: &MslExpression,
        buffer: usize,
        offset: Offset,
        element: Shape,
    ) -> Result<Term, String> {
        let Some(offset_var) = offset.dynamic.clone().filter(|_| offset.constant == 0) else {
            return Err("this cannot be assigned to".to_string());
        };
        match operator {
            "=" => {
                let Term::Pointer {
                    buffer: rhs_buffer,
                    offset: rhs_offset,
                    ..
                } = self.expression(right)?
                else {
                    return Err("pointer assignment requires a buffer pointer".to_string());
                };
                if rhs_buffer != buffer {
                    return Err("reassigning a pointer to a different buffer is not supported".to_string());
                }
                self.pending
                    .push(format!("{offset_var} = int({});", rhs_offset.render()));
            }
            "+=" | "-=" => {
                let (delta, _) = self.value_of(right)?;
                let stride = element.stride();
                self.pending
                    .push(format!("{offset_var} {operator} (int({delta}) * {stride});"));
            }
            _ => return Err("this cannot be assigned to".to_string()),
        }
        Ok(Term::Pointer {
            buffer,
            offset,
            element,
        })
    }

    /// Turns a `Term::Pointer` into one backed by a mutable GLSL `int` byte-offset variable.
    pub(crate) fn materialize_pointer(&mut self, term: Term) -> Term {
        match term {
            Term::Pointer {
                buffer,
                offset,
                element,
            } => {
                let offset_var = self.temporary();
                self.pending
                    .push(format!("int {offset_var} = int({});", offset.render()));
                Term::Pointer {
                    buffer,
                    offset: Offset {
                        constant: 0,
                        dynamic: Some(offset_var),
                        strides: offset.strides,
                    },
                    element,
                }
            }
            other => other,
        }
    }
}

/// Collects every variable name that is assigned to or stepped (`++`/`--`) inside `statements`.
pub(crate) fn collect_mutated_names(statements: &[MslStatement]) -> HashSet<String> {
    let mut names = HashSet::new();
    for statement in statements {
        scan_statement_mutations(statement, &mut names);
    }
    names
}

fn scan_statement_mutations(statement: &MslStatement, names: &mut HashSet<String>) {
    match statement {
        MslStatement::Block(children) => {
            for child in children {
                scan_statement_mutations(child, names);
            }
        }
        MslStatement::VariableDeclaration { declarations, .. } | MslStatement::Shared { declarations, .. } => {
            for item in declarations {
                if let Some(initializer) = &item.initializer {
                    scan_expression_mutations(initializer, names);
                }
            }
        }
        MslStatement::Expression(expression) | MslStatement::Return(Some(expression)) => {
            scan_expression_mutations(expression, names);
        }
        MslStatement::If {
            condition,
            then_branch,
            else_branch,
        } => {
            scan_expression_mutations(condition, names);
            scan_statement_mutations(then_branch, names);
            if let Some(otherwise) = else_branch {
                scan_statement_mutations(otherwise, names);
            }
        }
        MslStatement::While { condition, body } | MslStatement::DoWhile { body, condition } => {
            scan_expression_mutations(condition, names);
            scan_statement_mutations(body, names);
        }
        MslStatement::For {
            initializer,
            condition,
            step,
            body,
        } => {
            if let Some(init) = initializer {
                scan_statement_mutations(init, names);
            }
            if let Some(cond) = condition {
                scan_expression_mutations(cond, names);
            }
            if let Some(step) = step {
                scan_expression_mutations(step, names);
            }
            scan_statement_mutations(body, names);
        }
        MslStatement::Switch { expression, cases } => {
            scan_expression_mutations(expression, names);
            for (_, body) in cases {
                for child in body {
                    scan_statement_mutations(child, names);
                }
            }
        }
        _ => {}
    }
}

fn scan_expression_mutations(expression: &MslExpression, names: &mut HashSet<String>) {
    match expression {
        MslExpression::Unary { operator, operand, .. } => {
            if matches!(operator.as_str(), "++" | "--") {
                if let MslExpression::Ident(name) = operand.as_ref() {
                    names.insert(name.clone());
                }
            }
            scan_expression_mutations(operand, names);
        }
        MslExpression::Binary { operator, left, right } => {
            if is_assignment(operator) {
                if let MslExpression::Ident(name) = left.as_ref() {
                    names.insert(name.clone());
                }
            }
            scan_expression_mutations(left, names);
            scan_expression_mutations(right, names);
        }
        MslExpression::Ternary {
            condition,
            then_expression,
            else_expression,
        } => {
            scan_expression_mutations(condition, names);
            scan_expression_mutations(then_expression, names);
            scan_expression_mutations(else_expression, names);
        }
        MslExpression::Call { arguments, .. } => {
            for argument in arguments {
                scan_expression_mutations(argument, names);
            }
        }
        MslExpression::MethodCall {
            receiver, arguments, ..
        } => {
            scan_expression_mutations(receiver, names);
            for argument in arguments {
                scan_expression_mutations(argument, names);
            }
        }
        MslExpression::Member { receiver, .. } => scan_expression_mutations(receiver, names),
        MslExpression::Index { receiver, index } => {
            scan_expression_mutations(receiver, names);
            scan_expression_mutations(index, names);
        }
        MslExpression::Cast { expression, .. } | MslExpression::Bitcast { expression, .. } => {
            scan_expression_mutations(expression, names);
        }
        MslExpression::InitializerList(items) => {
            for item in items {
                scan_expression_mutations(item, names);
            }
        }
        MslExpression::NamedInitializer { value, .. } => scan_expression_mutations(value, names),
        _ => {}
    }
}
