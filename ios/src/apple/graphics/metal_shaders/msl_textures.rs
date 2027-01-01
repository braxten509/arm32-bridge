//! MSL texture methods (`sample`, `read`, `write`, `gather`) as GLSL ES texture functions.
//!
//! Used by `msl_expressions.rs` for every method call. A method or option GLSL ES lacks is an
//! error. Questions about a texture are in `msl_texture_queries.rs`. Uses `msl_scope`, `msl_types` and
//! `glsl_shapes`.
//!
//! Main parts, in order: `method`, then private lowerings for sampling, level options, reads and
//! writes.

use super::air_samplers::shifted_layer;
use super::glsl_shapes::{identifier, Scalar, Shape, TextureShape};
use super::glsl_textures::{compared_name, read_name};
use super::msl_scope::{convert, Term, TextureUse, Translator};
use super::msl_texture_offsets::moved_by_pixels;
use super::msl_types::MslExpression;
use super::{ResourceKind, SamplerChoice, ShaderStage};

impl Translator<'_> {
    /// Translates `receiver.method(arguments)`, which only textures support.
    pub(crate) fn method(&mut self, receiver: Term, method: &str, arguments: &[MslExpression]) -> Result<Term, String> {
        if method == super::msl_tables::CALL {
            return self.table_call(receiver, arguments);
        }
        if let Term::TextureChoice {
            names,
            remaining_dimensions,
            texture,
            index,
        } = receiver
        {
            if !remaining_dimensions.is_empty() {
                return Err("multi-dimensional texture array must be indexed completely before use".to_string());
            }
            return self.method_on_choice(&names, &texture, Some(&index), method, arguments);
        }
        // `metal::array` knows its own length.
        if let (
            "size",
            Term::Value {
                shape: Shape::Array(_, count),
                ..
            }
            | Term::Place {
                shape: Shape::Array(_, count),
                ..
            },
        ) = (method, &receiver)
        {
            return Ok(Term::value(format!("{count}u"), Shape::Scalar(Scalar::Uint)));
        }
        let Term::Texture { name, texture } = receiver else {
            return Err(format!("method '{method}' is only supported on textures"));
        };
        if matches!(method, "sample" | "sample_compare" | "gather" | "gather_compare")
            && arguments.first().is_some_and(|first| self.is_dynamic_sampler(first))
        {
            return self.method_on_choice(&[name], &texture, None, method, arguments);
        }
        match method {
            "sample" | "sample_compare"
                if matches!(
                    texture.kind,
                    ResourceKind::Texture2DSamples | ResourceKind::Texture2DSamplesArray
                ) =>
            {
                Err("a texture with several samples can only be read".to_string())
            }
            "sample" | "sample_compare" => self.sample(&name, &texture, method == "sample_compare", arguments),
            "gather" | "gather_compare" => self.gather(&name, &texture, method == "gather_compare", arguments),
            "read" => self.read_texture(&name, &texture, arguments),
            "write" => self.write_texture(&name, &texture, arguments),
            "fence" => {
                self.mark_texture_used(&name);
                Ok(Term::Nothing("memoryBarrierImage()".to_string()))
            }
            "atomic_fetch_add"
            | "atomic_fetch_min"
            | "atomic_fetch_max"
            | "atomic_fetch_and"
            | "atomic_fetch_or"
            | "atomic_fetch_xor"
            | "atomic_fetch_sub"
            | "atomic_exchange"
            | "atomic_load"
            | "atomic_store"
            | "atomic_compare_exchange_weak" => self.texture_atomic(&name, &texture, method, arguments),
            "get_width" => self.size(&name, &texture, "x", arguments),
            "get_height" => self.size(&name, &texture, "y", arguments),
            "get_depth" | "get_array_size" => self.size(&name, &texture, "z", arguments),
            "get_num_mip_levels" | "get_num_samples" => self.count(&name, &texture, method),
            "calculate_clamped_lod" | "calculate_unclamped_lod" => {
                self.level_of_detail(&name, &texture, method, arguments)
            }
            _ => Err(format!("texture method '{method}' is not supported")),
        }
    }

    fn is_dynamic_sampler(&mut self, expression: &MslExpression) -> bool {
        let pending = self.pending.clone();
        let dynamic = matches!(self.expression(expression), Ok(Term::SamplerChoiceAt { .. }));
        self.pending = pending;
        dynamic
    }

    pub(crate) fn argument(
        &mut self,
        arguments: &[MslExpression],
        index: usize,
        wanted: &Shape,
    ) -> Result<String, String> {
        let expression = arguments
            .get(index)
            .ok_or_else(|| "a texture call has too few arguments".to_string())?;
        self.value_as(expression, wanted)
    }

    /// The sampler an argument names, if the translator knows which one it is.
    pub(crate) fn sampler_named(&self, argument: &MslExpression) -> Option<SamplerChoice> {
        let MslExpression::Ident(name) = argument else {
            return None;
        };
        match self.lookup(name) {
            Some(Term::Sampler(choice)) => choice,
            _ => None,
        }
    }

    /// The shader's own texture that goes by `name` in the function being translated.
    pub(crate) fn texture_source(&self, name: &str) -> String {
        self.texture_sources.get(name).map_or(name, String::as_str).to_string()
    }

    /// Marks a texture (or helper texture parameter) as actually used by the shader.
    pub(crate) fn mark_texture_used(&mut self, name: &str) {
        let own = self.texture_source(name);
        if own != name {
            self.used_parameters.insert(name.to_string());
        }
        if let Some(entry) = self.textures.iter_mut().find(|item| item.name == own) {
            entry.used = true;
        }
    }

    /// Marks whether a written image texture is read or written by the shader.
    pub(crate) fn mark_image_access(&mut self, name: &str, reads: bool, writes: bool) {
        let own = self.texture_source(name);
        if own != name {
            self.used_parameters.insert(name.to_string());
        }
        if let Some(entry) = self.textures.iter_mut().find(|item| item.name == own) {
            entry.used = true;
            entry.reads_image |= reads;
            entry.writes_image |= writes;
        }
    }

    /// Marks a written texture as accessed by an `imageAtomic*` operation.
    pub(crate) fn mark_image_atomic(&mut self, name: &str) {
        let own = self.texture_source(name);
        if own != name {
            self.used_parameters.insert(name.to_string());
        }
        if let Some(entry) = self.textures.iter_mut().find(|item| item.name == own) {
            entry.used = true;
            entry.atomic_image = true;
        }
    }

    /// Remembers which sampler a declared texture is looked at with.
    pub(crate) fn note_sampler(&mut self, texture: &str, sampler: Option<SamplerChoice>, compare: bool) {
        let own = self.texture_source(texture);
        if own != texture {
            if let Some(choice) = sampler {
                self.parameter_samplers.push((texture.to_string(), choice, compare));
            }
        }
        let entry = self.textures.iter_mut().find(|item| item.name == own);
        if let (Some(entry), Some(_)) = (entry, sampler) {
            if compare {
                entry.compare_sampler = sampler;
            } else {
                entry.sampler = sampler;
            }
        }
    }

    /// Records how a texture is looked at and gives the GLSL name that looks at it that way.
    ///
    /// GLSL compares depths through a sampler type of its own, so that way has a name of its own.
    pub(crate) fn note_sampling(&mut self, name: &str, compare: bool) -> String {
        let own = self.texture_source(name);
        if own != name {
            self.used_parameters.insert(name.to_string());
            let uses = match compare {
                true => &mut self.compared_parameters,
                false => &mut self.plain_parameters,
            };
            uses.insert(name.to_string());
        }
        if let Some(entry) = self.textures.iter_mut().find(|item| item.name == own) {
            entry.used = true;
            entry.compared |= compare;
            entry.sampled |= !compare;
        }
        match compare {
            true => compared_name(name),
            false => name.to_string(),
        }
    }

    /// Records a texture sampled with `sampler` and returns the GLSL uniform name for that pair.
    ///
    /// When the same global texture is sampled with two distinct samplers, a secondary uniform is
    /// added so both `(texture, sampler)` bindings remain independent in OpenGL ES.
    fn resolve_sampled_name(&mut self, name: &str, sampler: Option<SamplerChoice>, compare: bool) -> String {
        let own = self.texture_source(name);
        if own != name {
            self.note_sampler(name, sampler, compare);
            return self.note_sampling(name, compare);
        }
        let Some(base_position) = self.textures.iter().position(|item| item.name == own) else {
            return self.note_sampling(name, compare);
        };
        let metal_index = self.textures[base_position].metal_index;
        let shape = self.textures[base_position].texture.clone();
        let matches_sampler =
            |existing: Option<SamplerChoice>| existing.is_none() || sampler.is_none() || existing == sampler;
        let compatible = self.textures.iter().position(|item| {
            item.metal_index == metal_index
                && item.texture.kind == shape.kind
                && item.texture.sample == shape.sample
                && item.texture.written == shape.written
                && if compare {
                    matches_sampler(item.compare_sampler)
                } else {
                    matches_sampler(item.sampler)
                }
        });
        if let Some(position) = compatible {
            let entry = &mut self.textures[position];
            entry.used = true;
            if compare {
                entry.compared = true;
                if sampler.is_some() {
                    entry.compare_sampler = sampler;
                }
                return compared_name(&entry.name);
            }
            entry.sampled = true;
            if sampler.is_some() {
                entry.sampler = sampler;
            }
            return entry.name.clone();
        }
        let variants = self
            .textures
            .iter()
            .filter(|item| item.metal_index == metal_index)
            .count();
        let variant_name = identifier(&format!("{own}_sampler_{variants}"));
        self.textures.push(TextureUse {
            name: variant_name.clone(),
            metal_index,
            texture: shape,
            compared: compare,
            sampled: !compare,
            used: true,
            reads_image: false,
            writes_image: false,
            atomic_image: false,
            sampler: if compare { None } else { sampler },
            compare_sampler: if compare { sampler } else { None },
        });
        if compare {
            compared_name(&variant_name)
        } else {
            variant_name
        }
    }

    fn sample(
        &mut self,
        name: &str,
        texture: &TextureShape,
        compare: bool,
        arguments: &[MslExpression],
    ) -> Result<Term, String> {
        if texture.written {
            return Err("sampling a writable texture is not supported".to_string());
        }
        let sampler = arguments.first().and_then(|argument| self.sampler_named(argument));
        let name = &self.resolve_sampled_name(name, sampler, compare);
        let lanes = texture.coordinate_lanes();
        let float = Shape::Scalar(Scalar::Float);
        // Argument 0 is the sampler, whose state OpenGL keeps with the texture.
        let given = Shape::of(Scalar::Float, texture.given_lanes());
        let mut coordinate = texture.point(&self.argument(arguments, 1, &given)?);
        if let Some(sampler) = sampler {
            coordinate = texture.coordinate_counted(coordinate, name, sampler, self.stage);
        }
        let mut next = 2;
        if texture.has_slices() {
            let slice = self.argument(arguments, next, &float)?;
            coordinate = texture.with_slice(&coordinate, &slice);
            next += 1;
        }
        if compare {
            let reference = self.argument(arguments, next, &float)?;
            coordinate = texture.with_reference(&coordinate, &reference);
            next += 1;
        }

        // Drop trailing `min_lod_clamp(...)` options when combined with another option; GLSL ES has
        // no per-call minimum LOD clamp, so keep the primary level/bias/gradient/offset option.
        let tail: Vec<&MslExpression> = arguments[next..]
            .iter()
            .filter(|option| {
                !matches!(
                    option,
                    MslExpression::Call { callee, .. }
                        if callee.strip_prefix("metal::").unwrap_or(callee) == "min_lod_clamp"
                )
            })
            .collect();
        let effective_tail: &[&MslExpression] = if tail.is_empty() && next < arguments.len() {
            // Only `min_lod_clamp(...)` was passed; pass it to `sample_option`.
            &[]
        } else {
            &tail
        };
        let first_option = effective_tail.first().copied().or_else(|| arguments.get(next));
        // The slice and the depth to compare with follow the place in the picture.
        let total = lanes + u32::from(texture.has_slices()) + u32::from(compare);
        let fragment = self.stage == ShaderStage::Fragment;
        let call = match first_option {
            // Only fragment shaders choose a mip level on their own.
            None if fragment => format!("texture({name}, {coordinate})"),
            // GLSL ES has no chosen level for layered and cube comparisons; those have one level.
            None if compare && texture.kind != ResourceKind::Texture2D => format!("texture({name}, {coordinate})"),
            None => format!("textureLod({name}, {coordinate}, 0.0)"),
            Some(MslExpression::Call { callee, .. })
                if compare
                    && texture.kind != ResourceKind::Texture2D
                    && matches!(callee.trim_start_matches("metal::"), "level" | "bias" | "min_lod_clamp") =>
            {
                format!("texture({name}, {coordinate})")
            }
            Some(offset)
                if compare
                    && texture.kind == ResourceKind::Texture2DArray
                    && !matches!(offset, MslExpression::Call { callee, .. } if callee.contains("gradient")) =>
            {
                let offset = self.value_as(offset, &Shape::of(Scalar::Int, lanes))?;
                format!("texture({name}, {})", shifted_layer(name, &coordinate, &offset))
            }
            Some(option) => self.sample_option(name, &coordinate, (lanes, total), option)?,
        };
        let has_level = matches!(first_option, Some(MslExpression::Call { .. }));
        if has_level && effective_tail.len() == 2 && !(compare && texture.kind != ResourceKind::Texture2D) {
            // A level and then an offset in pixels.
            let run_time = self.changes_at_run_time(effective_tail[1]);
            let offset = self.value_as(effective_tail[1], &Shape::of(Scalar::Int, lanes))?;
            if run_time {
                let start = format!("textureLod({name}, {coordinate}, ");
                let level = call.strip_prefix(&start).and_then(|rest| rest.strip_suffix(')'));
                let level = level.map_or_else(|| "0".to_string(), |level| format!("int({level})"));
                let moved = moved_by_pixels(name, &coordinate, &offset, &level, lanes, total);
                let call = call.replacen(&coordinate, &moved, 1);
                return Ok(match (compare, texture.depth) {
                    (true, _) => Term::value(call, float),
                    (_, true) => Term::value(format!("{call}.x"), float),
                    _ => Term::value(call, Shape::Vector(texture.sample, 4)),
                });
            }
            let (function, rest) = call.split_once('(').unwrap_or((&call, ")"));
            let rest = rest.strip_suffix(')').unwrap_or(rest);
            let call = match function {
                // The bias goes last.
                "texture" => match rest.rsplit_once(", ") {
                    Some((start, bias)) => format!("textureOffset({start}, {offset}, {bias})"),
                    None => format!("textureOffset({rest}, {offset})"),
                },
                _ => format!("{function}Offset({rest}, {offset})"),
            };
            let shape = Shape::Vector(texture.sample, 4);
            return Ok(match (compare, texture.depth) {
                (true, _) => Term::value(call, float),
                (_, true) => Term::value(format!("{call}.x"), float),
                _ => Term::value(call, shape),
            });
        }
        if effective_tail.len() > 2 {
            return Err("this many sampling options are not supported".to_string());
        }
        let shape = if compare {
            float
        } else if texture.depth {
            return Ok(Term::value(format!("{call}.x"), float));
        } else {
            Shape::Vector(texture.sample, 4)
        };
        Ok(Term::value(call, shape))
    }

    /// `gather(sampler, coordinate, [slice], [reference], [offset], [component])`: four pixels at once.
    fn gather(
        &mut self,
        name: &str,
        texture: &TextureShape,
        compare: bool,
        arguments: &[MslExpression],
    ) -> Result<Term, String> {
        if texture.written {
            return Err("sampling a writable texture is not supported".to_string());
        }
        let sampler = arguments.first().and_then(|argument| self.sampler_named(argument));
        let name = &self.resolve_sampled_name(name, sampler, compare);
        let lanes = texture.coordinate_lanes();
        let float = Shape::Scalar(Scalar::Float);
        let given = Shape::of(Scalar::Float, texture.given_lanes());
        let mut coordinate = texture.point(&self.argument(arguments, 1, &given)?);
        let mut next = 2;
        if texture.has_slices() {
            let slice = self.argument(arguments, next, &float)?;
            coordinate = texture.with_slice(&coordinate, &slice);
            next += 1;
        }
        let mut parts = vec![name.to_string(), coordinate];
        if compare {
            parts.push(self.argument(arguments, next, &float)?);
            next += 1;
        }
        let mut function = "textureGather";
        let mut channel = 0;
        for option in &arguments[next..] {
            match option {
                MslExpression::Ident(name) if name.contains("component::") => {
                    let letter = name.rsplit("::").next().unwrap_or_default();
                    channel = ["x", "y", "z", "w"]
                        .iter()
                        .position(|known| *known == letter)
                        .unwrap_or(0);
                }
                offset => {
                    parts.push(self.value_as(offset, &Shape::of(Scalar::Int, lanes))?);
                    function = "textureGatherOffset";
                }
            }
        }
        if !compare && !texture.depth {
            parts.push(channel.to_string());
        }
        let call = format!("{function}({})", parts.join(", "));
        Ok(Term::value(call, Shape::Vector(texture.sample, 4)))
    }

    fn sample_option(
        &mut self,
        name: &str,
        coordinate: &str,
        (lanes, total): (u32, u32),
        option: &MslExpression,
    ) -> Result<String, String> {
        let float = Shape::Scalar(Scalar::Float);
        if let MslExpression::Call { callee, arguments, .. } = option {
            match callee.strip_prefix("metal::").unwrap_or(callee) {
                "level" => {
                    let level = self.argument(arguments, 0, &float)?;
                    return Ok(format!("textureLod({name}, {coordinate}, {level})"));
                }
                "bias" if self.stage == ShaderStage::Fragment => {
                    let bias = self.argument(arguments, 0, &float)?;
                    return Ok(format!("texture({name}, {coordinate}, {bias})"));
                }
                "min_lod_clamp" => {
                    let clamp = self.argument(arguments, 0, &float)?;
                    return Ok(if self.stage == ShaderStage::Fragment {
                        format!("texture({name}, {coordinate})")
                    } else {
                        format!("textureLod({name}, {coordinate}, {clamp})")
                    });
                }
                "gradient2d" | "gradientcube" | "gradient3d" => {
                    let gradient = Shape::of(Scalar::Float, lanes);
                    let across = self.argument(arguments, 0, &gradient)?;
                    let down = self.argument(arguments, 1, &gradient)?;
                    return Ok(format!("textureGrad({name}, {coordinate}, {across}, {down})"));
                }
                _ => {}
            }
        }
        // A helper returning `gradient2d`/`gradientcube`/`gradient3d` evaluates to a gradient struct.
        let (value, shape) = self.value_of(option)?;
        if let Shape::Struct(fields) = &shape {
            if matches!(
                fields.name.as_str(),
                "metal_gradient2d" | "metal_gradientcube" | "metal_gradient3d"
            ) {
                let grad_var = self.temporary();
                self.pending.push(format!("{} = {value};", shape.declare(&grad_var)));
                return Ok(format!(
                    "textureGrad({name}, {coordinate}, {grad_var}.across, {grad_var}.down)"
                ));
            }
        }
        // Anything else is a pixel offset.
        let offset = convert(value, &shape, &Shape::of(Scalar::Int, lanes))?;
        if self.changes_at_run_time(option) {
            let moved = moved_by_pixels(name, coordinate, &offset, "0", lanes, total);
            return Ok(if self.stage == ShaderStage::Fragment {
                format!("texture({name}, {moved})")
            } else {
                format!("textureLod({name}, {moved}, 0.0)")
            });
        }
        Ok(if self.stage == ShaderStage::Fragment {
            format!("textureOffset({name}, {coordinate}, {offset})")
        } else {
            format!("textureLodOffset({name}, {coordinate}, 0.0, {offset})")
        })
    }

    /// The integer pixel position in the texture that goes by `uniform`, with the array slice or
    /// cube face as a third lane.
    pub(crate) fn pixel(
        &mut self,
        texture: &TextureShape,
        uniform: &str,
        arguments: &[MslExpression],
        first: usize,
    ) -> Result<(String, usize), String> {
        let lanes = Shape::of(Scalar::Int, texture.place_lanes());
        let position = texture.pixel(&self.argument(arguments, first, &lanes)?, uniform);
        let number = Shape::Scalar(Scalar::Int);
        let (mut third, mut next) = (None, first + 1);
        if texture.has_faces() {
            third = Some(self.argument(arguments, next, &number)?);
            next += 1;
        }
        if texture.has_slices() {
            let slice = self.argument(arguments, next, &number)?;
            third = Some(match third {
                Some(face) => format!("{slice} * 6 + {face}"),
                None => slice,
            });
            next += 1;
        }
        Ok(match third {
            Some(third) => (format!("ivec3({position}, {third})"), next),
            None => (position, next),
        })
    }

    fn level(&mut self, arguments: &[MslExpression], index: usize) -> Result<String, String> {
        match arguments.get(index) {
            Some(level) => self.value_as(level, &Shape::Scalar(Scalar::Int)),
            None => Ok("0".to_string()),
        }
    }

    fn read_texture(
        &mut self,
        name: &str,
        texture: &TextureShape,
        arguments: &[MslExpression],
    ) -> Result<Term, String> {
        let call = if texture.written {
            self.mark_image_access(name, true, false);
            // Only one that is also written is declared as written and read.
            let uniform = read_name(name);
            let (position, _) = self.pixel(texture, &uniform, arguments, 0)?;
            format!("imageLoad({uniform}, {position})")
        } else {
            let uniform = self.note_sampling(name, false);
            if texture.has_faces() {
                self.cube_pixel(texture, &uniform, arguments)?
            } else {
                let (position, next) = self.pixel(texture, &uniform, arguments, 0)?;
                let level = match texture.kind {
                    ResourceKind::Texture2DSamples | ResourceKind::Texture2DSamplesArray => {
                        self.level(arguments, next)?
                    }
                    _ if texture.wraps => "0".to_string(),
                    _ => self.level(arguments, next)?,
                };
                format!("texelFetch({uniform}, {position}, {level})")
            }
        };
        Ok(if texture.depth {
            Term::value(format!("{call}.x"), Shape::Scalar(Scalar::Float))
        } else {
            Term::value(call, Shape::Vector(texture.sample, 4))
        })
    }

    /// `read(coordinate, face, [slice], [level])` of a cube.
    fn cube_pixel(
        &mut self,
        texture: &TextureShape,
        uniform: &str,
        arguments: &[MslExpression],
    ) -> Result<String, String> {
        let number = Shape::Scalar(Scalar::Int);
        let position = self.argument(arguments, 0, &Shape::of(Scalar::Int, 2))?;
        let face = self.argument(arguments, 1, &number)?;
        let (layer, next) = match texture.has_slices() {
            true => (self.argument(arguments, 2, &number)?, 3),
            false => ("0".to_string(), 2),
        };
        let level = self.level(arguments, next)?;
        self.needs_cube_direction = true;
        Ok(texture.cube_read(uniform, &position, &face, &layer, &level))
    }

    fn write_texture(
        &mut self,
        name: &str,
        texture: &TextureShape,
        arguments: &[MslExpression],
    ) -> Result<Term, String> {
        if !texture.written {
            return Err("writing a texture not declared writable".to_string());
        }
        self.mark_image_access(name, false, true);
        let color = arguments.first().ok_or_else(|| "'write' needs a color".to_string())?;
        let (color, shape) = self.value_of(color)?;
        let color = convert(color, &shape, &Shape::Vector(texture.sample, 4))?;
        let (position, _) = self.pixel(texture, name, arguments, 1)?;
        Ok(Term::Nothing(format!("imageStore({name}, {position}, {color})")))
    }
}
