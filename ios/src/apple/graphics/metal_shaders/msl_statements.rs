//! MSL statements as GLSL ES.
//!
//! Used by `msl_to_glsl.rs` for entry bodies and by `msl_helpers.rs` for function bodies. Uses `msl_scope`,
//! `msl_expressions`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: `ReturnStyle`, `Writer`, statement emission, variable declarations and `return`.

use std::cell::RefCell;

use std::fmt::Write as _;

use super::glsl_memory::Offset;
use super::glsl_shapes::{identifier, Scalar, Shape, TextureShape};
use super::msl_scope::{convert, Term, Translator};
use super::msl_types::{MslExpression, MslStatement, MslType, MslVariable};
use super::{SamplerChoice, TARGET_LAYER, TARGET_VIEWPORT};

/// What `return` means in the function being written.
pub(crate) enum ReturnStyle {
    /// An entry point: the value fills these outputs, one per struct member (by name) or a single one.
    Entry {
        shape: Option<Shape>,
        targets: Vec<(Option<String>, String)>,
    },
    /// An ordinary function returning this shape, or nothing.
    Helper(Option<Shape>),
    /// A function declared `auto`: the first value it returns says what shape it has.
    Inferred(RefCell<Option<Shape>>),
}

/// The GLSL being written for one function body.
pub(crate) struct Writer<'r> {
    pub(crate) output: String,
    pub(crate) indent: usize,
    pub(crate) returns: &'r ReturnStyle,
}

/// What a loop's header asks, or the statements that ask it inside the loop.
#[derive(Default)]
struct LoopCondition {
    text: String,
    check: String,
}

impl LoopCondition {
    fn header(&self) -> &str {
        if self.text.is_empty() {
            "true"
        } else {
            &self.text
        }
    }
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

    /// A loop's condition; one that needs statements of its own is checked inside the loop.
    fn loop_condition(&mut self, indent: usize, condition: &MslExpression) -> Result<LoopCondition, String> {
        let outer = std::mem::take(&mut self.pending);
        let text = self.condition(condition);
        let before = std::mem::replace(&mut self.pending, outer);
        let text = text?;
        if before.is_empty() {
            return Ok(LoopCondition {
                text,
                check: String::new(),
            });
        }
        let mut check = String::new();
        for line in before.iter().chain([&format!("if (!({text})) break;")]) {
            let _ = writeln!(check, "{:width$}{line}", "", width = (indent + 1) * 4);
        }
        Ok(LoopCondition {
            text: String::new(),
            check,
        })
    }

    /// The text of an expression used for its effect.
    pub(crate) fn effect(&mut self, expression: &MslExpression) -> Result<Option<String>, String> {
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
                    if let Some(line) = line {
                        writer.line(&format!("{line};"));
                    }
                }
            }
            MslStatement::Shared {
                variable_type,
                declarations,
            } => {
                for declaration in declarations {
                    self.share(variable_type, declaration)?;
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
                let condition = self.loop_condition(writer.indent, condition)?;
                writer.line(&format!("while ({}) {{", condition.header()));
                writer.output.push_str(&condition.check);
                self.block(writer, body)?;
                writer.line("}");
            }
            MslStatement::DoWhile { body, condition } => {
                writer.line("do {");
                self.block(writer, body)?;
                let condition = self.loop_condition(writer.indent, condition)?;
                if !condition.check.is_empty() && goes_on_early(body) {
                    return Err("a loop that goes on early to a check with writes is not supported".to_string());
                }
                writer.output.push_str(&condition.check);
                writer.line(&format!("}} while ({});", condition.header()));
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
                            parts.extend(self.inline(|this| this.declaration(variable_type, declaration))?);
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
                    Some(condition) => self.loop_condition(writer.indent, condition)?,
                    None => LoopCondition::default(),
                };
                let step = match step {
                    Some(step) => self.inline(|this| this.effect(step))?.unwrap_or_default(),
                    None => String::new(),
                };
                writer.line(&format!("for ({start}; {}; {step}) {{", condition.text));
                writer.output.push_str(&condition.check);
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
    ///
    /// `None` for a reference or pointer: from here on, its name stands for what it points at.
    pub(crate) fn declaration(
        &mut self,
        variable_type: &MslType,
        variable: &MslVariable,
    ) -> Result<Option<String>, String> {
        let (name, initializer) = (&variable.name, variable.initializer.as_ref());
        let plain = self.unaliased(variable_type).clone();
        if !variable.dimensions.is_empty() {
            if let Some(MslExpression::InitializerList(items)) = initializer {
                if plain.is_pointer || variable_type.is_pointer {
                    let mut element_type = variable_type.clone();
                    element_type.is_pointer = false;
                    element_type.is_reference = false;
                    let element = self.pointed_at(&element_type)?;
                    let mut buffers = Vec::with_capacity(items.len());
                    for item in items {
                        match self.expression(item)? {
                            Term::Pointer { buffer, offset, .. } | Term::Place { buffer, offset, .. }
                                if offset.constant == 0 && offset.dynamic.is_none() =>
                            {
                                buffers.push(buffer);
                            }
                            _ => return Err(format!("pointer list '{name}' needs plain buffer pointers")),
                        }
                    }
                    let count = buffers.len();
                    self.declare(
                        name,
                        Term::BufferPointerList {
                            buffers,
                            dimensions: vec![count],
                            element,
                        },
                    );
                    return Ok(None);
                }
                if plain.name.trim_start_matches("metal::") == "sampler" {
                    let mut samplers = Vec::with_capacity(items.len());
                    for item in items {
                        match self.expression(item)? {
                            Term::Sampler(choice) => samplers.push(choice),
                            _ => return Err(format!("sampler list '{name}' needs samplers")),
                        }
                    }
                    let count = samplers.len();
                    self.declare(
                        name,
                        Term::SamplerList {
                            samplers,
                            dimensions: vec![count],
                        },
                    );
                    return Ok(None);
                }
                if TextureShape::parse(&plain.name, &plain.template_arguments).is_some() {
                    let mut names = Vec::with_capacity(items.len());
                    let mut texture = None;
                    for item in items {
                        match self.expression(item)? {
                            Term::Texture {
                                name: uniform,
                                texture: shape,
                            } => {
                                texture.get_or_insert(shape);
                                names.push(uniform);
                            }
                            _ => return Err(format!("texture list '{name}' needs textures")),
                        }
                    }
                    if let Some(texture) = texture {
                        let count = names.len();
                        self.declare(
                            name,
                            Term::TextureList {
                                names,
                                dimensions: vec![count],
                                texture,
                            },
                        );
                        return Ok(None);
                    }
                }
            }
        }
        if plain.is_pointer
            || variable_type.is_pointer
            || plain.is_reference
            || variable_type.is_reference
            || variable.is_reference
        {
            let Some(initializer) = initializer else {
                if plain.is_pointer || variable_type.is_pointer {
                    let element = self.pointed_at(variable_type)?;
                    let offset_var = self.temporary();
                    self.declare(
                        name,
                        Term::UnboundPointer {
                            offset_var: offset_var.clone(),
                            element,
                        },
                    );
                    return Ok(Some(format!("int {offset_var} = 0")));
                }
                return Err(format!("pointer '{name}' without a value is not supported"));
            };
            let term = self.expression(initializer)?;
            let term = if self.mutated_names.contains(name) {
                self.materialize_pointer(term)
            } else {
                self.held_still(term)?
            };
            self.declare(name, term);
            return Ok(None);
        }
        let mut value = None;
        let mut shape = if variable_type.name == "auto" {
            let initializer = initializer.ok_or_else(|| "'auto' needs an initializer".to_string())?;
            let term = self.expression(initializer)?;
            if matches!(term, Term::Pointer { .. } | Term::Texture { .. } | Term::Sampler(_)) {
                self.declare(name, term);
                return Ok(None);
            }
            let (text, shape) = self.read(term)?;
            value = Some(text);
            shape
        } else {
            self.resolve(variable_type)?
        };
        shape = self.arrays_of(shape, &variable.dimensions)?;
        if value.is_none() {
            if let Some(initializer) = initializer {
                value = Some(self.value_as(initializer, &shape)?);
            }
        }
        let glsl_name = identifier(name);
        let declaration = shape.declare(&glsl_name);
        self.declare(name, Term::variable(glsl_name, shape));
        Ok(Some(match value {
            Some(value) => format!("{declaration} = {value}"),
            None => declaration,
        }))
    }

    /// A place that a name will stand for, with its run-time part worked out once and for all.
    fn held_still(&mut self, term: Term) -> Result<Term, String> {
        let still = |mut offset: Offset, this: &mut Self| {
            if let Some(dynamic) = offset.dynamic.take() {
                let start = this.temporary();
                this.pending.push(format!("int {start} = {dynamic};"));
                offset.dynamic = Some(start);
            }
            offset
        };
        Ok(match term {
            Term::Place { buffer, offset, shape } => Term::Place {
                buffer,
                offset: still(offset, self),
                shape,
            },
            Term::Pointer {
                buffer,
                offset,
                element,
            } => Term::Pointer {
                buffer,
                offset: still(offset, self),
                element,
            },
            Term::LocalPointer {
                array,
                array_element,
                byte_offset,
                view_element,
                assignable,
            } => Term::LocalPointer {
                array,
                array_element,
                byte_offset: still(byte_offset, self),
                view_element,
                assignable,
            },
            // The place in a local array may be written with a variable that changes later.
            Term::Value {
                text,
                assignable: true,
                shape,
            } if !has_changing_index(&text) => Term::variable(text, shape),
            Term::Value { assignable: true, .. } => {
                return Err("a reference to a changing place in a local array is not supported".to_string())
            }
            other => other,
        })
    }

    /// Declares memory that the threads of a group share.
    fn share(&mut self, variable_type: &MslType, variable: &MslVariable) -> Result<(), String> {
        let shape = self.resolve(variable_type)?;
        let shape = self.arrays_of(shape, &variable.dimensions)?;
        let name = format!("{}_shared{}", identifier(&variable.name), self.temporaries);
        self.temporaries += 1;
        let _ = writeln!(self.shared, "shared {};", shape.declare(&name));
        self.declare(&variable.name, Term::variable(name, shape));
        Ok(())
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
                let mut chosen_layer = None;
                let mut chosen_viewport = None;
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
                        "metal_chosen_layer" => chosen_layer = Some(source),
                        "metal_chosen_viewport" => chosen_viewport = Some(source),
                        "gl_PointSize" | "gl_FragDepth" => writer.line(&format!("{target} = float({source});")),
                        "gl_ClipDistance" => {
                            let count = match member {
                                Some(Shape::Array(_, count)) => (0..*count).map(|place| format!("[{place}]")).collect(),
                                _ => vec![String::new()],
                            };
                            for (place, part) in count.iter().enumerate() {
                                writer.line(&format!("{target}[{place}] = float({source}{part});"));
                            }
                        }
                        "gl_SampleMask[0]" => writer.line(&format!("{target} = int({source});")),
                        _ => {
                            let packed = member.map(Shape::glsl).unwrap_or_default();
                            writer.line(&format!("{target} = {packed}({source});"));
                        }
                    }
                }
                if let Some(layer_source) = chosen_layer {
                    writer.line(&format!(
                        "if (int({layer_source}) != {TARGET_LAYER}) {{ gl_Position = vec4(2.0, 2.0, 2.0, 1.0); }}"
                    ));
                }
                if let Some(viewport_source) = chosen_viewport {
                    writer.line(&format!(
                        "if (int({viewport_source}) != {TARGET_VIEWPORT}) {{ gl_Position = vec4(2.0, 2.0, 2.0, 1.0); }}"
                    ));
                }
                writer.line("return;");
                writer.indent -= 1;
                writer.line("}");
            }
            (ReturnStyle::Inferred(found), Some(value)) => {
                let term = self.expression(value)?;
                if let Term::Nothing(call) = term {
                    self.flush(writer);
                    writer.line(&format!("{call};"));
                    writer.line("return;");
                } else {
                    let (text, given) = self.read(term)?;
                    let shape = found.borrow_mut().get_or_insert(given.clone()).clone();
                    let text = convert(text, &given, &shape)?;
                    self.flush(writer);
                    writer.line(&format!("return {text};"));
                }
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

/// Whether a place's text holds an index that is no plain number.
fn has_changing_index(text: &str) -> bool {
    text.split('[').skip(1).any(|part| {
        let index = part.split(']').next().unwrap_or_default();
        !index
            .trim_end_matches('u')
            .bytes()
            .all(|letter| letter.is_ascii_digit())
    })
}

/// Whether a loop's body has a `continue` of its own, which would skip a check at its end.
fn goes_on_early(body: &MslStatement) -> bool {
    match body {
        MslStatement::Continue => true,
        MslStatement::Block(children) => children.iter().any(goes_on_early),
        MslStatement::If {
            then_branch,
            else_branch,
            ..
        } => goes_on_early(then_branch) || else_branch.as_deref().is_some_and(goes_on_early),
        MslStatement::Switch { cases, .. } => cases.iter().any(|(_, body)| body.iter().any(goes_on_early)),
        _ => false,
    }
}
