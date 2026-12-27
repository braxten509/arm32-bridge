//! Texture lists, sampler lists, and run-time indexed GLSL `switch` helpers.
//!
//! Used by `msl_to_glsl`, `msl_expressions`, `msl_textures`, and `msl_helpers` to bind fixed
//! arrays of textures or samplers (`array<T, N>` and C arrays), resolve constant indices directly,
//! and lower run-time indices into cached GLSL `switch` helper functions.
//!
//! Uses `msl_scope`, `msl_types`, `glsl_memory`, `glsl_shapes`, and `glsl_textures`.
//!
//! Main parts, in order: constants and `SwitchArgument`, constant-index evaluation, list binding
//! and indexing, dynamic method dispatch (`method_on_choice`), and switch helper emission.

use std::fmt::Write as _;

use super::glsl_memory::Offset;
use super::glsl_shapes::{identifier, stage_prefix, Shape, TextureShape};
use super::msl_scope::{Term, TextureUse, Translator};
use super::msl_types::MslExpression;
use super::{ResourceBinding, ResourceKind, SamplerChoice};

/// Most elements one texture or sampler list may hold.
const MOST_LIST_ELEMENTS: u32 = 256;
/// Temporary scope key for the sampler argument during switch-case lowering.
const SWITCH_SAMPLER_NAME: &str = "__metal_switch_sampler";
/// Prefix for temporary scope keys holding forwarded value parameters inside a switch helper.
const SWITCH_ARGUMENT_PREFIX: &str = "__metal_switch_argument_";

/// One value parameter forwarded into a generated switch helper function.
struct SwitchArgument {
    parameter_name: String,
    shape: Shape,
    call_expression: String,
}

/// How the sampler argument of a dynamic texture call is chosen.
enum SamplerSelection {
    None,
    Fixed(Option<SamplerChoice>),
    Dynamic {
        samplers: Vec<Option<SamplerChoice>>,
        index: String,
    },
}

type Sliced<Item> = Result<Item, (Vec<Item>, Vec<usize>)>;

fn slice_at<Item: Clone>(
    items: &[Item],
    dimensions: &[usize],
    slot: usize,
    label: &str,
) -> Result<Sliced<Item>, String> {
    let (&outer, rest) = dimensions
        .split_first()
        .ok_or_else(|| format!("{label} array has no dimensions"))?;
    if slot >= outer {
        return Err(format!("{label} index {slot} is out of bounds"));
    }
    if rest.is_empty() {
        return Ok(Ok(items[slot].clone()));
    }
    let stride = rest.iter().product::<usize>().max(1);
    let start = slot * stride;
    Ok(Err((items[start..start + stride].to_vec(), rest.to_vec())))
}

fn step_choice(
    remaining_dimensions: &[usize],
    prior: &str,
    index_text: &str,
    label: &str,
) -> Result<(Vec<usize>, String), String> {
    let (&next_dim, rest) = remaining_dimensions
        .split_first()
        .ok_or_else(|| format!("{label} is not an array and cannot be indexed"))?;
    Ok((rest.to_vec(), format!("(({prior}) * {next_dim} + int({index_text}))")))
}

impl Translator<'_> {
    /// Evaluates every array dimension length and checks the total element count is bounded.
    pub(crate) fn list_dimensions(&mut self, dimensions: &[String]) -> Result<Vec<usize>, String> {
        let mut sizes = Vec::with_capacity(dimensions.len());
        let mut total = 1u32;
        for dimension in dimensions {
            let length = self.array_length(dimension)?;
            if length == 0 {
                return Err(format!("resource list length '{dimension}' must be greater than zero"));
            }
            total = total
                .checked_mul(length)
                .filter(|&count| count <= MOST_LIST_ELEMENTS)
                .ok_or_else(|| format!("resource list length '{dimension}' is too large"))?;
            sizes.push(length as usize);
        }
        Ok(sizes)
    }

    /// Indexes a texture list, sampler list, or buffer pointer list across one or more dimensions.
    ///
    /// Constant indices slice or select directly with zero overhead; run-time indices carry any
    /// remaining dimensions into a linear index lowered to a GLSL `switch` when finally used.
    pub(crate) fn index_resource(&mut self, receiver: &Term, index: &MslExpression) -> Result<Option<Term>, String> {
        match receiver {
            Term::TextureList {
                names,
                dimensions,
                texture,
            } => {
                if let Some(slot) = self.constant_index(index) {
                    return Ok(Some(match slice_at(names, dimensions, slot, "texture")? {
                        Ok(name) => Term::Texture {
                            name,
                            texture: texture.clone(),
                        },
                        Err((names, dimensions)) => Term::TextureList {
                            names,
                            dimensions,
                            texture: texture.clone(),
                        },
                    }));
                }
                let (_, rest) = dimensions
                    .split_first()
                    .ok_or_else(|| "texture array has no dimensions".to_string())?;
                let (index_text, _) = self.value_of(index)?;
                Ok(Some(Term::TextureChoice {
                    names: names.clone(),
                    remaining_dimensions: rest.to_vec(),
                    texture: texture.clone(),
                    index: format!("int({index_text})"),
                }))
            }
            Term::TextureChoice {
                names,
                remaining_dimensions,
                texture,
                index: prior,
            } => {
                let (index_text, _) = self.value_of(index)?;
                let (rest, combined) = step_choice(remaining_dimensions, prior, &index_text, "texture")?;
                Ok(Some(Term::TextureChoice {
                    names: names.clone(),
                    remaining_dimensions: rest,
                    texture: texture.clone(),
                    index: combined,
                }))
            }
            Term::SamplerList { samplers, dimensions } => {
                if let Some(slot) = self.constant_index(index) {
                    return Ok(Some(match slice_at(samplers, dimensions, slot, "sampler")? {
                        Ok(choice) => Term::Sampler(choice),
                        Err((samplers, dimensions)) => Term::SamplerList { samplers, dimensions },
                    }));
                }
                let (_, rest) = dimensions
                    .split_first()
                    .ok_or_else(|| "sampler array has no dimensions".to_string())?;
                let (index_text, _) = self.value_of(index)?;
                Ok(Some(Term::SamplerChoiceAt {
                    samplers: samplers.clone(),
                    remaining_dimensions: rest.to_vec(),
                    index: format!("int({index_text})"),
                }))
            }
            Term::SamplerChoiceAt {
                samplers,
                remaining_dimensions,
                index: prior,
            } => {
                let (index_text, _) = self.value_of(index)?;
                let (rest, combined) = step_choice(remaining_dimensions, prior, &index_text, "sampler")?;
                Ok(Some(Term::SamplerChoiceAt {
                    samplers: samplers.clone(),
                    remaining_dimensions: rest,
                    index: combined,
                }))
            }
            Term::BufferPointerList {
                buffers,
                dimensions,
                element,
            } => {
                let slot = self
                    .constant_index(index)
                    .ok_or_else(|| "a buffer chosen at run time is not supported".to_string())?;
                Ok(Some(match slice_at(buffers, dimensions, slot, "buffer")? {
                    Ok(buffer) => Term::Pointer {
                        buffer,
                        offset: Offset::default(),
                        element: element.clone(),
                    },
                    Err((buffers, dimensions)) => Term::BufferPointerList {
                        buffers,
                        dimensions,
                        element: element.clone(),
                    },
                }))
            }
            _ => Ok(None),
        }
    }

    /// How many elements a list with `dimensions` holds; 1 without any.
    pub(crate) fn list_length(&mut self, dimensions: &[String]) -> Result<usize, String> {
        Ok(self.list_dimensions(dimensions)?.iter().product())
    }

    /// Registers one entry-point texture list (`array<texture*, N>` or `texture* name[N]`).
    pub(crate) fn bind_texture_list(
        &mut self,
        name: &str,
        metal_index: u32,
        texture: TextureShape,
        dimensions: &[String],
    ) -> Result<(), String> {
        let sizes = self.list_dimensions(dimensions)?;
        let count: usize = sizes.iter().product();
        let prefix = stage_prefix(self.stage);
        let mut names = Vec::with_capacity(count);
        for element in 0..count {
            let glsl_name = identifier(&format!("{prefix}_tex_{name}_{element}"));
            self.textures.push(TextureUse {
                name: glsl_name.clone(),
                metal_index: metal_index + element as u32,
                texture: texture.clone(),
                compared: false,
                sampled: false,
                used: false,
                reads_image: false,
                writes_image: false,
                atomic_image: false,
                sampler: None,
                compare_sampler: None,
            });
            names.push(glsl_name);
        }
        self.declare(
            name,
            Term::TextureList {
                names,
                dimensions: sizes,
                texture,
            },
        );
        Ok(())
    }

    /// Registers one entry-point sampler list (`array<sampler, N>` or `sampler name[N]`).
    pub(crate) fn bind_sampler_list(
        &mut self,
        name: &str,
        metal_index: u32,
        dimensions: &[String],
        bindings: &mut Vec<ResourceBinding>,
        samplers: &mut u32,
    ) -> Result<(), String> {
        let sizes = self.list_dimensions(dimensions)?;
        let count: usize = sizes.iter().product();
        let mut choices = Vec::with_capacity(count);
        for element in 0..count {
            let slot = metal_index + element as u32;
            bindings.push(ResourceBinding {
                name: format!("{name}_{element}"),
                kind: ResourceKind::Sampler,
                metal_index: slot,
                gl_binding: *samplers,
                byte_size: None,
                sampler: SamplerChoice::Slot(slot),
                compares: false,
            });
            *samplers += 1;
            choices.push(Some(SamplerChoice::Slot(slot)));
        }
        self.declare(
            name,
            Term::SamplerList {
                samplers: choices,
                dimensions: sizes,
            },
        );
        Ok(())
    }

    /// Translates a method call on a run-time selected texture (and/or run-time selected sampler).
    pub(crate) fn method_on_choice(
        &mut self,
        names: &[String],
        texture: &TextureShape,
        texture_index: Option<&str>,
        method: &str,
        arguments: &[MslExpression],
    ) -> Result<Term, String> {
        if method == "fence" {
            for name in names {
                self.mark_texture_used(name);
            }
            return Ok(Term::Nothing("memoryBarrierImage()".to_string()));
        }
        let takes_sampler = matches!(method, "sample" | "sample_compare" | "gather" | "gather_compare");
        let sampler_selection = if takes_sampler {
            let first = arguments
                .first()
                .ok_or_else(|| "a texture call has too few arguments".to_string())?;
            match self.expression(first)? {
                Term::Sampler(choice) => SamplerSelection::Fixed(choice),
                Term::SamplerChoiceAt {
                    samplers,
                    remaining_dimensions,
                    index,
                } => {
                    if !remaining_dimensions.is_empty() {
                        return Err("multi-dimensional sampler array must be indexed completely".to_string());
                    }
                    SamplerSelection::Dynamic { samplers, index }
                }
                _ => SamplerSelection::Fixed(None),
            }
        } else {
            SamplerSelection::None
        };

        let (forwarded, placeholder_arguments) =
            self.prepare_switch_arguments(texture, method, takes_sampler, arguments)?;

        let mut scope = std::collections::HashMap::new();
        for item in &forwarded {
            let key = format!("{SWITCH_ARGUMENT_PREFIX}{}", item.parameter_name);
            scope.insert(key, Term::value(item.parameter_name.clone(), item.shape.clone()));
        }
        self.scopes.push(scope);

        let result = self.build_switch_method(
            names,
            texture,
            texture_index,
            &sampler_selection,
            method,
            &placeholder_arguments,
            &forwarded,
        );
        self.scopes.pop();
        result
    }

    /// Inserts or reuses a cached switch helper function in `self.helpers`.
    pub(crate) fn cached_switch_helper(&mut self, return_glsl: &str, parameters: &str, body: &str) -> String {
        let key = format!("{return_glsl}({parameters}){{{body}}}");
        if let Some(existing) = self.switch_helpers.get(&key) {
            return existing.clone();
        }
        let name = format!("metal_switch_{}", self.switch_helpers.len());
        let _ = writeln!(self.helpers, "{return_glsl} {name}({parameters}) {{\n{body}}}\n");
        self.switch_helpers.insert(key, name.clone());
        name
    }

    fn prepare_switch_arguments(
        &mut self,
        texture: &TextureShape,
        method: &str,
        takes_sampler: bool,
        arguments: &[MslExpression],
    ) -> Result<(Vec<SwitchArgument>, Vec<MslExpression>), String> {
        let mut forwarded = Vec::new();
        let mut placeholders = Vec::with_capacity(arguments.len());
        let mut add_value = |this: &mut Self, expression: &MslExpression| -> Result<MslExpression, String> {
            let (call_expression, shape) = this.value_of(expression)?;
            let parameter_name = format!("metal_argument_{}", forwarded.len());
            let key = format!("{SWITCH_ARGUMENT_PREFIX}{parameter_name}");
            forwarded.push(SwitchArgument {
                parameter_name,
                shape,
                call_expression,
            });
            Ok(MslExpression::Ident(key))
        };

        let compare = matches!(method, "sample_compare" | "gather_compare");
        let gather = matches!(method, "gather" | "gather_compare");
        let option_start = 2 + usize::from(texture.has_slices()) + usize::from(compare);

        for (position, argument) in arguments.iter().enumerate() {
            if takes_sampler && position == 0 {
                placeholders.push(MslExpression::Ident(SWITCH_SAMPLER_NAME.to_string()));
                continue;
            }
            if takes_sampler && position >= option_start {
                if gather {
                    placeholders.push(argument.clone());
                    continue;
                }
                if position == option_start {
                    if let MslExpression::Call {
                        callee,
                        template_arguments,
                        arguments: option_arguments,
                    } = argument
                    {
                        let plain = callee.strip_prefix("metal::").unwrap_or(callee);
                        if matches!(plain, "level" | "bias" | "gradient2d" | "gradientcube" | "gradient3d") {
                            let mut inner_placeholders = Vec::with_capacity(option_arguments.len());
                            for inner in option_arguments {
                                inner_placeholders.push(add_value(self, inner)?);
                            }
                            placeholders.push(MslExpression::Call {
                                callee: callee.clone(),
                                template_arguments: template_arguments.clone(),
                                arguments: inner_placeholders,
                            });
                            continue;
                        }
                    }
                }
                placeholders.push(argument.clone());
                continue;
            }
            placeholders.push(add_value(self, argument)?);
        }
        Ok((forwarded, placeholders))
    }

    #[allow(clippy::too_many_arguments)]
    fn build_switch_method(
        &mut self,
        names: &[String],
        texture: &TextureShape,
        texture_index: Option<&str>,
        sampler_selection: &SamplerSelection,
        method: &str,
        placeholder_arguments: &[MslExpression],
        forwarded: &[SwitchArgument],
    ) -> Result<Term, String> {
        let mut return_shape: Option<Shape> = None;
        let mut body = String::new();
        let mut index_parameters = Vec::new();
        let mut index_calls = Vec::new();

        match (texture_index, sampler_selection) {
            (
                Some(index_text),
                SamplerSelection::Dynamic {
                    samplers,
                    index: sampler_index,
                },
            ) if sampler_index == index_text => {
                index_parameters.push("int metal_index".to_string());
                index_calls.push(format!("int({index_text})"));
                let count = names.len().min(samplers.len());
                body.push_str("    switch (metal_index) {\n");
                for element in 0..count {
                    let statement = self.emit_case_method(
                        &names[element],
                        texture,
                        samplers[element],
                        method,
                        placeholder_arguments,
                        &mut return_shape,
                    )?;
                    let _ = writeln!(body, "        case {element}: {statement}");
                }
                body.push_str("    }\n");
            }
            (
                Some(index_text),
                SamplerSelection::Dynamic {
                    samplers,
                    index: sampler_index,
                },
            ) => {
                index_parameters.push("int metal_texture_index".to_string());
                index_parameters.push("int metal_sampler_index".to_string());
                index_calls.push(format!("int({index_text})"));
                index_calls.push(format!("int({sampler_index})"));
                body.push_str("    switch (metal_texture_index) {\n");
                for (element, name) in names.iter().enumerate() {
                    let _ = writeln!(body, "        case {element}:");
                    body.push_str("            switch (metal_sampler_index) {\n");
                    for (sampler_slot, &sampler) in samplers.iter().enumerate() {
                        let statement = self.emit_case_method(
                            name,
                            texture,
                            sampler,
                            method,
                            placeholder_arguments,
                            &mut return_shape,
                        )?;
                        let _ = writeln!(body, "                case {sampler_slot}: {statement}");
                    }
                    body.push_str("            }\n            break;\n");
                }
                body.push_str("    }\n");
            }
            (
                None,
                SamplerSelection::Dynamic {
                    samplers,
                    index: sampler_index,
                },
            ) => {
                index_parameters.push("int metal_index".to_string());
                index_calls.push(format!("int({sampler_index})"));
                let name = names.first().ok_or_else(|| "empty texture list".to_string())?;
                body.push_str("    switch (metal_index) {\n");
                for (sampler_slot, &sampler) in samplers.iter().enumerate() {
                    let statement = self.emit_case_method(
                        name,
                        texture,
                        sampler,
                        method,
                        placeholder_arguments,
                        &mut return_shape,
                    )?;
                    let _ = writeln!(body, "        case {sampler_slot}: {statement}");
                }
                body.push_str("    }\n");
            }
            (Some(index_text), SamplerSelection::Fixed(_) | SamplerSelection::None) => {
                let sampler = match sampler_selection {
                    SamplerSelection::Fixed(choice) => *choice,
                    _ => None,
                };
                index_parameters.push("int metal_index".to_string());
                index_calls.push(format!("int({index_text})"));
                body.push_str("    switch (metal_index) {\n");
                for (element, name) in names.iter().enumerate() {
                    let statement = self.emit_case_method(
                        name,
                        texture,
                        sampler,
                        method,
                        placeholder_arguments,
                        &mut return_shape,
                    )?;
                    let _ = writeln!(body, "        case {element}: {statement}");
                }
                body.push_str("    }\n");
            }
            (None, _) => return Err("dynamic texture choice needs a run-time index".to_string()),
        }

        let return_glsl = match &return_shape {
            Some(shape) => {
                let _ = writeln!(body, "    return {};", shape.zero());
                shape.glsl()
            }
            None => "void".to_string(),
        };
        let mut parameters = index_parameters;
        let mut call_arguments = index_calls;
        for item in forwarded {
            parameters.push(item.shape.declare(&item.parameter_name));
            call_arguments.push(item.call_expression.clone());
        }
        let helper_name = self.cached_switch_helper(&return_glsl, &parameters.join(", "), &body);
        let call = format!("{helper_name}({})", call_arguments.join(", "));
        Ok(match return_shape {
            Some(shape) => Term::value(call, shape),
            None => Term::Nothing(call),
        })
    }

    fn emit_case_method(
        &mut self,
        name: &str,
        texture: &TextureShape,
        sampler: Option<SamplerChoice>,
        method: &str,
        placeholder_arguments: &[MslExpression],
        return_shape: &mut Option<Shape>,
    ) -> Result<String, String> {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(SWITCH_SAMPLER_NAME.to_string(), Term::Sampler(sampler));
        }
        let outer_pending = std::mem::take(&mut self.pending);
        let term = self.method(
            Term::Texture {
                name: name.to_string(),
                texture: texture.clone(),
            },
            method,
            placeholder_arguments,
        );
        let case_pending = std::mem::replace(&mut self.pending, outer_pending);
        let term = term?;
        let action = match term {
            Term::Value { text, shape, .. } => {
                *return_shape = Some(shape);
                format!("return {text};")
            }
            Term::Nothing(call) => format!("{call}; break;"),
            _ => return Err("unexpected result from texture switch case".to_string()),
        };
        if case_pending.is_empty() {
            Ok(action)
        } else {
            Ok(format!("{{ {} {action} }}", case_pending.join(" ")))
        }
    }
}
