//! Metal texture types as GLSL ES: sampler and image types, places in them, and declarations.
//!
//! Used by both translators through `glsl_shapes`, which names `TextureShape` for them. Metal's 1D
//! and buffer textures are rows of a 2D one. Uses `glsl_shapes` and the parent's `ResourceKind`.
//!
//! Main parts, in order: `TextureShape`, the second names a texture may need, and `CUBE_DIRECTION`.

use super::glsl_shapes::{identifier, stage_prefix, Scalar, PIXEL_SAMPLER};
use super::{ResourceKind, SamplerChoice, ShaderStage, FIXED_SAMPLER_COUNTS_PIXELS};

/// What a Metal texture type declares.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TextureShape {
    pub(crate) kind: ResourceKind,
    pub(crate) sample: Scalar,
    pub(crate) depth: bool,
    pub(crate) written: bool,
    pub(crate) read_write: bool,
    /// Metal's 1D and buffer textures, which are kept as rows of pixels.
    pub(crate) one_row: bool,
    /// A buffer texture can be longer than a row may be, and goes on in the next.
    pub(crate) wraps: bool,
}

impl TextureShape {
    /// Parses a texture type such as `texture2d` with its template arguments.
    pub(crate) fn parse(name: &str, template_arguments: &[String]) -> Option<Self> {
        let name = name.trim().strip_prefix("metal::").unwrap_or(name.trim());
        let one_row = name.starts_with("texture1d") || name == "texture_buffer";
        let wraps = name == "texture_buffer";
        let (kind, depth) = match name {
            "texture2d" | "texture1d" | "texture_buffer" => (ResourceKind::Texture2D, false),
            "texturecube" => (ResourceKind::TextureCube, false),
            "texture3d" => (ResourceKind::Texture3D, false),
            "texture2d_array" | "texture1d_array" => (ResourceKind::Texture2DArray, false),
            "texturecube_array" => (ResourceKind::TextureCubeArray, false),
            "depthcube_array" => (ResourceKind::TextureCubeArray, true),
            "depth2d" => (ResourceKind::Texture2D, true),
            "depthcube" => (ResourceKind::TextureCube, true),
            "texture2d_ms" => (ResourceKind::Texture2DSamples, false),
            "depth2d_ms" => (ResourceKind::Texture2DSamples, true),
            "texture2d_ms_array" => (ResourceKind::Texture2DSamplesArray, false),
            "depth2d_ms_array" => (ResourceKind::Texture2DSamplesArray, true),
            "depth2d_array" => (ResourceKind::Texture2DArray, true),
            _ => return None,
        };
        let sample = template_arguments.first().and_then(|first| Scalar::parse(first.trim()));
        let access = template_arguments.get(1).map(|text| text.trim()).unwrap_or_default();
        Some(Self {
            kind,
            sample: sample.unwrap_or(Scalar::Float),
            depth,
            written: access.ends_with("write"),
            read_write: access.ends_with("read_write"),
            one_row,
            wraps,
        })
    }

    /// How many lanes of a place in the texture the shader names itself.
    pub(crate) fn given_lanes(&self) -> u32 {
        match self.one_row {
            true => 1,
            false => self.coordinate_lanes(),
        }
    }

    /// The same for a whole-pixel place, which names a cube's face on its own.
    pub(crate) fn place_lanes(&self) -> u32 {
        match self.has_faces() {
            true => 2,
            false => self.given_lanes(),
        }
    }

    /// A sampling coordinate as GLSL wants it: a row is sampled along its middle.
    pub(crate) fn point(&self, coordinate: &str) -> String {
        match self.one_row {
            true => format!("vec2({coordinate}, 0.5)"),
            false => coordinate.to_string(),
        }
    }

    /// A whole-pixel place as GLSL wants it, in the texture that goes by `uniform`.
    pub(crate) fn pixel(&self, place: &str, uniform: &str) -> String {
        if !self.one_row {
            return place.to_string();
        }
        if !self.wraps {
            return format!("ivec2(int({place}), 0)");
        }
        let width = match self.written {
            true => format!("imageSize({uniform}).x"),
            false => format!("textureSize({uniform}, 0).x"),
        };
        format!("ivec2(int({place}) % {width}, int({place}) / {width})")
    }

    /// Whether Metal names a face of a cube along with a pixel.
    pub(crate) fn has_faces(&self) -> bool {
        matches!(self.kind, ResourceKind::TextureCube | ResourceKind::TextureCubeArray)
    }

    /// Reads one pixel of a cube face, which GLSL can only do by looking right at it.
    ///
    /// The shader needs [`CUBE_DIRECTION`].
    pub(crate) fn cube_read(&self, uniform: &str, place: &str, face: &str, layer: &str, level: &str) -> String {
        let middle = format!("(vec2({place}) + 0.5) / vec2(textureSize({uniform}, int({level})).xy)");
        let direction = format!("metal_cube_direction({middle}, int({face}))");
        match self.kind {
            ResourceKind::TextureCubeArray => {
                format!("textureLod({uniform}, vec4({direction}, float({layer})), float({level}))")
            }
            _ => format!("textureLod({uniform}, {direction}, float({level}))"),
        }
    }

    /// Number of lanes in a sampling coordinate (without any array slice).
    pub(crate) fn coordinate_lanes(&self) -> u32 {
        match self.kind {
            ResourceKind::TextureCube | ResourceKind::TextureCubeArray | ResourceKind::Texture3D => 3,
            _ => 2,
        }
    }

    /// Whether a slice is named after the coordinate.
    pub(crate) fn has_slices(&self) -> bool {
        matches!(
            self.kind,
            ResourceKind::Texture2DArray | ResourceKind::TextureCubeArray | ResourceKind::Texture2DSamplesArray
        )
    }

    /// A coordinate with its slice, as the one longer coordinate GLSL wants.
    pub(crate) fn with_slice(&self, coordinate: &str, slice: &str) -> String {
        format!("vec{}({coordinate}, {slice})", self.coordinate_lanes() + 1)
    }

    /// The arguments of a comparison: the depth goes last in the coordinate, unless that is full.
    pub(crate) fn with_reference(&self, coordinate: &str, reference: &str) -> String {
        match self.coordinate_lanes() + u32::from(self.has_slices()) {
            4 => format!("{coordinate}, {reference}"),
            lanes => format!("vec{}({coordinate}, {reference})", lanes + 1),
        }
    }

    /// The coordinate as the lookup's sampler counts it. A sampler written in the shader says so
    /// itself; of one the game binds, a uniform the drawing side sets says whether it counts
    /// pixels, which Metal allows for two-dimensional textures.
    pub(crate) fn coordinate_counted(
        &self,
        coordinate: String,
        uniform: &str,
        sampler: SamplerChoice,
        stage: ShaderStage,
    ) -> String {
        match sampler {
            SamplerChoice::Fixed(settings) if settings & FIXED_SAMPLER_COUNTS_PIXELS != 0 => {
                self.coordinate_from_pixels(&coordinate, uniform)
            }
            SamplerChoice::Slot(slot)
                if matches!(self.kind, ResourceKind::Texture2D | ResourceKind::Texture2DArray) =>
            {
                let flag = format!("{}{PIXEL_SAMPLER}{slot}", stage_prefix(stage));
                format!("({coordinate}) / mix(vec2(1.0), vec2(textureSize({uniform}, 0).xy), {flag})")
            }
            _ => coordinate,
        }
    }

    /// A coordinate counted in pixels of `uniform`, as the 0-to-1 coordinate GLSL wants.
    pub(crate) fn coordinate_from_pixels(&self, coordinate: &str, uniform: &str) -> String {
        match self.kind {
            ResourceKind::Texture3D => format!("({coordinate}) / vec3(textureSize({uniform}, 0))"),
            _ => format!("({coordinate}) / vec2(textureSize({uniform}, 0).xy)"),
        }
    }

    /// The GLSL type name; `shadow` is set when the shader compares depths with it.
    fn glsl_type(&self, shadow: bool) -> String {
        let dimension = match self.kind {
            ResourceKind::TextureCube => "Cube",
            ResourceKind::Texture3D => "3D",
            ResourceKind::Texture2DArray => "2DArray",
            ResourceKind::TextureCubeArray => "CubeArray",
            ResourceKind::Texture2DSamples => "2DMS",
            ResourceKind::Texture2DSamplesArray => "2DMSArray",
            _ => "2D",
        };
        let prefix = match self.sample.glsl() {
            "int" => "i",
            "uint" => "u",
            _ => "",
        };
        if self.written {
            return format!("{prefix}image{dimension}");
        }
        let suffix = if shadow { "Shadow" } else { "" };
        format!("{prefix}sampler{dimension}{suffix}")
    }

    /// The function argument that receives such a texture; arguments take no `layout`.
    ///
    /// One that is read and written is handed over twice, once for each way.
    pub(crate) fn parameter(&self, name: &str, shadow: bool) -> String {
        let kind = self.glsl_type(shadow);
        if !self.written {
            return format!("highp {kind} {name}");
        }
        if !self.read_write {
            return format!("writeonly highp {kind} {name}");
        }
        let read = read_name(name);
        format!("coherent writeonly highp {kind} {name}, coherent readonly highp {kind} {read}")
    }

    /// The uniform declaration; `shadow` is set when the shader compares depths with it.
    pub(crate) fn declare(&self, name: &str, shadow: bool, binding: u32) -> String {
        let kind = self.glsl_type(shadow);
        if self.written {
            let coherent = if self.read_write { "coherent " } else { "" };
            let format = self.usual_format();
            return format!("layout({format}, binding = {binding}) {coherent}writeonly uniform highp {kind} {name};");
        }
        format!("uniform highp {kind} {name};")
    }

    /// The declaration that reads a texture the shader also writes.
    pub(crate) fn declare_read(&self, name: &str, binding: u32) -> String {
        let (kind, format) = (self.glsl_type(false), self.usual_format());
        format!("layout({format}, binding = {binding}) coherent readonly uniform highp {kind} {name};")
    }

    /// The declaration for an image used with `imageAtomic*` (requires 32-bit single-channel format
    /// and neither `readonly` nor `writeonly` in GLSL ES 3.10).
    pub(crate) fn declare_atomic(&self, name: &str, binding: u32) -> String {
        let kind = self.glsl_type(false);
        let format = match self.sample.glsl() {
            "int" => "r32i",
            "uint" => "r32ui",
            _ => "r32f",
        };
        format!("layout({format}, binding = {binding}) coherent uniform highp {kind} {name};")
    }

    /// Metal picks the pixel format when the game runs; 8-bit color is the usual one.
    fn usual_format(&self) -> &'static str {
        match self.sample.glsl() {
            "int" => "rgba8i",
            "uint" => "rgba8ui",
            _ => "rgba8",
        }
    }
}

/// The GLSL name that reads the texture `name` while it is also written.
pub(crate) fn read_name(name: &str) -> String {
    identifier(&format!("{name}_read"))
}

/// The GLSL name of the uniform that compares depths with the texture `name`.
pub(crate) fn compared_name(name: &str) -> String {
    identifier(&format!("{name}_compared"))
}

/// The uniform that holds how many levels the texture `name` has, or for one with several samples per
/// pixel how many samples. GLSL ES can ask for neither, so the backend sets it.
pub(crate) fn count_name(name: &str, kind: &ResourceKind) -> String {
    let counted = match kind {
        ResourceKind::Texture2DSamples | ResourceKind::Texture2DSamplesArray => "samples",
        _ => "levels",
    };
    identifier(&format!("{name}_{counted}"))
}

/// The way from a cube's middle to a place on one of its faces, both counted from 0 to 1.
pub(crate) const CUBE_DIRECTION: &str = "vec3 metal_cube_direction(vec2 place, int face) {
    vec2 across = place * 2.0 - 1.0;
    if (face == 0) return vec3(1.0, -across.y, -across.x);
    if (face == 1) return vec3(-1.0, -across.y, across.x);
    if (face == 2) return vec3(across.x, 1.0, across.y);
    if (face == 3) return vec3(across.x, -1.0, -across.y);
    if (face == 4) return vec3(across.x, -across.y, 1.0);
    return vec3(-across.x, -across.y, -1.0);
}

";

/// The first image unit of vertex functions, so that they and fragment functions do not collide.
pub(crate) const VERTEX_IMAGE_UNITS_FROM: u32 = 4;
