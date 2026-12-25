//! MSL statements as GLSL ES.
//!
//! Used by `msl_to_glsl.rs` for entry bodies and by `msl_helpers.rs` for function bodies. Uses `msl_scope`,
//! `msl_expressions`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: `ReturnStyle`, `Writer`, statement emission, variable declarations and `return`.

use std::fmt::Write as _;

use super::glsl_shapes::{identifier, Scalar, Shape};
use super::msl_scope::{array_of, Term, Translator};
use super::msl_types::{MslExpression, MslStatement, MslType};
use super::SamplerChoice;

/// What `return` means in the function being written.
pub(crate) enum ReturnStyle {
    /// An entry point: the value fills these outputs, one per struct member (by name) or a single one.
    Entry {
        shape: Option<Shape>,
        targets: Vec<(Option<String>, String)>,
    },
    /// An ordinary function returning this shape, or nothing.
    Helper(Option<Shape>),
}

/// The GLSL being written for one function body.
pub(crate) struct Writer<'r> {
    pub(crate) output: String,
    pub(crate) indent: usize,
    pub(crate) returns: &'r ReturnStyle,
}

impl Writer<'_> {
    fn line(&mut self, text: &str) {
        let _ = writeln!(self.output, "{:width$}{text}", "", width = self.indent * 4);
    }
}

impl Translator<'_> {
    pub(crate) fn statements(&mut self, writer: &mut Writer<'_>, statements: &[MslStatement]) -> Result<(), String> {
        for statement in statements {
            self.statement(writer, statement)?;
        }
        Ok(())
    }

    /// Writes the statements an expression asked for ahead of the line that uses it.
    fn flush(&mut self, writer: &mut Writer<'_>) {
        for line in std::mem::take(&mut self.pending) {
            writer.line(&line);
        }
    }

    /// Writes a braced block in its own name scope.
    fn block(&mut self, writer: &mut Writer<'_>, statement: &MslStatement) -> Result<(), String> {
        self.scopes.push(Default::default());
        writer.indent += 1;
        let result = match statement {
            MslStatement::Block(children) => self.statements(writer, children),
            other => self.statement(writer, other),
        };
        writer.indent -= 1;
        self.scopes.pop();
        result
    }

    /// An expression that must not need statements of its own, as in a loop header.
    fn inline<T>(&mut self, translate: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        let result = translate(self)?;
        if self.pending.is_empty() {
            Ok(result)
        } else {
            Err("buffer writes inside a loop or case header are not supported".to_string())
        }
    }

    /// The text of an expression used for its effect.
    fn effect(&mut self, expression: &MslExpression) -> Result<Option<String>, String> {
        Ok(match self.expression(expression)? {
            Term::Nothing(call) => Some(call),
            // An assignment, increment or call; a buffer write is already in `pending`.
            Term::Value { text, .. } => Some(text).filter(|text| !text.starts_with("metal_value")),
            _ => None,
        })
    }

    fn statement(&mut self, writer: &mut Writer<'_>, statement: &MslStatement) -> Result<(), String> {
        match statement {
            MslStatement::Empty => {}
            MslStatement::Sampler(sampler) => self.declare(
                &sampler.name,
                Term::Sampler(Some(SamplerChoice::Fixed(sampler.settings))),
            ),
            MslStatement::Block(_) => {
                writer.line("{");
                self.block(writer, statement)?;
                writer.line("}");
            }
            MslStatement::VariableDeclaration {
                variable_type,
                declarations,
            } => {
                for declaration in declarations {
                    let line = self.declaration(variable_type, declaration)?;
                    self.flush(writer);
                    writer.line(&format!("{line};"));
                }
            }
            MslStatement::Expression(expression) => {
                let text = self.effect(expression)?;
                self.flush(writer);
                if let Some(text) = text {
                    writer.line(&format!("{text};"));
                }
            }
            MslStatement::Return(value) => self.return_statement(writer, value.as_ref())?,
            MslStatement::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition = self.condition(condition)?;
                self.flush(writer);
                writer.line(&format!("if ({condition}) {{"));
                self.block(writer, then_branch)?;
                if let Some(otherwise) = else_branch {
                    writer.line("} else {");
                    self.block(writer, otherwise)?;
                }
                writer.line("}");
            }
            MslStatement::While { condition, body } => {
                let condition = self.inline(|this| this.condition(condition))?;
                writer.line(&format!("while ({condition}) {{"));
                self.block(writer, body)?;
                writer.line("}");
            }
            MslStatement::DoWhile { body, condition } => {
                writer.line("do {");
                self.block(writer, body)?;
                let condition = self.inline(|this| this.condition(condition))?;
                writer.line(&format!("}} while ({condition});"));
            }
            MslStatement::For {
                initializer,
                condition,
                step,
                body,
            } => {
                self.scopes.push(Default::default());
                let start = match initializer.as_deref() {
                    Some(MslStatement::VariableDeclaration {
                        variable_type,
                        declarations,
                    }) => {
                        let mut parts = Vec::new();
                        for declaration in declarations {
                            parts.push(self.inline(|this| this.declaration(variable_type, declaration))?);
                        }
                        // Later names share the first one's type.
                        for part in parts.iter_mut().skip(1) {
                            *part = part
                                .split_once(' ')
                                .map(|(_, rest)| rest.to_string())
                                .unwrap_or_default();
                        }
                        parts.join(", ")
                    }
                    Some(MslStatement::Expression(expression)) => {
                        self.inline(|this| this.effect(expression))?.unwrap_or_default()
                    }
                    _ => String::new(),
                };
                let condition = match condition {
                    Some(condition) => self.inline(|this| this.condition(condition))?,
                    None => String::new(),
                };
                let step = match step {
                    Some(step) => self.inline(|this| this.effect(step))?.unwrap_or_default(),
                    None => String::new(),
                };
                writer.line(&format!("for ({start}; {condition}; {step}) {{"));
                self.block(writer, body)?;
                writer.line("}");
                self.scopes.pop();
            }
            MslStatement::Switch { expression, cases } => {
                let (value, shape) = self.value_of(expression)?;
                self.flush(writer);
                writer.line(&format!("switch ({value}) {{"));
                self.scopes.push(Default::default());
                for (position, (label, body)) in cases.iter().enumerate() {
                    match label {
                        Some(label) => {
                            let label = self.inline(|this| this.value_as(label, &shape))?;
                            writer.line(&format!("case {label}:"));
                        }
                        None => writer.line("default:"),
                    }
                    writer.indent += 1;
                    self.statements(writer, body)?;
                    // GLSL ES wants a statement after the last label.
                    if body.is_empty() && position + 1 == cases.len() {
                        writer.line("break;");
                    }
                    writer.indent -= 1;
                }
                self.scopes.pop();
                writer.line("}");
            }
            MslStatement::Break => writer.line("break;"),
            MslStatement::Continue => writer.line("continue;"),
            MslStatement::Discard => writer.line("discard;"),
        }
        Ok(())
    }

    /// Declares one local and returns its GLSL declaration without the semicolon.
    pub(crate) fn declaration(
        &mut self,
        variable_type: &MslType,
        (name, array_length, initializer): &(String, Option<String>, Option<MslExpression>),
    ) -> Result<String, String> {
        if self.unaliased(variable_type).is_pointer || self.unaliased(variable_type).is_reference {
            return Err(format!("local pointer or reference '{name}' is not supported"));
        }
        let mut value = None;
        let mut shape = if variable_type.name == "auto" {
            let initializer = initializer
                .as_ref()
                .ok_or_else(|| "'auto' needs an initializer".to_string())?;
            let (text, shape) = self.value_of(initializer)?;
            value = Some(text);
            shape
        } else {
            self.resolve(variable_type)?
        };
        if let Some(length) = array_length {
            let length = self.array_length(length)?;
            shape = array_of(shape, length)?;
        }
        if value.is_none() {
            if let Some(initializer) = initializer {
                value = Some(self.value_as(initializer, &shape)?);
            }
        }
        let glsl_name = identifier(name);
        let declaration = shape.declare(&glsl_name);
        self.declare(name, Term::variable(glsl_name, shape));
        Ok(match value {
            Some(value) => format!("{declaration} = {value}"),
            None => declaration,
        })
    }

    fn return_statement(&mut self, writer: &mut Writer<'_>, value: Option<&MslExpression>) -> Result<(), String> {
        let returns = writer.returns;
        match (returns, value) {
            (ReturnStyle::Helper(Some(shape)), Some(value)) => {
                let text = self.value_as(value, shape)?;
                self.flush(writer);
                writer.line(&format!("return {text};"));
            }
            (
                ReturnStyle::Entry {
                    shape: Some(shape),
                    targets,
                },
                Some(value),
            ) => {
                let text = self.value_as(value, shape)?;
                self.flush(writer);
                let name = self.temporary();
                writer.line("{");
                writer.indent += 1;
                writer.line(&format!("{} = {text};", shape.declare(&name)));
                for (field, target) in targets {
                    let source = match field {
                        Some(field) => format!("{name}.{field}"),
                        None => name.clone(),
                    };
                    let member = match (shape, field) {
                        (Shape::Struct(fields), Some(field)) => fields
                            .fields
                            .iter()
                            .find(|(member, _)| member == field)
                            .map(|(_, inner)| inner),
                        _ => Some(shape),
                    };
                    match target.as_str() {
                        "gl_Position" => {
                            writer.line(&format!("gl_Position = {source};"));
                            // Metal clips depth to 0..1, OpenGL to -1..1.
                            writer.line("gl_Position.z = gl_Position.z * 2.0 - gl_Position.w;");
                        }
                        "gl_PointSize" | "gl_FragDepth" => writer.line(&format!("{target} = float({source});")),
                        _ => {
                            let packed = member.map(Shape::glsl).unwrap_or_default();
                            writer.line(&format!("{target} = {packed}({source});"));
                        }
                    }
                }
                writer.line("return;");
                writer.indent -= 1;
                writer.line("}");
            }
            (_, Some(_)) => return Err("a value returned from a function that returns nothing".to_string()),
            (_, None) => writer.line("return;"),
        }
        Ok(())
    }
}

/// Whether a shape is a boolean, which cannot cross between shader stages.
pub(crate) fn is_boolean(shape: &Shape) -> bool {
    shape.base() == Some(Scalar::Bool)
}
