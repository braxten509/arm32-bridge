//! MSL texture methods (`sample`, `read`, `write`, sizes) as GLSL ES texture functions.
//!
//! Used by `msl_expressions.rs` for every method call. A method or option GLSL ES lacks is an
//! error. Uses `msl_scope`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: `method`, then private lowerings for sampling, level options, reads,
//! writes and size queries.

use super::air_samplers::shifted_layer;
use super::glsl_shapes::{Scalar, Shape, TextureShape};
use super::glsl_textures::{compared_name, read_name, CUBE_DIRECTION};
use super::msl_scope::{convert, Term, Translator};
use super::msl_types::MslExpression;
use super::{ResourceKind, SamplerChoice, ShaderStage, FIXED_SAMPLER_COUNTS_PIXELS};

impl Translator<'_> {
    /// Translates `receiver.method(arguments)`, which only textures support.
    pub(crate) fn method(&mut self, receiver: Term, method: &str, arguments: &[MslExpression]) -> Result<Term, String> {
        if method == super::msl_tables::CALL {
            return self.table_call(receiver, arguments);
        }
        let Term::Texture { name, texture } = receiver else {
            return Err(format!("method '{method}' is only supported on textures"));
        };
        match method {
            "sample" | "sample_compare" if texture.kind == ResourceKind::Texture2DSamples => {
                Err("a texture with several samples can only be read".to_string())
            }
            "sample" | "sample_compare" => self.sample(&name, &texture, method == "sample_compare", arguments),
            "gather" | "gather_compare" => self.gather(&name, &texture, method == "gather_compare", arguments),
            "read" => self.read_texture(&name, &texture, arguments),
            "write" => self.write_texture(&name, &texture, arguments),
            "get_width" => self.size(&name, &texture, "x", arguments),
            "get_height" => self.size(&name, &texture, "y", arguments),
            "get_depth" | "get_array_size" => self.size(&name, &texture, "z", arguments),
            _ => Err(format!("texture method '{method}' is not supported")),
        }
    }

    fn argument(&mut self, arguments: &[MslExpression], index: usize, wanted: &Shape) -> Result<String, String> {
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

    /// Remembers which sampler a declared texture is looked at with.
    pub(crate) fn note_sampler(&mut self, texture: &str, sampler: Option<SamplerChoice>, compare: bool) {
        let own = self.texture_source(texture);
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
            let uses = match compare {
                true => &mut self.compared_parameters,
                false => &mut self.plain_parameters,
            };
            uses.insert(name.to_string());
        }
        if let Some(entry) = self.textures.iter_mut().find(|item| item.name == own) {
            entry.compared |= compare;
            entry.sampled |= !compare;
        }
        match compare {
            true => compared_name(name),
            false => name.to_string(),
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
        self.note_sampler(name, sampler, compare);
        let name = &self.note_sampling(name, compare);
        let lanes = texture.coordinate_lanes();
        let float = Shape::Scalar(Scalar::Float);
        // Argument 0 is the sampler, whose state OpenGL keeps with the texture.
        let given = Shape::of(Scalar::Float, texture.given_lanes());
        let mut coordinate = texture.point(&self.argument(arguments, 1, &given)?);
        if matches!(sampler, Some(SamplerChoice::Fixed(settings)) if settings & FIXED_SAMPLER_COUNTS_PIXELS != 0) {
            coordinate = texture.coordinate_from_pixels(&coordinate, name);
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

        let fragment = self.stage == ShaderStage::Fragment;
        let call = match arguments.get(next) {
            // Only fragment shaders choose a mip level on their own.
            None if fragment => format!("texture({name}, {coordinate})"),
            // GLSL ES has no chosen level for layered and cube comparisons; those have one level.
            None if compare && texture.kind != ResourceKind::Texture2D => format!("texture({name}, {coordinate})"),
            None => format!("textureLod({name}, {coordinate}, 0.0)"),
            Some(MslExpression::Call { callee, .. })
                if compare
                    && texture.kind != ResourceKind::Texture2D
                    && matches!(callee.trim_start_matches("metal::"), "level" | "bias") =>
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
            Some(option) => self.sample_option(name, &coordinate, lanes, option)?,
        };
        let has_level = matches!(arguments.get(next), Some(MslExpression::Call { .. }));
        if has_level && arguments.len() == next + 2 && !(compare && texture.kind != ResourceKind::Texture2D) {
            // A level and then an offset in pixels.
            let offset = self.value_as(&arguments[next + 1], &Shape::of(Scalar::Int, lanes))?;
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
        if arguments.len() > next + 1 {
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
        self.note_sampler(name, sampler, compare);
        let name = &self.note_sampling(name, compare);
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
        lanes: u32,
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
                "gradient2d" | "gradientcube" | "gradient3d" => {
                    let gradient = Shape::of(Scalar::Float, lanes);
                    let across = self.argument(arguments, 0, &gradient)?;
                    let down = self.argument(arguments, 1, &gradient)?;
                    return Ok(format!("textureGrad({name}, {coordinate}, {across}, {down})"));
                }
                _ => {}
            }
        }
        // Anything else is a constant pixel offset.
        let offset = self.value_as(option, &Shape::of(Scalar::Int, lanes))?;
        Ok(if self.stage == ShaderStage::Fragment {
            format!("textureOffset({name}, {coordinate}, {offset})")
        } else {
            format!("textureLodOffset({name}, {coordinate}, 0.0, {offset})")
        })
    }

    /// The integer pixel position in the texture that goes by `uniform`, with the array slice or
    /// cube face as a third lane.
    fn pixel(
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
                    ResourceKind::Texture2DSamples => self.level(arguments, next)?,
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
        if !self.helpers.contains(CUBE_DIRECTION) {
            self.helpers.insert_str(0, CUBE_DIRECTION);
        }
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
        let color = arguments.first().ok_or_else(|| "'write' needs a color".to_string())?;
        let (color, shape) = self.value_of(color)?;
        let color = convert(color, &shape, &Shape::Vector(texture.sample, 4))?;
        let (position, _) = self.pixel(texture, name, arguments, 1)?;
        Ok(Term::Nothing(format!("imageStore({name}, {position}, {color})")))
    }

    fn size(
        &mut self,
        name: &str,
        texture: &TextureShape,
        axis: &str,
        arguments: &[MslExpression],
    ) -> Result<Term, String> {
        let call = if texture.written && texture.wraps {
            format!("imageSize({name}).x * imageSize({name}).y")
        } else if texture.written {
            format!("imageSize({name}).{axis}")
        } else {
            let level = match arguments.first() {
                Some(level) => self.value_as(level, &Shape::Scalar(Scalar::Int))?,
                None => "0".to_string(),
            };
            let name = self.note_sampling(name, false);
            match texture.kind {
                ResourceKind::Texture2DSamples => format!("textureSize({name}).{axis}"),
                // A buffer's pixels go on row after row.
                _ if texture.wraps => format!("textureSize({name}, 0).x * textureSize({name}, 0).y"),
                _ => format!("textureSize({name}, {level}).{axis}"),
            }
        };
        Ok(Term::value(format!("uint({call})"), Shape::Scalar(Scalar::Uint)))
    }
}
