//! MSL texture methods (`sample`, `read`, `write`, sizes) as GLSL ES texture functions.
//!
//! Used by `msl_expressions.rs` for every method call. A method or option GLSL ES lacks is an
//! error. Uses `msl_scope`, `msl_types` and `glsl_shapes`.
//!
//! Main parts, in order: `method`, then private lowerings for sampling, level options, reads,
//! writes and size queries.

use super::glsl_shapes::{Scalar, Shape, TextureShape};
use super::msl_scope::{convert, Term, Translator};
use super::msl_types::MslExpression;
use super::{ResourceKind, SamplerChoice, ShaderStage, FIXED_SAMPLER_COUNTS_PIXELS};

impl Translator<'_> {
    /// Translates `receiver.method(arguments)`, which only textures support.
    pub(crate) fn method(&mut self, receiver: Term, method: &str, arguments: &[MslExpression]) -> Result<Term, String> {
        let Term::Texture { name, texture } = receiver else {
            return Err(format!("method '{method}' is only supported on textures"));
        };
        match method {
            "sample" | "sample_compare" => self.sample(&name, &texture, method == "sample_compare", arguments),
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
    pub(crate) fn note_sampler(&mut self, texture: &str, sampler: Option<SamplerChoice>) {
        let own = self.texture_source(texture);
        let entry = self.textures.iter_mut().find(|item| item.name == own);
        if let (Some(entry), Some(_)) = (entry, sampler) {
            entry.sampler = sampler;
        }
    }

    /// Records how a declared texture is sampled, which decides its GLSL sampler type.
    fn note_sampling(&mut self, name: &str, texture: &TextureShape, compare: bool) -> Result<(), String> {
        let entry = self.textures.iter_mut().find(|item| item.name == name);
        let Some(entry) = entry else {
            // A helper's texture parameter is always an ordinary sampler.
            return if compare || texture.depth {
                Err("depth textures passed to functions are not supported".to_string())
            } else {
                Ok(())
            };
        };
        entry.compared |= compare;
        entry.sampled |= !compare;
        if entry.compared && entry.sampled {
            return Err("one texture both sampled and depth-compared is not supported".to_string());
        }
        Ok(())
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
        self.note_sampling(name, texture, compare)?;
        let sampler = arguments.first().and_then(|argument| self.sampler_named(argument));
        self.note_sampler(name, sampler);
        let lanes = texture.coordinate_lanes();
        let float = Shape::Scalar(Scalar::Float);
        // Argument 0 is the sampler, whose state OpenGL keeps with the texture.
        let mut coordinate = self.argument(arguments, 1, &Shape::of(Scalar::Float, lanes))?;
        if matches!(sampler, Some(SamplerChoice::Fixed(settings)) if settings & FIXED_SAMPLER_COUNTS_PIXELS != 0) {
            coordinate = texture.coordinate_from_pixels(&coordinate, name);
        }
        let mut next = 2;
        let mut coordinate_lanes = lanes;
        if texture.kind == ResourceKind::Texture2DArray {
            let slice = self.argument(arguments, next, &float)?;
            coordinate_lanes += 1;
            coordinate = format!("vec{coordinate_lanes}({coordinate}, {slice})");
            next += 1;
        }
        if compare {
            let reference = self.argument(arguments, next, &float)?;
            coordinate_lanes += 1;
            coordinate = format!("vec{coordinate_lanes}({coordinate}, {reference})");
            next += 1;
        }

        let fragment = self.stage == ShaderStage::Fragment;
        let call = match arguments.get(next) {
            // Only fragment shaders choose a mip level on their own.
            None if fragment => format!("texture({name}, {coordinate})"),
            None if compare && texture.kind != ResourceKind::Texture2D => {
                return Err("depth comparison of this texture outside fragment shaders".to_string())
            }
            None => format!("textureLod({name}, {coordinate}, 0.0)"),
            Some(option) => self.sample_option(name, &coordinate, lanes, option)?,
        };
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

    fn sample_option(
        &mut self,
        name: &str,
        coordinate: &str,
        lanes: u32,
        option: &MslExpression,
    ) -> Result<String, String> {
        let float = Shape::Scalar(Scalar::Float);
        if let MslExpression::Call { callee, arguments } = option {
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

    /// The integer pixel position, with the array slice as a third lane.
    fn pixel(
        &mut self,
        texture: &TextureShape,
        arguments: &[MslExpression],
        first: usize,
    ) -> Result<(String, usize), String> {
        if texture.kind == ResourceKind::TextureCube {
            return Err("reading or writing cube texture pixels is not supported".to_string());
        }
        let lanes = texture.coordinate_lanes();
        let position = self.argument(arguments, first, &Shape::of(Scalar::Int, lanes))?;
        if texture.kind != ResourceKind::Texture2DArray {
            return Ok((position, first + 1));
        }
        let slice = self.argument(arguments, first + 1, &Shape::Scalar(Scalar::Int))?;
        Ok((format!("ivec3({position}, {slice})"), first + 2))
    }

    fn read_texture(
        &mut self,
        name: &str,
        texture: &TextureShape,
        arguments: &[MslExpression],
    ) -> Result<Term, String> {
        let (position, next) = self.pixel(texture, arguments, 0)?;
        let call = if texture.written {
            return Err("reading a writable texture is not supported".to_string());
        } else {
            let level = match arguments.get(next) {
                Some(level) => self.value_as(level, &Shape::Scalar(Scalar::Int))?,
                None => "0".to_string(),
            };
            format!("texelFetch({name}, {position}, {level})")
        };
        Ok(if texture.depth {
            Term::value(format!("{call}.x"), Shape::Scalar(Scalar::Float))
        } else {
            Term::value(call, Shape::Vector(texture.sample, 4))
        })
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
        let (position, _) = self.pixel(texture, arguments, 1)?;
        Ok(Term::Nothing(format!("imageStore({name}, {position}, {color})")))
    }

    fn size(
        &mut self,
        name: &str,
        texture: &TextureShape,
        axis: &str,
        arguments: &[MslExpression],
    ) -> Result<Term, String> {
        let call = if texture.written {
            format!("imageSize({name}).{axis}")
        } else {
            let level = match arguments.first() {
                Some(level) => self.value_as(level, &Shape::Scalar(Scalar::Int))?,
                None => "0".to_string(),
            };
            format!("textureSize({name}, {level}).{axis}")
        };
        Ok(Term::value(format!("uint({call})"), Shape::Scalar(Scalar::Uint)))
    }
}
