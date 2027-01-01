//! Overload picking, template argument inference, and dynamic texture/sampler dispatch for MSL helpers.
//!
//! Used by `msl_helpers` when translating calls to user-defined MSL helper functions and
//! templates, including helpers called with run-time indexed texture or sampler arrays.
//!
//! Uses `glsl_shapes`, `glsl_textures`, `msl_helpers`, `msl_scope`, `msl_templates`, and `msl_types`.
//!
//! Main parts, in order: argument classification types (`Given`, `TextureArgument`,
//! `DynamicSamplerArgument`), dynamic choice dispatch (`dispatch_choice_helper`,
//! `bind_helper_texture`), and overload/template inference (`pick_overload`, `bounds_for`, `decayed`).

use std::fmt::Write as _;

use super::glsl_memory::Offset;
use super::glsl_shapes::{Shape, TextureShape};
use super::glsl_textures::read_name;
use super::msl_helpers::Handed;
use super::msl_scope::{BufferKey, EmittedHelper, Term, Translator};
use super::msl_templates::{fill_in, type_from_text, Bound, Bounds};
use super::msl_types::{AddressSpace, MslExpression, MslFunction, MslParameter, MslType};
use super::SamplerChoice;

/// The part of a buffer that a function is given to look at in place, where a copy could be a whole array.
#[derive(Clone)]
pub(super) struct BufferPart {
    pub(super) buffer: usize,
    pub(super) offset: Offset,
    pub(super) shape: Shape,
    /// Whether the function sees it as the first of many.
    pub(super) is_pointer: bool,
}

impl BufferPart {
    /// What tells one translation of a function from another: a start known only at run time is passed to it.
    pub(super) fn key(&self) -> BufferKey {
        (self.buffer, self.offset.constant, self.offset.dynamic.is_some())
    }
}

/// Array dimensions declared directly on a parameter or through its type alias.
pub(super) fn parameter_dimensions(parameter: &MslParameter, declared: &MslType) -> Vec<String> {
    if !parameter.parameter_type.dimensions.is_empty() {
        parameter.parameter_type.dimensions.clone()
    } else {
        declared.dimensions.clone()
    }
}

/// The part of a buffer `given` names, when `parameter` refers to buffer memory and wants that `shape`.
pub(super) fn part_of_buffer(
    parameter: &MslParameter,
    is_pointer: bool,
    given: &Term,
    shape: &Shape,
) -> Option<BufferPart> {
    let declared = &parameter.parameter_type;
    let in_buffer = matches!(parameter.address_space, AddressSpace::Constant | AddressSpace::Device);
    if !in_buffer || !(is_pointer || declared.is_reference || declared.is_pointer) {
        return None;
    }
    let (buffer, offset, found) = match given {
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
    let is_void = declared.name == "void";
    (is_void || found.glsl() == shape.glsl()).then(|| BufferPart {
        buffer,
        offset: offset.clone(),
        shape: found.clone(),
        is_pointer,
    })
}

/// Whether a parameter lets the function write back to the caller.
pub(super) fn is_output(parameter: &MslParameter) -> bool {
    let declared = &parameter.parameter_type;
    (declared.is_reference || declared.is_pointer)
        && !parameter.is_const
        && matches!(parameter.address_space, AddressSpace::Thread | AddressSpace::None)
}

/// What a call hands to a parameter, as far as picking a function goes.
pub(super) enum Given {
    Shape(Shape),
    Texture(TextureShape),
    TextureList(TextureShape, usize),
    Sampler,
    SamplerList(usize),
}

/// One single-texture argument evaluated at a call site, either fixed or run-time indexed.
pub(super) enum TextureArgument {
    Single {
        position: usize,
        passed_slot: usize,
        name: String,
        texture: TextureShape,
    },
    Choice {
        position: usize,
        passed_slot: usize,
        names: Vec<String>,
        texture: TextureShape,
        index: String,
    },
}

/// One single-sampler argument evaluated at a call site when run-time indexed.
pub(super) struct DynamicSamplerArgument {
    pub(super) position: usize,
    pub(super) samplers: Vec<Option<SamplerChoice>>,
    pub(super) index: String,
}

impl Translator<'_> {
    /// Dispatches a helper call whose texture or sampler argument is indexed at run time.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn dispatch_choice_helper(
        &mut self,
        chosen: usize,
        bounds: Bounds,
        handed: &mut [Handed],
        textures: &[TextureArgument],
        dynamic_samplers: &[DynamicSamplerArgument],
        passed: &[String],
        passed_declarations: &[Option<String>],
    ) -> Result<Term, String> {
        let choice_index = textures
            .iter()
            .find_map(|item| match item {
                TextureArgument::Choice { index, .. } => Some(index.clone()),
                _ => None,
            })
            .or_else(|| dynamic_samplers.first().map(|item| item.index.clone()))
            .ok_or_else(|| "dynamic helper choice missing index".to_string())?;
        let count = textures
            .iter()
            .filter_map(|item| match item {
                TextureArgument::Choice { names, index, .. } if *index == choice_index => Some(names.len()),
                _ => None,
            })
            .chain(
                dynamic_samplers
                    .iter()
                    .filter_map(|item| (item.index == choice_index).then_some(item.samplers.len())),
            )
            .min()
            .unwrap_or(0);

        let mut wrapper_parameters = vec!["int metal_index".to_string()];
        let mut wrapper_calls = vec![format!("int({choice_index})")];
        let mut forwarded_names: Vec<Option<String>> = vec![None; passed.len()];
        for (slot, declaration) in passed_declarations.iter().enumerate() {
            let Some(template) = declaration else {
                continue;
            };
            let parameter_name = format!("metal_argument_{}", wrapper_parameters.len() - 1);
            wrapper_parameters.push(template.replace("PLACEHOLDER", &parameter_name));
            wrapper_calls.push(passed[slot].clone());
            forwarded_names[slot] = Some(parameter_name);
        }

        let mut return_shape: Option<Shape> = None;
        let mut body = String::from("    switch (metal_index) {\n");
        for element in 0..count {
            for sampler_item in dynamic_samplers {
                if sampler_item.index == choice_index {
                    handed[sampler_item.position] = Handed::Sampler(sampler_item.samplers[element]);
                }
            }
            for texture_argument in textures {
                if let TextureArgument::Choice {
                    position,
                    passed_slot,
                    names,
                    texture,
                    index,
                } = texture_argument
                {
                    if *index == choice_index && *passed_slot == usize::MAX {
                        handed[*position] = Handed::WrittenTexture(names[element].clone(), texture.clone());
                    }
                }
            }
            let (called, returns) = self.with_bounds(bounds.clone(), |this| this.emit_helper(chosen, handed))?;
            return_shape = returns;
            let mut case_passed: Vec<String> = passed
                .iter()
                .enumerate()
                .map(|(slot, value)| forwarded_names[slot].clone().unwrap_or_else(|| value.clone()))
                .collect();
            let chosen_sampler = dynamic_samplers
                .iter()
                .find(|item| item.index == choice_index)
                .and_then(|item| item.samplers[element]);
            for texture_argument in textures {
                match texture_argument {
                    TextureArgument::Single {
                        position,
                        passed_slot,
                        name,
                        texture,
                    } => {
                        case_passed[*passed_slot] =
                            self.bind_helper_texture(&called, *position, name, texture, chosen_sampler);
                    }
                    TextureArgument::Choice {
                        position,
                        passed_slot,
                        names,
                        texture,
                        index,
                    } if *index == choice_index => {
                        if *passed_slot != usize::MAX {
                            case_passed[*passed_slot] =
                                self.bind_helper_texture(&called, *position, &names[element], texture, chosen_sampler);
                        }
                    }
                    TextureArgument::Choice { .. } => {
                        return Err(
                            "multiple independent dynamic texture indices in one call are not supported".to_string(),
                        );
                    }
                }
            }
            let call = format!("{}({})", called.name, case_passed.join(", "));
            if return_shape.is_some() {
                let _ = writeln!(body, "        case {element}: return {call};");
            } else {
                let _ = writeln!(body, "        case {element}: {call}; break;");
            }
        }
        body.push_str("    }\n");
        let return_glsl = match &return_shape {
            Some(shape) => {
                let _ = writeln!(body, "    return {};", shape.zero());
                shape.glsl()
            }
            None => "void".to_string(),
        };
        let helper_name = self.cached_switch_helper(&return_glsl, &wrapper_parameters.join(", "), &body);
        let call = format!("{helper_name}({})", wrapper_calls.join(", "));
        Ok(match return_shape {
            Some(shape) => Term::value(call, shape),
            None => Term::Nothing(call),
        })
    }

    /// Replays a helper's texture usage and sampler pairings onto the caller's texture and returns
    /// the GLSL uniform argument list to pass for that slot.
    pub(super) fn bind_helper_texture(
        &mut self,
        called: &EmittedHelper,
        position: usize,
        name: &str,
        texture: &TextureShape,
        override_sampler: Option<SamplerChoice>,
    ) -> String {
        if called.used_textures.contains(&position) {
            self.mark_texture_used(name);
        }
        for &(recorded_position, choice, compare) in &called.recorded_samplers {
            if recorded_position == position {
                self.note_sampler(name, Some(choice), compare);
            }
        }
        if let Some(choice) = override_sampler {
            self.note_sampler(name, Some(choice), false);
            self.note_sampler(name, Some(choice), true);
        }
        let compared = called.compared.contains(&position);
        let mut uniforms = Vec::new();
        if texture.written {
            uniforms.push(name.to_string());
            if texture.read_write {
                uniforms.push(read_name(name));
            }
        } else {
            if !compared || called.plain.contains(&position) {
                uniforms.push(self.note_sampling(name, false));
            }
            if compared {
                uniforms.push(self.note_sampling(name, true));
            }
        }
        if called.counted.contains(&position) {
            uniforms.push(self.count_uniform(name, texture));
        }
        uniforms.join(", ")
    }

    /// The function `name` a call means, and what the open parts of a template stand for in it.
    pub(super) fn pick_overload(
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
        // A function without open parts goes before a template, and among templates the one that says
        // more about what it takes: `vec<T, N>` before `T`.
        candidates.sort_by_key(|(_, function)| (!function.template_parameters.is_empty(), wholly_open(function)));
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
                Ok(Term::Texture { texture, .. } | Term::TextureChoice { texture, .. }) => {
                    Some(Given::Texture(texture))
                }
                Ok(Term::TextureList { names, texture, .. }) => Some(Given::TextureList(texture, names.len())),
                Ok(Term::Sampler(_) | Term::SamplerChoiceAt { .. }) => Some(Given::Sampler),
                Ok(Term::SamplerList { samplers, .. }) => Some(Given::SamplerList(samplers.len())),
                Ok(Term::Place { shape, .. } | Term::Pointer { element: shape, .. } | Term::Value { shape, .. }) => {
                    Some(Given::Shape(shape))
                }
                Ok(Term::SwizzledPlace { base, lanes, .. }) => Some(Given::Shape(Shape::of(base, lanes.len() as u32))),
                // A list in braces has no shape of its own.
                _ => None,
            });
            self.pending = pending;
        }
        // Where several share a name, one that wants textures of other kinds is not meant.
        let several = candidates.len() > 1;
        let may_be = |candidate: &MslFunction| !several || takes_these_textures(candidate, &given);
        let plain_first = function.template_parameters.is_empty() && may_be(function);
        let mut fallback = plain_first.then(|| (first, Bounds::new()));
        for (index, candidate) in candidates {
            let Some(bounds) = self.bounds_for(candidate, open, &given).filter(|_| may_be(candidate)) else {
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
                Some(Given::Texture(texture)) => {
                    if names.contains(&declared.name) {
                        match bounds.get(&declared.name) {
                            Some(Bound::Texture(existing)) => existing == texture,
                            Some(_) => false,
                            None => {
                                bounds.insert(declared.name.clone(), Bound::Texture(texture.clone()));
                                true
                            }
                        }
                    } else if let Some(sample) = declared.template_arguments.first() {
                        let sample = type_from_text(sample);
                        fill_in(&sample, &Shape::Scalar(texture.sample), names, &mut bounds)
                    } else {
                        TextureShape::parse(&declared.name, &[]).is_some()
                    }
                }
                Some(Given::TextureList(texture, count)) => {
                    if let Some(dimension) = declared.dimensions.first() {
                        if names.contains(dimension) {
                            bounds.insert(dimension.clone(), Bound::Number(*count as u32));
                        }
                    }
                    if let Some(sample) = declared.template_arguments.first() {
                        let sample = type_from_text(sample);
                        fill_in(&sample, &Shape::Scalar(texture.sample), names, &mut bounds)
                    } else {
                        names.contains(&declared.name) || TextureShape::parse(&declared.name, &[]).is_some()
                    }
                }
                Some(Given::Sampler) => declared.name.trim_start_matches("metal::") == "sampler",
                Some(Given::SamplerList(count)) => {
                    if let Some(dimension) = declared.dimensions.first() {
                        if names.contains(dimension) {
                            bounds.insert(dimension.clone(), Bound::Number(*count as u32));
                        }
                    }
                    declared.name.trim_start_matches("metal::") == "sampler"
                }
                None => true,
            };
            if !fits {
                return None;
            }
        }
        names.iter().all(|name| bounds.contains_key(name)).then_some(bounds)
    }
}

/// How many parameters are nothing but an open part of the template.
fn wholly_open(function: &MslFunction) -> usize {
    let open =
        |declared: &MslType| declared.dimensions.is_empty() && function.template_parameters.contains(&declared.name);
    function
        .parameters
        .iter()
        .filter(|parameter| open(&parameter.parameter_type))
        .count()
}

/// Whether each texture given fits the kind of texture the parameter names, if it names one.
fn takes_these_textures(function: &MslFunction, given: &[Option<Given>]) -> bool {
    function.parameters.iter().zip(given).all(|(parameter, given)| {
        let Some(Given::Texture(texture) | Given::TextureList(texture, _)) = given else {
            return true;
        };
        let declared = &parameter.parameter_type;
        TextureShape::parse(&declared.name, &declared.template_arguments)
            .is_none_or(|wanted| wanted.kind == texture.kind && wanted.depth == texture.depth)
    })
}

/// An array handed to a pointer stands for its first element.
fn decayed<'s>(parameter: &MslParameter, shape: &'s Shape) -> &'s Shape {
    match shape {
        Shape::Array(element, _) if parameter.parameter_type.is_pointer => element,
        _ => shape,
    }
}
