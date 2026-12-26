//! Value shapes shared by the AIR and MSL translators, with their Metal sizes and GLSL ES names.
//!
//! Used by the `air_*` and `msl_*` modules to name GLSL types, lay out buffer structs the way Metal
//! does, and pick legal identifiers, literals and shader headers. Uses `ResourceKind` and
//! `ShaderStage` from the parent module.
//!
//! Main parts, in order: reserved GLSL words, `Scalar`, `Shape` and `StructShape`, the texture
//! description, and helpers for headers, struct declarations, identifiers and literals.

use std::fmt::Write as _;
use std::rc::Rc;

use super::{ResourceKind, ShaderStage, GROUP_SIZE_LINE};

/// GLSL keywords and built-in names that a Metal shader may freely use for its own things.
const RESERVED_WORDS: &str = "attribute const uniform varying buffer shared coherent volatile restrict \
    readonly writeonly atomic_uint layout centroid flat smooth noperspective patch sample break continue \
    do for while switch case default if else subroutine in out inout float double int void bool true \
    false invariant precise discard return mat2 mat3 mat4 vec2 vec3 vec4 ivec2 ivec3 ivec4 bvec2 bvec3 \
    bvec4 dvec2 dvec3 dvec4 uint uvec2 uvec3 uvec4 lowp mediump highp precision sampler1D sampler2D \
    sampler3D samplerCube struct common partition active asm class union enum typedef template this \
    resource goto inline noinline public static extern external interface long short half fixed \
    unsigned superp input output hvec2 hvec3 hvec4 fvec2 fvec3 fvec4 filter sizeof cast namespace using \
    texture textureLod textureGrad textureOffset texelFetch textureSize mix mod min max clamp abs sign \
    floor ceil fract sin cos tan pow exp log exp2 log2 sqrt inversesqrt length distance dot cross \
    normalize reflect refract faceforward step smoothstep all any not round trunc roundEven atan asin \
    acos radians degrees transpose inverse determinant isnan isinf equal notEqual lessThan \
    lessThanEqual greaterThan greaterThanEqual dFdx dFdy fwidth barrier main \
    first_instance first_vertex set_up_constants";

const SAMPLER_TYPES: &[&str] = &[
    "sampler2D",
    "samplerCube",
    "sampler3D",
    "sampler2DArray",
    "sampler2DShadow",
    "samplerCubeShadow",
    "sampler2DArrayShadow",
    "isampler2D",
    "isamplerCube",
    "isampler3D",
    "isampler2DArray",
    "usampler2D",
    "usamplerCube",
    "usampler3D",
    "usampler2DArray",
];

const IMAGE_TYPES: &[&str] = &["image2D", "image3D", "imageCube", "image2DArray"];

/// One scalar kind of Metal; its GLSL form is `bool`, `int`, `uint` or `float`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scalar {
    Bool,
    Char,
    Uchar,
    Short,
    Ushort,
    Int,
    Uint,
    Half,
    Float,
}

impl Scalar {
    /// Bytes one value of this kind takes in a Metal buffer.
    pub(crate) fn size(self) -> u64 {
        match self {
            Self::Bool | Self::Char | Self::Uchar => 1,
            Self::Short | Self::Ushort | Self::Half => 2,
            Self::Int | Self::Uint | Self::Float => 4,
        }
    }

    pub(crate) fn is_float(self) -> bool {
        matches!(self, Self::Half | Self::Float)
    }

    pub(crate) fn is_unsigned(self) -> bool {
        matches!(self, Self::Uchar | Self::Ushort | Self::Uint)
    }

    pub(crate) fn glsl(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Char | Self::Short | Self::Int => "int",
            Self::Uchar | Self::Ushort | Self::Uint => "uint",
            Self::Half | Self::Float => "float",
        }
    }

    fn vector_prefix(self) -> &'static str {
        match self.glsl() {
            "bool" => "b",
            "int" => "i",
            "uint" => "u",
            _ => "",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "bool" => Self::Bool,
            "char" | "int8_t" => Self::Char,
            "uchar" | "uint8_t" => Self::Uchar,
            "short" | "int16_t" => Self::Short,
            "ushort" | "uint16_t" => Self::Ushort,
            "int" | "int32_t" => Self::Int,
            "uint" | "uint32_t" | "size_t" => Self::Uint,
            "half" => Self::Half,
            "float" => Self::Float,
            _ => return None,
        })
    }
}

/// A struct with its GLSL name and fields, in declaration order.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct StructShape {
    pub(crate) name: String,
    pub(crate) fields: Vec<(String, Shape)>,
    pub(crate) packed: bool,
}

/// The shape of one shader value, as laid out by Metal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    Scalar(Scalar),
    Vector(Scalar, u32),
    /// A `packed_*` vector: no padding and only the alignment of one lane.
    Packed(Scalar, u32),
    /// Element kind, column count and row count.
    Matrix(Scalar, u32, u32),
    Array(Box<Shape>, u32),
    Struct(Rc<StructShape>),
}

impl Shape {
    /// A scalar for one lane, otherwise a vector.
    pub(crate) fn of(base: Scalar, lanes: u32) -> Self {
        if lanes <= 1 {
            Self::Scalar(base)
        } else {
            Self::Vector(base, lanes.min(4))
        }
    }

    /// Parses a Metal (or `simd`) scalar, vector or matrix type name.
    pub(crate) fn parse(name: &str) -> Option<Self> {
        let mut name = name.trim();
        for prefix in [
            "metal::",
            "simd::",
            "simd_",
            "vector_",
            "matrix_",
            "fast::",
            "precise::",
        ] {
            name = name.strip_prefix(prefix).unwrap_or(name);
        }
        let (name, packed) = match name.strip_prefix("packed_") {
            Some(rest) => (rest, true),
            None => (name, false),
        };
        if let Some(scalar) = Scalar::parse(name) {
            return Some(Self::Scalar(scalar));
        }
        let lanes_of = |text: &str| text.parse::<u32>().ok().filter(|lanes| (2..=4).contains(lanes));
        if let Some((left, rows)) = name.rsplit_once('x') {
            let rows = lanes_of(rows)?;
            let split = left.len().checked_sub(1)?;
            let columns = lanes_of(left.get(split..)?)?;
            let element = Scalar::parse(left.get(..split)?).filter(|scalar| scalar.is_float())?;
            return Some(Self::Matrix(element, columns, rows));
        }
        let split = name.len().checked_sub(1)?;
        let lanes = lanes_of(name.get(split..)?)?;
        let base = Scalar::parse(name.get(..split)?)?;
        Some(if packed {
            Self::Packed(base, lanes)
        } else {
            Self::Vector(base, lanes)
        })
    }

    /// The scalar kind of a scalar or vector.
    pub(crate) fn base(&self) -> Option<Scalar> {
        match self {
            Self::Scalar(base) | Self::Vector(base, _) | Self::Packed(base, _) => Some(*base),
            _ => None,
        }
    }

    pub(crate) fn lanes(&self) -> u32 {
        match self {
            Self::Vector(_, lanes) | Self::Packed(_, lanes) => *lanes,
            _ => 1,
        }
    }

    pub(crate) fn alignment(&self) -> u64 {
        match self {
            Self::Scalar(scalar) | Self::Packed(scalar, _) => scalar.size(),
            Self::Vector(scalar, lanes) => scalar.size() * vector_slots(*lanes),
            Self::Matrix(scalar, _, rows) => scalar.size() * vector_slots(*rows),
            Self::Array(element, _) => element.alignment(),
            Self::Struct(shape) if shape.packed => 1,
            Self::Struct(shape) => shape
                .fields
                .iter()
                .map(|(_, field)| field.alignment())
                .max()
                .unwrap_or(1),
        }
    }

    pub(crate) fn size(&self) -> u64 {
        match self {
            Self::Scalar(scalar) => scalar.size(),
            Self::Vector(scalar, lanes) => scalar.size() * vector_slots(*lanes),
            Self::Packed(scalar, lanes) => scalar.size() * u64::from(*lanes),
            Self::Matrix(_, columns, _) => self.alignment() * u64::from(*columns),
            Self::Array(element, count) => element.stride().saturating_mul(u64::from(*count)),
            Self::Struct(shape) => {
                let end = shape.fields.iter().fold(0u64, |offset, (_, field)| {
                    let aligned = if shape.packed {
                        offset
                    } else {
                        offset.next_multiple_of(field.alignment())
                    };
                    aligned.saturating_add(field.size())
                });
                end.next_multiple_of(self.alignment())
            }
        }
    }

    /// Distance between neighbouring array elements of this shape.
    pub(crate) fn stride(&self) -> u64 {
        self.size().next_multiple_of(self.alignment())
    }

    /// Byte offset of each struct field.
    pub(crate) fn field_offsets(shape: &StructShape) -> Vec<u64> {
        let mut offset = 0u64;
        shape
            .fields
            .iter()
            .map(|(_, field)| {
                if !shape.packed {
                    offset = offset.next_multiple_of(field.alignment());
                }
                let start = offset;
                offset = offset.saturating_add(field.size());
                start
            })
            .collect()
    }

    /// The GLSL type name, also usable as a constructor.
    pub(crate) fn glsl(&self) -> String {
        match self {
            Self::Scalar(scalar) => scalar.glsl().to_string(),
            Self::Vector(scalar, lanes) | Self::Packed(scalar, lanes) => {
                format!("{}vec{lanes}", scalar.vector_prefix())
            }
            Self::Matrix(_, columns, rows) if columns == rows => format!("mat{columns}"),
            Self::Matrix(_, columns, rows) => format!("mat{columns}x{rows}"),
            // The outermost length comes first, as in `float[2][3]`.
            Self::Array(element, count) => match element.glsl().split_once('[') {
                Some((inner, lengths)) => format!("{inner}[{count}][{lengths}"),
                None => format!("{}[{count}]", element.glsl()),
            },
            Self::Struct(shape) => shape.name.clone(),
        }
    }

    /// A GLSL declaration of `name` with this shape, without the semicolon.
    pub(crate) fn declare(&self, name: &str) -> String {
        match self {
            Self::Array(..) => {
                let glsl = self.glsl();
                let (inner, lengths) = glsl.split_once('[').unwrap_or((&glsl, "]"));
                format!("{inner} {name}[{lengths}")
            }
            _ => format!("{} {name}", self.glsl()),
        }
    }

    /// A GLSL expression for the all-zero value of this shape.
    pub(crate) fn zero(&self) -> String {
        match self {
            Self::Scalar(scalar) => match scalar.glsl() {
                "bool" => "false".to_string(),
                "int" => "0".to_string(),
                "uint" => "0u".to_string(),
                _ => "0.0".to_string(),
            },
            Self::Vector(..) | Self::Packed(..) => format!("{}(0)", self.glsl()),
            Self::Matrix(..) => format!("{}(0.0)", self.glsl()),
            Self::Array(element, count) => {
                let items = vec![element.zero(); *count as usize];
                format!("{}({})", self.glsl(), items.join(", "))
            }
            Self::Struct(shape) => {
                let items: Vec<String> = shape.fields.iter().map(|(_, field)| field.zero()).collect();
                format!("{}({})", shape.name, items.join(", "))
            }
        }
    }
}

/// What a Metal texture type declares.
#[derive(Clone, Debug)]
pub(crate) struct TextureShape {
    pub(crate) kind: ResourceKind,
    pub(crate) sample: Scalar,
    pub(crate) depth: bool,
    pub(crate) written: bool,
    pub(crate) read_write: bool,
}

impl TextureShape {
    /// Parses a texture type such as `texture2d` with its template arguments.
    pub(crate) fn parse(name: &str, template_arguments: &[String]) -> Option<Self> {
        let name = name.trim().strip_prefix("metal::").unwrap_or(name.trim());
        let (kind, depth) = match name {
            "texture2d" => (ResourceKind::Texture2D, false),
            "texturecube" => (ResourceKind::TextureCube, false),
            "texture3d" => (ResourceKind::Texture3D, false),
            "texture2d_array" => (ResourceKind::Texture2DArray, false),
            "texturecube_array" => (ResourceKind::TextureCubeArray, false),
            "depthcube_array" => (ResourceKind::TextureCubeArray, true),
            "depth2d" => (ResourceKind::Texture2D, true),
            "depthcube" => (ResourceKind::TextureCube, true),
            "texture2d_ms" => (ResourceKind::Texture2DSamples, false),
            "depth2d_ms" => (ResourceKind::Texture2DSamples, true),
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
        })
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
        matches!(self.kind, ResourceKind::Texture2DArray | ResourceKind::TextureCubeArray)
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
    pub(crate) fn parameter(&self, name: &str, shadow: bool) -> String {
        let access = if self.written { "writeonly " } else { "" };
        format!("{access}highp {} {name}", self.glsl_type(shadow))
    }

    /// The uniform declaration; `shadow` is set when the shader compares depths with it.
    pub(crate) fn declare(&self, name: &str, shadow: bool, binding: u32) -> String {
        let kind = self.glsl_type(shadow);
        if self.written {
            // Metal picks the pixel format when the game runs; 8-bit color is the usual one.
            let format = match self.sample.glsl() {
                "int" => "rgba8i",
                "uint" => "rgba8ui",
                _ => "rgba8",
            };
            return format!("layout({format}, binding = {binding}) writeonly uniform highp {kind} {name};");
        }
        format!("uniform highp {kind} {name};")
    }
}

/// The version line, default precisions and compute group size that start every shader.
pub(crate) fn header(stage: ShaderStage) -> String {
    let compute = stage == ShaderStage::Compute;
    let version = if compute { "310 es" } else { "300 es" };
    let mut output = format!("#version {version}\nprecision highp float;\nprecision highp int;\n");
    for sampler in SAMPLER_TYPES {
        let _ = writeln!(output, "precision highp {sampler};");
    }
    if compute {
        for image in IMAGE_TYPES {
            let _ = writeln!(
                output,
                "precision highp {image};\nprecision highp i{image};\nprecision highp u{image};"
            );
        }
        let _ = writeln!(output, "{GROUP_SIZE_LINE}");
    }
    output.push('\n');
    output
}

/// What a text says that GLSL ES 3.10 knows only with an extension.
const EXTENSIONS: [(&str, &str); 7] = [
    (" inout ", "GL_EXT_shader_framebuffer_fetch"),
    ("gl_SampleID", "GL_OES_sample_variables"),
    ("gl_SampleMask", "GL_OES_sample_variables"),
    ("gl_ClipDistance", "GL_EXT_clip_cull_distance"),
    ("gl_PrimitiveID", "GL_OES_geometry_shader"),
    ("samplerCubeArray", "GL_EXT_texture_cube_map_array"),
    ("imageAtomic", "GL_OES_shader_image_atomic"),
];

/// Asks for the extensions a finished shader needs.
pub(crate) fn with_extensions(source: String) -> String {
    let (version, rest) = source.split_once('\n').unwrap_or((&source, ""));
    let mut lines = String::new();
    for (word, extension) in EXTENSIONS {
        // Only a declared output is `inout` right after its place.
        let is_used = match word {
            " inout " => rest.contains(") inout "),
            _ => rest.contains(word),
        };
        let line = format!("#extension {extension} : require\n");
        if is_used && !lines.contains(&line) {
            lines.push_str(&line);
        }
    }
    format!("{version}\n{lines}{rest}")
}

/// The short prefix that keeps one stage's uniform names apart from another's.
pub(crate) fn stage_prefix(stage: ShaderStage) -> &'static str {
    match stage {
        ShaderStage::Vertex => "vs",
        ShaderStage::Fragment => "fs",
        ShaderStage::Compute => "cs",
    }
}

/// The GLSL `struct` declaration of a struct shape.
pub(crate) fn struct_declaration(shape: &StructShape) -> String {
    let mut output = format!("struct {} {{\n", shape.name);
    for (name, field) in &shape.fields {
        let _ = writeln!(output, "    {};", field.declare(name));
    }
    output.push_str("};\n");
    output
}

/// Turns any Metal or LLVM name into an identifier GLSL accepts.
pub(crate) fn identifier(raw: &str) -> String {
    let mut output: String = raw
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .collect();
    if output.is_empty() || output.starts_with(|character: char| character.is_ascii_digit()) {
        output.insert(0, 'v');
    }
    if output.starts_with("gl_") || RESERVED_WORDS.split_whitespace().any(|word| word == output) {
        output.insert_str(0, "m_");
    }
    // GLSL reserves every name that holds two underscores in a row.
    while output.contains("__") {
        output = output.replace("__", "_");
    }
    output
}

/// A GLSL literal for a 32-bit float, keeping every bit of precision.
pub(crate) fn float_literal(value: f32) -> String {
    if value.is_finite() {
        format!("{value:?}")
    } else {
        format!("intBitsToFloat({})", int_literal(value.to_bits() as i32))
    }
}

/// A GLSL literal for a 32-bit signed integer.
pub(crate) fn int_literal(value: i32) -> String {
    if value == i32::MIN {
        "(-2147483647 - 1)".to_string()
    } else {
        value.to_string()
    }
}

/// Three-lane vectors occupy four lanes in Metal buffers.
fn vector_slots(lanes: u32) -> u64 {
    u64::from(if lanes == 3 { 4 } else { lanes })
}
