//! MSL texture methods that ask about a texture: its sizes, levels, samples and level of detail.
//!
//! Used by `msl_textures.rs` and, for textures handed to a helper, by `msl_helper_dispatch.rs`.
//! GLSL ES cannot ask a texture for its number of levels or samples, so the backend puts that number
//! in a uniform when it binds the texture. Uses `msl_scope`, `glsl_shapes` and `glsl_textures`.
//!
//! Main parts, in order: `size`, `count`, `count_uniform`, `level_of_detail`.

use super::glsl_shapes::{Scalar, Shape, TextureShape};
use super::glsl_textures::count_name;
use super::msl_scope::{Term, Translator};
use super::msl_types::MslExpression;
use super::{ResourceKind, ShaderStage};

impl Translator<'_> {
    /// `get_width`, `get_height`, `get_depth` and `get_array_size`.
    pub(super) fn size(
        &mut self,
        name: &str,
        texture: &TextureShape,
        axis: &str,
        arguments: &[MslExpression],
    ) -> Result<Term, String> {
        let call = if texture.written && texture.wraps {
            self.mark_texture_used(name);
            format!("imageSize({name}).x * imageSize({name}).y")
        } else if texture.written {
            self.mark_texture_used(name);
            format!("imageSize({name}).{axis}")
        } else {
            let level = match arguments.first() {
                Some(level) => self.value_as(level, &Shape::Scalar(Scalar::Int))?,
                None => "0".to_string(),
            };
            let name = self.note_sampling(name, false);
            match texture.kind {
                ResourceKind::Texture2DSamples | ResourceKind::Texture2DSamplesArray => {
                    format!("textureSize({name}).{axis}")
                }
                // A buffer's pixels go on row after row.
                _ if texture.wraps => format!("textureSize({name}, 0).x * textureSize({name}, 0).y"),
                _ => format!("textureSize({name}, {level}).{axis}"),
            }
        };
        Ok(Term::value(format!("uint({call})"), Shape::Scalar(Scalar::Uint)))
    }

    /// `get_num_mip_levels`, or for a texture with several samples per pixel `get_num_samples`.
    pub(super) fn count(&mut self, name: &str, texture: &TextureShape, method: &str) -> Result<Term, String> {
        let several = matches!(
            texture.kind,
            ResourceKind::Texture2DSamples | ResourceKind::Texture2DSamplesArray
        );
        if several != (method == "get_num_samples") {
            return Err(format!("this texture has no '{method}'"));
        }
        let number = self.count_uniform(name, texture);
        Ok(Term::value(format!("uint({number})"), Shape::Scalar(Scalar::Uint)))
    }

    /// The GLSL name that holds the levels or samples of the texture that goes by `name`: a uniform,
    /// or inside a helper that was handed the texture, a number handed along with it.
    pub(super) fn count_uniform(&mut self, name: &str, texture: &TextureShape) -> String {
        let counted = count_name(name, &texture.kind);
        if self.texture_source(name) == name {
            self.counted_textures.insert(counted.clone());
        } else {
            self.counted_parameters.insert(name.to_string());
        }
        // The backend finds the number's place by way of the texture, so that has to be declared too.
        if texture.written {
            self.mark_texture_used(name);
        } else {
            self.note_sampling(name, false);
        }
        counted
    }

    /// `calculate_clamped_lod(sampler, coordinate)` and `calculate_unclamped_lod`, worked out from how
    /// fast the coordinate changes from pixel to pixel.
    pub(super) fn level_of_detail(
        &mut self,
        name: &str,
        texture: &TextureShape,
        method: &str,
        arguments: &[MslExpression],
    ) -> Result<Term, String> {
        let flat = matches!(
            texture.kind,
            ResourceKind::Texture2D | ResourceKind::Texture2DArray | ResourceKind::Texture3D
        );
        if self.stage != ShaderStage::Fragment || texture.written || !flat {
            return Err(format!("texture method '{method}' is not supported here"));
        }
        let lanes = texture.coordinate_lanes();
        let coordinate =
            texture.point(&self.argument(arguments, 1, &Shape::of(Scalar::Float, texture.given_lanes()))?);
        let uniform = self.note_sampling(name, false);
        let axes = if lanes == 3 { "xyz" } else { "xy" };
        let place = self.temporary();
        self.pending.push(format!(
            "vec{lanes} {place} = {coordinate} * vec{lanes}(textureSize({uniform}, 0).{axes});"
        ));
        let level = format!("(0.5 * log2(max(dot(dFdx({place}), dFdx({place})), dot(dFdy({place}), dFdy({place})))))");
        let level = if method == "calculate_clamped_lod" {
            let levels = self.count_uniform(name, texture);
            format!("clamp({level}, 0.0, float({levels} - 1))")
        } else {
            level
        };
        Ok(Term::value(level, Shape::Scalar(Scalar::Float)))
    }
}
