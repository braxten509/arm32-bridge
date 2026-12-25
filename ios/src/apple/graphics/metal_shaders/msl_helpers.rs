//! Calls of an MSL source's own functions, and their translation.
//!
//! Used by `msl_expressions`. Uses `msl_scope`, `msl_statements`, `msl_types`, `glsl_memory` and `glsl_shapes`.
//!
//! Main parts, in order: `Translator::helper_call`, `Translator::emit_helper`, and `BufferPart`.
//!
//! GLSL ES has no pointers. A function that is handed (part of) a buffer is translated once for each buffer it is
//! handed, and reads that buffer itself: a copy of a large struct for every call makes shaders huge.

use std::fmt::Write as _;

use super::glsl_memory::Offset;
use super::glsl_shapes::{identifier, Shape, TextureShape};
use super::msl_scope::{convert, BufferKey, Term, Translator};
use super::msl_statements::{ReturnStyle, Writer};
use super::msl_types::{AddressSpace, MslExpression, MslParameter};

impl Translator<'_> {
    /// Calls a function of the source, translating it first if this is its first use.
    pub(crate) fn helper_call(&mut self, name: &str, arguments: &[MslExpression]) -> Result<Term, String> {
        let program = self.program;
        let mut candidates = program.functions.iter().enumerate().filter(|(_, function)| {
            function.stage.is_none() && function.name == name && function.parameters.len() == arguments.len()
        });
        let (mut chosen, mut function) = candidates
            .next()
            .ok_or_else(|| format!("no function '{name}' takes {} arguments", arguments.len()))?;
        let overloads: Vec<_> = candidates.collect();
        if !overloads.is_empty() {
            // Pick the overload whose value parameters have the argument shapes.
            let mut shapes = Vec::new();
            for argument in arguments {
                let term = self.expression(argument)?;
                shapes.push(match term {
                    Term::Place { shape, .. } | Term::Pointer { element: shape, .. } => Some(shape.glsl()),
                    other => self.read(other).ok().map(|(_, shape)| shape.glsl()),
                });
            }
            for (index, candidate) in std::iter::once((chosen, function)).chain(overloads) {
                let mut exact = true;
                for (parameter, shape) in candidate.parameters.iter().zip(&shapes) {
                    let declared = self.resolve(&parameter.parameter_type).ok().map(|item| item.glsl());
                    exact &= declared == *shape;
                }
                if exact {
                    (chosen, function) = (index, candidate);
                    break;
                }
            }
        }

        // The function looks at the textures it is given with the sampler it is given.
        let handed_sampler = arguments.iter().find_map(|argument| self.sampler_named(argument));
        let mut passed = Vec::new();
        let mut handed = vec![None; arguments.len()];
        for (position, (argument, parameter)) in arguments.iter().zip(&function.parameters).enumerate() {
            let declared = self.unaliased(&parameter.parameter_type);
            if declared.name.ends_with("sampler") {
                continue;
            }
            if TextureShape::parse(&declared.name, &declared.template_arguments).is_some() {
                let Term::Texture { name, .. } = self.expression(argument)? else {
                    return Err(format!("'{}' needs a texture", parameter.name));
                };
                self.note_sampler(&name, handed_sampler);
                passed.push(name);
                continue;
            }
            let shape = self.resolve(&parameter.parameter_type)?;
            if is_output(parameter) {
                let Term::Value {
                    text,
                    shape: given,
                    assignable: true,
                } = self.expression(argument)?
                else {
                    return Err(format!("'{}' needs a local variable", parameter.name));
                };
                if given.glsl() != shape.glsl() {
                    return Err(format!("'{}' needs a variable of its own type", parameter.name));
                }
                passed.push(text);
                continue;
            }
            if matches!(argument, MslExpression::InitializerList(_)) {
                passed.push(self.value_as(argument, &shape)?);
                continue;
            }
            let term = self.expression(argument)?;
            if let Some(part) = part_of_buffer(parameter, declared.is_pointer, &term, &shape) {
                passed.extend(part.offset.dynamic.as_ref().map(|start| format!("int({start})")));
                handed[position] = Some(part);
            } else {
                let (text, given) = self.read(term)?;
                passed.push(convert(text, &given, &shape)?);
            }
        }

        let (called, returns) = self.emit_helper(chosen, &handed)?;
        let call = format!("{called}({})", passed.join(", "));
        Ok(match returns {
            Some(shape) => Term::value(call, shape),
            None => Term::Nothing(call),
        })
    }

    /// Translates function `index` after everything it calls, once for each part of a buffer it is `handed`.
    ///
    /// Returns its GLSL name and the shape of its result.
    fn emit_helper(&mut self, index: usize, handed: &[Option<BufferPart>]) -> Result<(String, Option<Shape>), String> {
        let program = self.program;
        let function = &program.functions[index];
        let returns = if function.return_type.name == "void" {
            None
        } else {
            Some(self.resolve(&function.return_type)?)
        };
        let read_from = handed.iter().map(|part| part.as_ref().map(BufferPart::key)).collect();
        let key = (index, read_from);
        if let Some(name) = self.emitted_helpers.get(&key) {
            return Ok((name.clone(), returns));
        }
        if !self.helpers_in_progress.insert(index) {
            return Err(format!("'{}' calls itself", function.name));
        }
        if self.helpers_in_progress.len() > MAX_CALL_DEPTH {
            return Err("functions call each other too deeply".to_string());
        }

        // The body sees only the program's constants and its own parameters.
        let outer = self.scopes.split_off(1);
        let pending = std::mem::take(&mut self.pending);
        self.scopes.push(Default::default());
        let mut signature = Vec::new();
        for (parameter, part) in function.parameters.iter().zip(handed) {
            let declared = self.unaliased(&parameter.parameter_type);
            let glsl_name = identifier(&parameter.name);
            if declared.name.ends_with("sampler") {
                self.declare(&parameter.name, Term::Sampler(None));
            } else if let Some(texture) = TextureShape::parse(&declared.name, &declared.template_arguments) {
                signature.push(texture.parameter(&glsl_name));
                self.declare(
                    &parameter.name,
                    Term::Texture {
                        name: glsl_name,
                        texture,
                    },
                );
            } else if let Some(part) = part {
                let mut offset = part.offset.clone();
                if offset.dynamic.is_some() {
                    let start = format!("{glsl_name}_start");
                    signature.push(format!("int {start}"));
                    offset.dynamic = Some(start);
                }
                let (buffer, shape) = (part.buffer, part.shape.clone());
                let term = if part.is_pointer {
                    Term::Pointer {
                        buffer,
                        offset,
                        element: shape,
                    }
                } else {
                    Term::Place { buffer, offset, shape }
                };
                self.declare(&parameter.name, term);
            } else {
                if parameter.parameter_type.is_pointer && parameter.address_space != AddressSpace::Thread {
                    return Err(format!("'{}' takes a buffer pointer", function.name));
                }
                let shape = self.resolve(&parameter.parameter_type)?;
                let direction = if is_output(parameter) { "inout " } else { "" };
                signature.push(format!("{direction}{}", shape.declare(&glsl_name)));
                self.declare(&parameter.name, Term::variable(glsl_name, shape));
            }
        }
        let style = ReturnStyle::Helper(returns.clone());
        let mut writer = Writer {
            output: String::new(),
            indent: 1,
            returns: &style,
        };
        self.statements(&mut writer, &function.body)?;
        self.scopes.truncate(1);
        self.scopes.extend(outer);
        self.pending = pending;

        let result = returns.as_ref().map(Shape::glsl).unwrap_or_else(|| "void".to_string());
        let mut name = identifier(&function.name);
        if handed.iter().any(Option::is_some) {
            name = format!("{name}_of{}", self.emitted_helpers.len());
        }
        let _ = writeln!(
            self.helpers,
            "{result} {name}({}) {{\n{}}}\n",
            signature.join(", "),
            writer.output
        );
        self.helpers_in_progress.remove(&index);
        self.emitted_helpers.insert(key, name.clone());
        Ok((name, returns))
    }
}

/// Most helper functions that may be nested in one another.
const MAX_CALL_DEPTH: usize = 32;

/// The part of a buffer that a function is given to look at in place, where a copy could be a whole array.
#[derive(Clone)]
struct BufferPart {
    buffer: usize,
    offset: Offset,
    shape: Shape,
    /// Whether the function sees it as the first of many.
    is_pointer: bool,
}

impl BufferPart {
    /// What tells one translation of a function from another: a start known only at run time is passed to it.
    fn key(&self) -> BufferKey {
        (self.buffer, self.offset.constant, self.offset.dynamic.is_some())
    }
}

/// The part of a buffer `given` names, when `parameter` refers to buffer memory and wants that `shape`.
fn part_of_buffer(parameter: &MslParameter, is_pointer: bool, given: &Term, shape: &Shape) -> Option<BufferPart> {
    let declared = &parameter.parameter_type;
    let in_buffer = matches!(parameter.address_space, AddressSpace::Constant | AddressSpace::Device);
    if !in_buffer || !(is_pointer || declared.is_reference || declared.is_pointer) {
        return None;
    }
    let (buffer, offset, found) = match given {
        // An array stands for its first element where a pointer is wanted.
        Term::Place {
            buffer,
            offset,
            shape: Shape::Array(element, _),
        } if is_pointer => (*buffer, offset, &**element),
        Term::Place { buffer, offset, shape } => (*buffer, offset, shape),
        Term::Pointer {
            buffer,
            offset,
            element,
        } if is_pointer => (*buffer, offset, element),
        _ => return None,
    };
    (found.glsl() == shape.glsl()).then(|| BufferPart {
        buffer,
        offset: offset.clone(),
        shape: found.clone(),
        is_pointer,
    })
}

/// Whether a parameter lets the function write back to the caller.
fn is_output(parameter: &MslParameter) -> bool {
    let declared = &parameter.parameter_type;
    (declared.is_reference || declared.is_pointer)
        && !parameter.is_const
        && matches!(parameter.address_space, AddressSpace::Thread | AddressSpace::None)
}
