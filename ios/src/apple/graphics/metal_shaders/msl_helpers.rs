//! Calls of an MSL source's own functions, and their translation.
//!
//! Used by `msl_expressions`. Uses `msl_scope`, `msl_statements`, `msl_types`, `glsl_memory` and `glsl_shapes`.
//!
//! Main parts, in order: `Translator::helper_call`, `Translator::emit_helper`, and `BufferPart`.
//!
//! GLSL ES has no pointers. A function that is handed (part of) a buffer is translated once for each buffer it is
//! handed, and reads that buffer itself: a copy of a large struct for every call makes shaders huge. The same goes
//! for textures and samplers, as OpenGL keeps a sampler with its texture.

use std::fmt::Write as _;

use super::glsl_memory::Offset;
use super::glsl_shapes::{identifier, Shape, TextureShape};
use super::glsl_textures::{compared_name, read_name};
use super::msl_scope::{bounds_text, convert, BufferKey, EmittedHelper, HandedKey, Term, Translator};
use super::msl_statements::{ReturnStyle, Writer};
use super::msl_templates::{fill_in, type_from_text, Bound, Bounds};
use super::msl_types::{AddressSpace, MslExpression, MslFunction, MslParameter};
use super::SamplerChoice;

impl Translator<'_> {
    /// Calls a function of the source, translating it first if this is its first use.
    ///
    /// `open` holds template arguments that the call writes out.
    pub(crate) fn helper_call(
        &mut self,
        name: &str,
        open: &[String],
        arguments: &[MslExpression],
    ) -> Result<Term, String> {
        let (chosen, bounds) = self.pick_overload(name, open, arguments)?;
        let function = &self.program.functions[chosen];
        let mut shapes = Vec::with_capacity(arguments.len());
        for parameter in &function.parameters {
            shapes.push(self.with_bounds(bounds.clone(), |this| this.resolve(&parameter.parameter_type)));
        }

        // The function looks at each texture it is given with the sampler that follows it, or the last one.
        let samplers: Vec<(usize, SamplerChoice)> = arguments
            .iter()
            .enumerate()
            .filter_map(|(place, argument)| Some((place, self.sampler_named(argument)?)))
            .collect();
        let mut passed = Vec::new();
        let mut textures = Vec::new();
        let mut handed = vec![Handed::Value; arguments.len()];
        for (position, (argument, parameter)) in arguments.iter().zip(&function.parameters).enumerate() {
            let declared = self.unaliased(&parameter.parameter_type);
            if declared.name.ends_with("sampler") {
                handed[position] = Handed::Sampler(self.sampler_named(argument));
                continue;
            }
            if TextureShape::parse(&declared.name, &declared.template_arguments).is_some() {
                let Term::Texture { name, .. } = self.expression(argument)? else {
                    return Err(format!("'{}' needs a texture", parameter.name));
                };
                let following = samplers.iter().find(|(place, _)| *place > position);
                let chosen = following.or(samplers.last()).map(|(_, sampler)| *sampler);
                self.note_sampler(&name, chosen, false);
                self.note_sampler(&name, chosen, true);
                handed[position] = Handed::Texture(self.texture_source(&name));
                textures.push((position, passed.len(), name.clone()));
                passed.push(name);
                continue;
            }
            let shape = shapes[position].clone()?;
            if let Some((text, given)) = self.local_array(parameter, argument)? {
                passed.push(text);
                handed[position] = Handed::Array(given);
                continue;
            }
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
                handed[position] = Handed::Buffer(part);
            } else {
                let (text, given) = self.read(term)?;
                passed.push(convert(text, &given, &shape)?);
            }
        }

        let (called, returns) = self.with_bounds(bounds, |this| this.emit_helper(chosen, &handed))?;
        let written = self.written_places(chosen, |texture| texture.written);
        let read_too = self.written_places(chosen, |texture| texture.read_write);
        for (position, place, name) in textures {
            let compared = called.compared.contains(&position);
            let mut uniforms = Vec::new();
            if written.contains(&position) {
                // One that is also read is handed over twice.
                uniforms.push(name.clone());
                if read_too.contains(&position) {
                    uniforms.push(read_name(&name));
                }
            } else if !compared || called.plain.contains(&position) {
                uniforms.push(self.note_sampling(&name, false));
            }
            if compared {
                uniforms.push(self.note_sampling(&name, true));
            }
            passed[place] = uniforms.join(", ");
        }
        let call = format!("{}({})", called.name, passed.join(", "));
        Ok(match returns {
            Some(shape) => Term::value(call, shape),
            None => Term::Nothing(call),
        })
    }

    /// The local array an argument hands to a pointer of the thread's own memory, if it is one.
    fn local_array(
        &mut self,
        parameter: &MslParameter,
        argument: &MslExpression,
    ) -> Result<Option<(String, Shape)>, String> {
        let local = matches!(parameter.address_space, AddressSpace::Thread | AddressSpace::None);
        if !(local && parameter.parameter_type.is_pointer) {
            return Ok(None);
        }
        let pending = self.pending.clone();
        Ok(match self.expression(argument)? {
            Term::Value { text, shape, .. } if matches!(shape, Shape::Array(..)) => Some((text, shape)),
            // Only looked at: the call writes down what it does another way.
            _ => {
                self.pending = pending;
                None
            }
        })
    }

    /// The places among a function's parameters that take textures of a kind.
    fn written_places(&mut self, index: usize, wanted: fn(&TextureShape) -> bool) -> Vec<usize> {
        let program = self.program;
        let parameters = program.functions[index].parameters.iter().enumerate();
        let textures = parameters.filter_map(|(position, parameter)| {
            let declared = self.unaliased(&parameter.parameter_type);
            let arguments = self.filled_arguments(&declared.template_arguments);
            TextureShape::parse(&declared.name, &arguments)
                .filter(wanted)
                .map(|_| position)
        });
        textures.collect()
    }

    /// The function `name` a call means, and what the open parts of a template stand for in it.
    fn pick_overload(
        &mut self,
        name: &str,
        open: &[String],
        arguments: &[MslExpression],
    ) -> Result<(usize, Bounds), String> {
        let program = self.program;
        let functions = program.functions.iter().enumerate();
        let mut candidates: Vec<_> = functions
            .filter(|(_, function)| {
                function.stage.is_none() && function.name == name && function.parameters.len() == arguments.len()
            })
            .collect();
        // A function without open parts goes before a template.
        candidates.sort_by_key(|(_, function)| !function.template_parameters.is_empty());
        let (first, function) = *candidates
            .first()
            .ok_or_else(|| format!("no function '{name}' takes {} arguments", arguments.len()))?;
        if candidates.len() == 1 && function.template_parameters.is_empty() {
            return Ok((first, Bounds::new()));
        }
        let mut given = Vec::with_capacity(arguments.len());
        for argument in arguments {
            // Only to look at it: what it does is written down when the call itself is.
            let pending = self.pending.clone();
            let term = self.expression(argument);
            given.push(match term {
                Ok(Term::Texture { texture, .. }) => Some(Given::Texture(texture)),
                Ok(Term::Place { shape, .. } | Term::Pointer { element: shape, .. } | Term::Value { shape, .. }) => {
                    Some(Given::Shape(shape))
                }
                // A list in braces has no shape of its own.
                _ => None,
            });
            self.pending = pending;
        }
        let mut fallback = function.template_parameters.is_empty().then(|| (first, Bounds::new()));
        for (index, candidate) in candidates {
            let Some(bounds) = self.bounds_for(candidate, open, &given) else {
                continue;
            };
            let mut exact = true;
            for (parameter, given) in candidate.parameters.iter().zip(&given) {
                let declared = self.with_bounds(bounds.clone(), |this| this.resolve(&parameter.parameter_type));
                if let (Ok(declared), Some(Given::Shape(shape))) = (declared, given) {
                    exact &= declared.glsl() == decayed(parameter, shape).glsl();
                }
            }
            if exact {
                return Ok((index, bounds));
            }
            fallback.get_or_insert((index, bounds));
        }
        fallback.ok_or_else(|| format!("no template '{name}' fits this call"))
    }

    /// What a function's open parts stand for in a call; `None` when the call does not fit.
    fn bounds_for(&mut self, function: &MslFunction, open: &[String], given: &[Option<Given>]) -> Option<Bounds> {
        let names = &function.template_parameters;
        let mut bounds = Bounds::new();
        for (name, argument) in names.iter().zip(open) {
            let bound = match self.array_length(argument) {
                Ok(number) => Bound::Number(number),
                Err(_) => Bound::Type(self.resolve(&type_from_text(argument)).ok()?),
            };
            bounds.insert(name.clone(), bound);
        }
        for (parameter, given) in function.parameters.iter().zip(given) {
            let declared = &parameter.parameter_type;
            let fits = match given {
                Some(Given::Shape(shape)) => fill_in(declared, decayed(parameter, shape), names, &mut bounds),
                Some(Given::Texture(texture)) => match declared.template_arguments.first() {
                    Some(sample) => {
                        let sample = type_from_text(sample);
                        fill_in(&sample, &Shape::Scalar(texture.sample), names, &mut bounds)
                    }
                    None => names.contains(&declared.name) || TextureShape::parse(&declared.name, &[]).is_some(),
                },
                None => true,
            };
            if !fits {
                return None;
            }
        }
        names.iter().all(|name| bounds.contains_key(name)).then_some(bounds)
    }

    /// Translates function `index` after everything it calls, once for each part of a buffer it is `handed`.
    ///
    /// Returns its GLSL name and the shape of its result.
    fn emit_helper(&mut self, index: usize, handed: &[Handed]) -> Result<(EmittedHelper, Option<Shape>), String> {
        let program = self.program;
        let function = &program.functions[index];
        let returns = if function.return_type.name == "void" {
            None
        } else {
            Some(self.resolve(&function.return_type)?)
        };
        let filled = bounds_text(&self.bounds);
        let key = (index, filled, handed.iter().map(Handed::key).collect());
        if let Some(known) = self.emitted_helpers.get(&key) {
            return Ok((known.clone(), returns));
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
        let sources = std::mem::take(&mut self.texture_sources);
        let compared = std::mem::take(&mut self.compared_parameters);
        let plain = std::mem::take(&mut self.plain_parameters);
        let mut signature = Vec::new();
        let mut textures = Vec::new();
        for (position, (parameter, given)) in function.parameters.iter().zip(handed).enumerate() {
            let declared = self.unaliased(&parameter.parameter_type);
            let glsl_name = identifier(&parameter.name);
            if declared.name.ends_with("sampler") {
                let choice = match given {
                    Handed::Sampler(choice) => *choice,
                    _ => None,
                };
                self.declare(&parameter.name, Term::Sampler(choice));
            } else if let Some(texture) =
                TextureShape::parse(&declared.name, &self.filled_arguments(&declared.template_arguments))
            {
                textures.push((position, signature.len(), glsl_name.clone(), texture.clone()));
                signature.push(String::new());
                if let Handed::Texture(source) = given {
                    self.texture_sources.insert(glsl_name.clone(), source.clone());
                }
                self.declare(
                    &parameter.name,
                    Term::Texture {
                        name: glsl_name,
                        texture,
                    },
                );
            } else if let Handed::Buffer(part) = given {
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
            } else if let Handed::Array(shape) = given {
                // A value the function may change goes in and comes back out.
                let direction = if parameter.is_const { "" } else { "inout " };
                signature.push(format!("{direction}{}", shape.declare(&glsl_name)));
                self.declare(&parameter.name, Term::variable(glsl_name, shape.clone()));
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
        self.texture_sources = sources;
        let compared = std::mem::replace(&mut self.compared_parameters, compared);
        let plain = std::mem::replace(&mut self.plain_parameters, plain);
        // Only now it is known how each texture is looked at; comparing depths takes a type of its own.
        for (_, place, name, texture) in &textures {
            let as_it_is = plain.contains(name) || !compared.contains(name);
            let as_it_is = as_it_is.then(|| texture.parameter(name, false));
            let by_depth = compared
                .contains(name)
                .then(|| texture.parameter(&compared_name(name), true));
            signature[*place] = as_it_is.into_iter().chain(by_depth).collect::<Vec<_>>().join(", ");
        }

        let result = returns.as_ref().map(Shape::glsl).unwrap_or_else(|| "void".to_string());
        let mut name = identifier(&function.name);
        // The same name again, with other textures, samplers or buffers, or as an overload.
        let is_taken = program
            .functions
            .iter()
            .filter(|other| other.name == function.name)
            .count()
            > 1
            || self.emitted_helpers.keys().any(|(known, ..)| *known == index);
        if is_taken || handed.iter().any(|given| matches!(given, Handed::Buffer(_))) {
            name = format!("{name}_of{}", self.emitted_helpers.len());
        }
        let _ = writeln!(
            self.helpers,
            "{result} {name}({}) {{\n{}}}\n",
            signature.join(", "),
            writer.output
        );
        self.helpers_in_progress.remove(&index);
        let looked_at = |uses: &std::collections::HashSet<String>| {
            let used = textures.iter().filter(|(_, _, name, _)| uses.contains(name));
            used.map(|(position, ..)| *position).collect()
        };
        let emitted = EmittedHelper {
            name,
            compared: looked_at(&compared),
            plain: looked_at(&plain),
        };
        self.emitted_helpers.insert(key, emitted.clone());
        Ok((emitted, returns))
    }
}

/// Most helper functions that may be nested in one another.
const MAX_CALL_DEPTH: usize = 32;

/// What a function is given that is written into its translation.
#[derive(Clone)]
enum Handed {
    /// An ordinary argument.
    Value,
    Buffer(BufferPart),
    Sampler(Option<SamplerChoice>),
    /// The shader's own texture behind it.
    Texture(String),
    /// A local array of this shape, handed to a pointer.
    Array(Shape),
}

impl Handed {
    fn key(&self) -> HandedKey {
        match self {
            Handed::Value => HandedKey::Value,
            Handed::Buffer(part) => HandedKey::Buffer(part.key()),
            Handed::Sampler(choice) => HandedKey::Sampler(*choice),
            Handed::Texture(source) => HandedKey::Texture(source.clone()),
            Handed::Array(shape) => HandedKey::Array(shape.glsl()),
        }
    }
}

/// What a call hands to a parameter, as far as picking a function goes.
enum Given {
    Shape(Shape),
    Texture(TextureShape),
}

/// An array handed to a pointer stands for its first element.
fn decayed<'s>(parameter: &MslParameter, shape: &'s Shape) -> &'s Shape {
    match shape {
        Shape::Array(element, _) if parameter.parameter_type.is_pointer => element,
        _ => shape,
    }
}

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
