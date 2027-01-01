//! Calls of an MSL source's own functions, and their translation.
//!
//! Used by `msl_expressions`. Uses `msl_scope`, `msl_statements`, `msl_types`, `glsl_memory` and
//! `glsl_shapes`.
//!
//! Main parts, in order: `Translator::helper_call`, dynamic choice dispatch, overload picking,
//! `Translator::emit_helper`, and private argument classification helpers.
//!
//! GLSL ES has no pointers or opaque-type arrays as function arguments. A function handed a buffer,
//! texture list, sampler list, or argument buffer is specialized for it; a single-texture helper is
//! shared across slots of the same texture shape and called through a `switch` when indexed at run
//! time.

use std::collections::HashSet;
use std::fmt::Write as _;

use super::glsl_memory::Offset;
use super::glsl_shapes::{identifier, Shape, TextureShape};
use super::glsl_textures::{compared_name, count_name};
use super::msl_helper_dispatch::{
    is_output, parameter_dimensions, part_of_buffer, BufferPart, DynamicSamplerArgument, TextureArgument,
};
use super::msl_pointers::collect_mutated_names;
use super::msl_scope::{bounds_text, convert, EmittedHelper, HandedKey, Term, Translator};
use super::msl_statements::{ReturnStyle, Writer};
use super::msl_templates::Bound;
use super::msl_types::{AddressSpace, MslExpression, MslParameter};
use super::SamplerChoice;

/// Most helper functions that may be nested in one another.
const MAX_CALL_DEPTH: usize = 32;

/// What a function is given that is written into its translation.
#[derive(Clone)]
pub(super) enum Handed {
    /// An ordinary argument.
    Value,
    Buffer(BufferPart),
    Sampler(Option<SamplerChoice>),
    /// A single sampled texture of this shape.
    Texture(TextureShape),
    /// A single written or read-write image specialized directly to its global uniform name.
    WrittenTexture(String, TextureShape),
    /// A fixed list of textures bound directly in scope.
    TextureList(Vec<String>, Vec<usize>, TextureShape),
    /// A fixed list of samplers bound directly in scope.
    SamplerList(Vec<Option<SamplerChoice>>, Vec<usize>),
    /// An argument buffer struct bound directly in scope.
    ArgumentBuffer(u32, usize, String, u64),
    /// A fixed list of buffer pointers bound directly in scope.
    BufferPointerList(Vec<usize>, Vec<usize>, Shape),
    /// A local array of this shape, handed to a pointer.
    Array(Shape),
    /// A `shared` (threadgroup) variable specialized directly so atomics remain legal in GLSL ES.
    Shared(String, Shape),
}

impl Handed {
    fn key(&self) -> HandedKey {
        match self {
            Handed::Value => HandedKey::Value,
            Handed::Buffer(part) => HandedKey::Buffer(part.key()),
            Handed::Sampler(choice) => HandedKey::Sampler(*choice),
            Handed::Texture(texture) => HandedKey::Texture(texture.clone()),
            Handed::WrittenTexture(name, texture) => HandedKey::WrittenTexture(name.clone(), texture.clone()),
            Handed::TextureList(names, dimensions, _) => HandedKey::TextureList(names.clone(), dimensions.clone()),
            Handed::SamplerList(samplers, dimensions) => HandedKey::SamplerList(samplers.clone(), dimensions.clone()),
            Handed::ArgumentBuffer(buffer_index, _, struct_name, base_offset) => {
                HandedKey::ArgumentBuffer(*buffer_index, struct_name.clone(), *base_offset)
            }
            Handed::BufferPointerList(buffers, dimensions, _) => {
                HandedKey::BufferPointerList(buffers.clone(), dimensions.clone())
            }
            Handed::Array(shape) => HandedKey::Array(shape.glsl()),
            Handed::Shared(name, _) => HandedKey::Shared(name.clone()),
        }
    }
}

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
            shapes.push(self.with_bounds(bounds.clone(), |this| {
                if parameter.parameter_type.is_pointer {
                    this.pointed_at(&parameter.parameter_type)
                } else {
                    this.resolve(&parameter.parameter_type)
                }
            }));
        }

        // The function looks at each texture it is given with the sampler that follows it, or the last one.
        let samplers: Vec<(usize, SamplerChoice)> = arguments
            .iter()
            .enumerate()
            .filter_map(|(place, argument)| Some((place, self.sampler_named(argument)?)))
            .collect();
        let mut passed = Vec::new();
        let mut passed_declarations = Vec::new();
        let mut textures = Vec::new();
        let mut dynamic_samplers = Vec::new();
        let mut handed = vec![Handed::Value; arguments.len()];

        for (position, (argument, parameter)) in arguments.iter().zip(&function.parameters).enumerate() {
            let declared = self.unaliased(&parameter.parameter_type).clone();
            let dimensions = parameter_dimensions(parameter, &declared);
            let filled = self.with_bounds(bounds.clone(), |this| {
                this.filled_arguments(&declared.template_arguments)
            });

            if declared.name.trim_start_matches("metal::") == "sampler" {
                let term = self.expression(argument)?;
                if !dimensions.is_empty() {
                    let Term::SamplerList {
                        samplers: list,
                        dimensions: list_dimensions,
                    } = term
                    else {
                        return Err(format!("'{}' needs a sampler list", parameter.name));
                    };
                    handed[position] = Handed::SamplerList(list, list_dimensions);
                } else {
                    match term {
                        Term::Sampler(choice) => handed[position] = Handed::Sampler(choice),
                        Term::SamplerChoiceAt {
                            samplers,
                            remaining_dimensions,
                            index,
                        } => {
                            if !remaining_dimensions.is_empty() {
                                return Err(format!("'{}' needs a single sampler", parameter.name));
                            }
                            let first = samplers.first().copied().flatten();
                            handed[position] = Handed::Sampler(first);
                            dynamic_samplers.push(DynamicSamplerArgument {
                                position,
                                samplers,
                                index,
                            });
                        }
                        _ => handed[position] = Handed::Sampler(None),
                    }
                }
                continue;
            }

            let bound_texture = match bounds.get(&declared.name) {
                Some(Bound::Texture(texture)) => Some(texture.clone()),
                _ => None,
            };
            let parsed_texture = bound_texture.or_else(|| TextureShape::parse(&declared.name, &filled));
            if parsed_texture.is_some() {
                let term = self.expression(argument)?;
                if !dimensions.is_empty() {
                    let Term::TextureList {
                        names,
                        dimensions: list_dimensions,
                        texture,
                    } = term
                    else {
                        return Err(format!("'{}' needs a texture list", parameter.name));
                    };
                    handed[position] = Handed::TextureList(names, list_dimensions, texture);
                    continue;
                }
                match term {
                    Term::Texture { name, texture } => {
                        if texture.written {
                            handed[position] = Handed::WrittenTexture(name, texture);
                            continue;
                        }
                        let following = samplers.iter().find(|(place, _)| *place > position);
                        let chosen_sampler = following.or(samplers.last()).map(|(_, sampler)| *sampler);
                        self.note_sampler(&name, chosen_sampler, false);
                        self.note_sampler(&name, chosen_sampler, true);
                        handed[position] = Handed::Texture(texture.clone());
                        textures.push(TextureArgument::Single {
                            position,
                            passed_slot: passed.len(),
                            name: name.clone(),
                            texture,
                        });
                        passed.push(name);
                        passed_declarations.push(None);
                    }
                    Term::TextureChoice {
                        names,
                        remaining_dimensions,
                        texture,
                        index,
                    } => {
                        if !remaining_dimensions.is_empty() {
                            return Err(format!("'{}' needs a single texture", parameter.name));
                        }
                        if texture.written {
                            handed[position] =
                                Handed::WrittenTexture(names.first().cloned().unwrap_or_default(), texture.clone());
                            textures.push(TextureArgument::Choice {
                                position,
                                passed_slot: usize::MAX,
                                names,
                                texture,
                                index,
                            });
                            continue;
                        }
                        let following = samplers.iter().find(|(place, _)| *place > position);
                        let chosen_sampler = following.or(samplers.last()).map(|(_, sampler)| *sampler);
                        for element in &names {
                            self.note_sampler(element, chosen_sampler, false);
                            self.note_sampler(element, chosen_sampler, true);
                        }
                        handed[position] = Handed::Texture(texture.clone());
                        textures.push(TextureArgument::Choice {
                            position,
                            passed_slot: passed.len(),
                            names,
                            texture,
                            index,
                        });
                        passed.push(String::new());
                        passed_declarations.push(None);
                    }
                    _ => return Err(format!("'{}' needs a texture", parameter.name)),
                }
                continue;
            }

            if self.is_argument_struct(&declared.name) {
                let Term::ArgumentBuffer {
                    buffer_index,
                    buffer_slot,
                    struct_name,
                    base_offset,
                } = self.expression(argument)?
                else {
                    return Err(format!("'{}' needs an argument buffer", parameter.name));
                };
                handed[position] = Handed::ArgumentBuffer(buffer_index, buffer_slot, struct_name, base_offset);
                continue;
            }

            if (declared.is_pointer || parameter.parameter_type.is_pointer) && !dimensions.is_empty() {
                if let Term::BufferPointerList {
                    buffers,
                    dimensions: list_dimensions,
                    element,
                } = self.expression(argument)?
                {
                    handed[position] = Handed::BufferPointerList(buffers, list_dimensions, element);
                    continue;
                }
            }

            let shape = shapes[position].clone()?;
            if parameter.address_space == AddressSpace::Threadgroup
                && (declared.is_reference
                    || declared.is_pointer
                    || parameter.parameter_type.is_reference
                    || parameter.parameter_type.is_pointer)
            {
                if let Term::Value {
                    text,
                    shape: shared_shape,
                    assignable: true,
                } = self.expression(argument)?
                {
                    handed[position] = Handed::Shared(text, shared_shape);
                    continue;
                }
            }
            if let Some((text, given)) = self.local_array(parameter, argument)? {
                let direction = if parameter.is_const { "" } else { "inout " };
                passed_declarations.push(Some(format!("{direction}{}", given.declare("PLACEHOLDER"))));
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
                passed_declarations.push(Some(format!("inout {}", shape.declare("PLACEHOLDER"))));
                passed.push(text);
                continue;
            }
            if matches!(argument, MslExpression::InitializerList(_)) {
                passed_declarations.push(Some(shape.declare("PLACEHOLDER")));
                passed.push(self.value_as(argument, &shape)?);
                continue;
            }
            let term = self.expression(argument)?;
            if let Some(part) = part_of_buffer(parameter, declared.is_pointer, &term, &shape) {
                if let Some(start) = &part.offset.dynamic {
                    passed_declarations.push(Some("int PLACEHOLDER".to_string()));
                    passed.push(format!("int({start})"));
                }
                handed[position] = Handed::Buffer(part);
            } else {
                let (text, given) = self.read(term)?;
                passed_declarations.push(Some(shape.declare("PLACEHOLDER")));
                passed.push(convert(text, &given, &shape)?);
            }
        }

        let has_choice = textures
            .iter()
            .any(|item| matches!(item, TextureArgument::Choice { .. }))
            || !dynamic_samplers.is_empty();
        if has_choice {
            return self.dispatch_choice_helper(
                chosen,
                bounds,
                &mut handed,
                &textures,
                &dynamic_samplers,
                &passed,
                &passed_declarations,
            );
        }

        let (called, returns) = self.with_bounds(bounds, |this| this.emit_helper(chosen, &handed))?;
        for texture_argument in &textures {
            let TextureArgument::Single {
                position,
                passed_slot,
                name,
                texture,
            } = texture_argument
            else {
                continue;
            };
            passed[*passed_slot] = self.bind_helper_texture(&called, *position, name, texture, None);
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

    /// Translates function `index` after everything it calls, once for each resource set it is `handed`.
    ///
    /// Returns its GLSL name and the shape of its result.
    pub(super) fn emit_helper(
        &mut self,
        index: usize,
        handed: &[Handed],
    ) -> Result<(EmittedHelper, Option<Shape>), String> {
        let program = self.program;
        let function = &program.functions[index];
        // Types that follow from the open parts; one that cannot be worked out matters only if used.
        let open_parts = self.bounds.clone();
        for (name, computed) in &function.computed_types {
            if let Ok(shape) = self.resolve(computed) {
                self.bounds.insert(name.clone(), Bound::Type(shape));
            }
        }
        let is_inferred = matches!(function.return_type.name.as_str(), "auto" | "decltype");
        let declared = if function.return_type.name == "void" || is_inferred {
            None
        } else {
            Some(self.resolve(&function.return_type)?)
        };
        let filled = bounds_text(&self.bounds);
        let key = (index, filled, handed.iter().map(Handed::key).collect());
        if let Some(known) = self.emitted_helpers.get(&key) {
            self.bounds = open_parts;
            return Ok((known.clone(), known.returns.clone()));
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
        let outer_mutated = std::mem::replace(&mut self.mutated_names, collect_mutated_names(&function.body));
        self.scopes.push(Default::default());
        let sources = std::mem::take(&mut self.texture_sources);
        let compared = std::mem::take(&mut self.compared_parameters);
        let plain = std::mem::take(&mut self.plain_parameters);
        let used_textures = std::mem::take(&mut self.used_parameters);
        let counted = std::mem::take(&mut self.counted_parameters);
        let parameter_samplers = std::mem::take(&mut self.parameter_samplers);
        let mut signature = Vec::new();
        let mut textures = Vec::new();
        let mut helper_prologue = String::new();

        for (position, (parameter, given)) in function.parameters.iter().zip(handed).enumerate() {
            let glsl_name = identifier(&parameter.name);
            match given {
                Handed::Sampler(choice) => {
                    self.declare(&parameter.name, Term::Sampler(*choice));
                }
                Handed::SamplerList(list, list_dimensions) => {
                    self.declare(
                        &parameter.name,
                        Term::SamplerList {
                            samplers: list.clone(),
                            dimensions: list_dimensions.clone(),
                        },
                    );
                }
                Handed::Texture(texture) => {
                    textures.push((position, signature.len(), glsl_name.clone(), texture.clone()));
                    signature.push(String::new());
                    // Give a distinct marker so `own != name` records parameter usage for replay.
                    self.texture_sources
                        .insert(glsl_name.clone(), format!("__param_{glsl_name}"));
                    self.declare(
                        &parameter.name,
                        Term::Texture {
                            name: glsl_name,
                            texture: texture.clone(),
                        },
                    );
                }
                Handed::WrittenTexture(global_name, texture) => {
                    self.declare(
                        &parameter.name,
                        Term::Texture {
                            name: global_name.clone(),
                            texture: texture.clone(),
                        },
                    );
                }
                Handed::TextureList(names, list_dimensions, texture) => {
                    self.declare(
                        &parameter.name,
                        Term::TextureList {
                            names: names.clone(),
                            dimensions: list_dimensions.clone(),
                            texture: texture.clone(),
                        },
                    );
                }
                Handed::ArgumentBuffer(buffer_index, buffer_slot, struct_name, base_offset) => {
                    self.declare(
                        &parameter.name,
                        Term::ArgumentBuffer {
                            buffer_index: *buffer_index,
                            buffer_slot: *buffer_slot,
                            struct_name: struct_name.clone(),
                            base_offset: *base_offset,
                        },
                    );
                }
                Handed::BufferPointerList(buffers, list_dimensions, element) => {
                    self.declare(
                        &parameter.name,
                        Term::BufferPointerList {
                            buffers: buffers.clone(),
                            dimensions: list_dimensions.clone(),
                            element: element.clone(),
                        },
                    );
                }
                Handed::Buffer(part) => {
                    let mut offset = part.offset.clone();
                    if offset.dynamic.is_some() {
                        let start = format!("{glsl_name}_start");
                        signature.push(format!("int {start}"));
                        offset.dynamic = Some(start);
                    }
                    let (buffer, shape) = (part.buffer, part.shape.clone());
                    let term = if part.is_pointer {
                        if self.mutated_names.contains(&parameter.name) {
                            let offset_var = self.temporary();
                            let _ = writeln!(helper_prologue, "    int {offset_var} = int({});", offset.render());
                            offset = Offset {
                                constant: 0,
                                dynamic: Some(offset_var),
                                strides: offset.strides,
                            };
                        }
                        Term::Pointer {
                            buffer,
                            offset,
                            element: shape,
                        }
                    } else {
                        Term::Place { buffer, offset, shape }
                    };
                    self.declare(&parameter.name, term);
                }
                Handed::Array(shape) => {
                    let direction = if parameter.is_const { "" } else { "inout " };
                    signature.push(format!("{direction}{}", shape.declare(&glsl_name)));
                    self.declare(&parameter.name, Term::variable(glsl_name, shape.clone()));
                }
                Handed::Shared(shared_name, shape) => {
                    self.declare(&parameter.name, Term::variable(shared_name.clone(), shape.clone()));
                }
                Handed::Value => {
                    if parameter.parameter_type.is_pointer && parameter.address_space != AddressSpace::Thread {
                        return Err(format!("'{}' takes a buffer pointer", function.name));
                    }
                    let shape = self.resolve(&parameter.parameter_type)?;
                    let direction = if is_output(parameter) { "inout " } else { "" };
                    signature.push(format!("{direction}{}", shape.declare(&glsl_name)));
                    self.declare(&parameter.name, Term::variable(glsl_name, shape));
                }
            }
        }
        let style = match is_inferred {
            true => ReturnStyle::Inferred(Default::default()),
            false => ReturnStyle::Helper(declared.clone()),
        };
        let mut writer = Writer {
            output: helper_prologue,
            indent: 1,
            returns: &style,
        };
        self.statements(&mut writer, &function.body)?;
        self.scopes.truncate(1);
        self.scopes.extend(outer);
        self.pending = pending;
        self.mutated_names = outer_mutated;
        self.texture_sources = sources;
        let compared = std::mem::replace(&mut self.compared_parameters, compared);
        let plain = std::mem::replace(&mut self.plain_parameters, plain);
        let used_textures = std::mem::replace(&mut self.used_parameters, used_textures);
        let parameter_samplers = std::mem::replace(&mut self.parameter_samplers, parameter_samplers);
        let counted = std::mem::replace(&mut self.counted_parameters, counted);

        // Only now it is known how each texture is looked at; comparing depths takes a type of its own.
        for (_, place, name, texture) in &textures {
            let as_it_is = plain.contains(name) || !compared.contains(name);
            let as_it_is = as_it_is.then(|| texture.parameter(name, false));
            let by_depth = compared
                .contains(name)
                .then(|| texture.parameter(&compared_name(name), true));
            let number = counted
                .contains(name)
                .then(|| format!("int {}", count_name(name, &texture.kind)));
            let parts = as_it_is.into_iter().chain(by_depth).chain(number);
            signature[*place] = parts.collect::<Vec<_>>().join(", ");
        }

        let returns = match &style {
            ReturnStyle::Inferred(found) => found.borrow().clone(),
            _ => declared,
        };
        let result = returns.as_ref().map(Shape::glsl).unwrap_or_else(|| "void".to_string());
        let mut name = identifier(&function.name);
        let is_taken = program
            .functions
            .iter()
            .filter(|other| other.name == function.name)
            .count()
            > 1
            || self.emitted_helpers.keys().any(|(known, ..)| *known == index);
        let specialized = handed.iter().any(|given| {
            matches!(
                given,
                Handed::Buffer(_)
                    | Handed::WrittenTexture(..)
                    | Handed::TextureList(..)
                    | Handed::SamplerList(..)
                    | Handed::ArgumentBuffer(..)
                    | Handed::BufferPointerList(..)
                    | Handed::Shared(..)
            )
        });
        if is_taken || specialized {
            name = format!("{name}_of{}", self.emitted_helpers.len());
        }
        let _ = writeln!(
            self.helpers,
            "{result} {name}({}) {{\n{}}}\n",
            signature.join(", "),
            writer.output
        );
        self.helpers_in_progress.remove(&index);
        let looked_at = |uses: &HashSet<String>| {
            let used = textures.iter().filter(|(_, _, name, _)| uses.contains(name));
            used.map(|(position, ..)| *position).collect()
        };
        let recorded_samplers = parameter_samplers
            .into_iter()
            .filter_map(|(texture_name, choice, compare)| {
                let (position, ..) = textures.iter().find(|(_, _, name, _)| *name == texture_name)?;
                Some((*position, choice, compare))
            })
            .collect();
        let emitted = EmittedHelper {
            name,
            returns: returns.clone(),
            compared: looked_at(&compared),
            plain: looked_at(&plain),
            used_textures: looked_at(&used_textures),
            counted: looked_at(&counted),
            recorded_samplers,
        };
        self.emitted_helpers.insert(key, emitted.clone());
        self.bounds = open_parts;
        Ok((emitted, returns))
    }
}
