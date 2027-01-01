//! GPU execution helpers for SceneKit `SCNProgram` and shader modifiers.
//!
//! Used by `super::{chip, technique_draw}` when a material or geometry attaches a custom Metal
//! `SCNProgram` or `SCNShaderModifierEntryPoint*` snippets.
//!
//! Uses `super::{material, math, programs, renderer, scene_names}`, `crate::apple::core_data`,
//! `crate::apple::graphics::{drawing, metal, metal_shaders}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `DrawContext`, `resolve_custom_draw` (`SCNProgram` and shader modifiers),
//! reflection-driven buffer/texture packing, and shared encoding helpers.

use super::material::{resolve_property_contents, ResolvedMaterial};
use super::math::{matrix4_invert, matrix4_multiply, matrix4_transpose, ScnMatrix4, ScnVector3, MATRIX4_IDENTITY};
use super::programs::{custom_value, invoke_buffer_binding, metal_program_parts};
use super::renderer::{DrawItem, RenderOptions, SceneItems};
use super::scene_names::{matrix_in, vector_in};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing;
use crate::apple::graphics::metal::{
    self, Covering, CustomDraw, Manner, ShaderModifiers, SolidMixing, TextureSource, MODIFIER_ARGS_SLOT,
};
use crate::apple::graphics::metal_shaders::{
    replace_names, ReflectedArgument, ReflectedArgumentKind, TranslatedFunction,
};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};

const ENTRY_GEOMETRY: &str = "SCNShaderModifierEntryPointGeometry";
const ENTRY_SURFACE: &str = "SCNShaderModifierEntryPointSurface";
const ENTRY_LIGHTING: &str = "SCNShaderModifierEntryPointLightingModel";
const ENTRY_FRAGMENT: &str = "SCNShaderModifierEntryPointFragment";
/// First fragment texture slot free after the built-in diffuse (0), layers (1..=9), and lamps (10..=12).
const FIRST_MODIFIER_TEXTURE_SLOT: usize = 13;

/// Per-frame camera, timing, and target context passed to `SCNProgram` and modifier binders.
pub(super) struct DrawContext {
    pub(super) renderer: Id,
    pub(super) view: ScnMatrix4,
    pub(super) projection: ScnMatrix4,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) time: f64,
    pub(super) ambient: [f32; 4],
    pub(super) fog_color: [f32; 4],
    pub(super) fog_params: [f32; 4],
}

impl DrawContext {
    pub(super) fn from_frame(options: &RenderOptions, items: &SceneItems, width: usize, height: usize) -> Self {
        let mut ambient = [0.0f32, 0.0, 0.0, 1.0];
        for light in &items.lights {
            if light.kind == super::camera_light::LIGHT_TYPE_AMBIENT {
                ambient[0] += light.color[0] * light.intensity;
                ambient[1] += light.color[1] * light.intensity;
                ambient[2] += light.color[2] * light.intensity;
            }
        }
        Self {
            renderer: options.renderer,
            view: items.view,
            projection: items.projection,
            width: width.max(1),
            height: height.max(1),
            time: options.time,
            ambient,
            fog_color: [options.fog.color[0], options.fog.color[1], options.fog.color[2], 1.0],
            fog_params: [
                options.fog.start_distance,
                options.fog.end_distance,
                options.fog.density_exponent,
                0.0,
            ],
        }
    }
}

/// Resolves a custom `SCNProgram` or shader-modifier pipeline and resource bindings for one draw.
pub(super) fn resolve_custom_draw(
    context: &DrawContext,
    item: &DrawItem,
    material: &ResolvedMaterial,
    mixing: SolidMixing,
    covering_of: &dyn Fn(&super::texture::SampledTexture) -> Option<Covering>,
) -> Option<CustomDraw> {
    let geometry_program = if item.geometry_id != 0 {
        property_get(item.geometry_id, "scnGeometryProgram").unwrap_or(0) as Id
    } else {
        0
    };
    let program = if material.program != 0 {
        material.program
    } else {
        geometry_program
    };
    if program != 0 {
        let shadable = if material.program != 0 {
            material.material_id
        } else {
            item.geometry_id
        };
        if let Some(custom) = build_program_draw(context, item, material, program, shadable, mixing, covering_of) {
            return Some(custom);
        }
    }
    let geometry_modifiers = if item.geometry_id != 0 {
        property_get(item.geometry_id, "scnGeometryShaderModifiers").unwrap_or(0) as Id
    } else {
        0
    };
    if material.shader_modifiers != 0 || geometry_modifiers != 0 {
        return build_modifier_draw(
            context,
            item,
            material,
            geometry_modifiers,
            material.shader_modifiers,
            covering_of,
        );
    }
    None
}

fn build_program_draw(
    context: &DrawContext,
    item: &DrawItem,
    material: &ResolvedMaterial,
    program: Id,
    shadable: Id,
    mixing: SolidMixing,
    covering_of: &dyn Fn(&super::texture::SampledTexture) -> Option<Covering>,
) -> Option<CustomDraw> {
    let (vertex_name, fragment_name, library, is_opaque) = metal_program_parts(program)?;
    let vertex = metal::function_from_library(library, &vertex_name)?;
    let fragment = metal::function_from_library(library, &fragment_name)?;
    let effective_mixing = if is_opaque { SolidMixing::Replace } else { mixing };
    let pipeline = metal::program_pipeline(
        (program, vertex_name, fragment_name, library, effective_mixing),
        &vertex,
        &fragment,
        effective_mixing,
    )
    .ok()?;
    let (vertex_buffers, vertex_textures) =
        collect_stage_bindings(&vertex, context, item, material, program, shadable, covering_of);
    let (fragment_buffers, fragment_textures) =
        collect_stage_bindings(&fragment, context, item, material, program, shadable, covering_of);
    Some(CustomDraw {
        program_pipeline: Some(pipeline),
        modifiers: None,
        vertex_buffers,
        fragment_buffers,
        vertex_textures,
        fragment_textures,
    })
}

fn collect_stage_bindings(
    function: &TranslatedFunction,
    context: &DrawContext,
    item: &DrawItem,
    material: &ResolvedMaterial,
    program: Id,
    shadable: Id,
    covering_of: &dyn Fn(&super::texture::SampledTexture) -> Option<Covering>,
) -> (Vec<(usize, Vec<u8>)>, Vec<(usize, TextureSource)>) {
    let mut buffers = Vec::new();
    let mut textures = Vec::new();
    for argument in &function.reflected_arguments {
        match argument.kind {
            ReflectedArgumentKind::Buffer => {
                if let Some(bytes) = resolve_buffer_argument(argument, context, item, material, program, shadable) {
                    buffers.push((argument.index, bytes));
                }
            }
            ReflectedArgumentKind::Texture => {
                if let Some(source) = resolve_texture_argument(&argument.name, item, material, covering_of) {
                    textures.push((argument.index, source));
                }
            }
            ReflectedArgumentKind::Sampler | ReflectedArgumentKind::ThreadgroupMemory => {}
        }
    }
    (buffers, textures)
}

fn resolve_buffer_argument(
    argument: &ReflectedArgument,
    context: &DrawContext,
    item: &DrawItem,
    material: &ResolvedMaterial,
    program: Id,
    shadable: Id,
) -> Option<Vec<u8>> {
    if let Some(bound_bytes) = invoke_buffer_binding(program, &argument.name, item.node_id, shadable, context.renderer)
    {
        if !bound_bytes.is_empty() {
            return Some(bound_bytes);
        }
    }
    if argument.name == "scn_node" || looks_like_node_buffer(argument) {
        return Some(pack_node_buffer(argument, context, item));
    }
    if argument.name == "scn_frame" || looks_like_frame_buffer(argument) {
        return Some(pack_frame_buffer(argument, context));
    }
    let owners = [material.material_id, item.geometry_id, item.node_id];
    let direct = lookup_custom_in(&owners, &argument.name);
    if direct != 0 {
        if let Some(bytes) = pack_objc_value(direct, argument.buffer_data_size) {
            return Some(bytes);
        }
    }
    if let Some(layout) = &argument.buffer_struct {
        let mut bytes = vec![0u8; layout.byte_size.max(argument.buffer_data_size).max(16)];
        let mut any = false;
        for member in &layout.members {
            let value = lookup_custom_in(&owners, &member.name);
            if value != 0 {
                if let Some(encoded) = pack_objc_value(value, 0) {
                    write_at(&mut bytes, member.offset, &encoded);
                    any = true;
                }
            }
        }
        if any {
            return Some(bytes);
        }
    }
    None
}

fn looks_like_node_buffer(argument: &ReflectedArgument) -> bool {
    argument.buffer_struct.as_ref().is_some_and(|layout| {
        layout.members.iter().any(|member| {
            matches!(
                member.name.as_str(),
                "modelTransform" | "modelViewTransform" | "modelViewProjectionTransform" | "normalTransform"
            )
        })
    })
}

fn looks_like_frame_buffer(argument: &ReflectedArgument) -> bool {
    argument.buffer_struct.as_ref().is_some_and(|layout| {
        layout.members.iter().any(|member| {
            matches!(
                member.name.as_str(),
                "viewTransform" | "projectionTransform" | "viewProjectionTransform" | "inverseResolution"
            )
        })
    })
}

/// Remaps OpenGL clip-space Z `[-1, 1]` to Metal's `[0, 1]` on a SceneKit projection matrix.
fn metal_z_projection(projection: ScnMatrix4) -> ScnMatrix4 {
    let mut remap = MATRIX4_IDENTITY;
    remap.values[10] = 0.5;
    remap.values[14] = 0.5;
    matrix4_multiply(projection, remap)
}

fn pack_node_buffer(argument: &ReflectedArgument, context: &DrawContext, item: &DrawItem) -> Vec<u8> {
    let projection = metal_z_projection(context.projection);
    let model = item.world_matrix;
    let inverse_model = matrix4_invert(model);
    let model_view = matrix4_multiply(model, context.view);
    let inverse_model_view = matrix4_invert(model_view);
    let normal = matrix4_transpose(inverse_model_view);
    let model_view_projection = matrix4_multiply(model_view, projection);
    let inverse_mvp = matrix4_invert(model_view_projection);
    let Some(layout) = &argument.buffer_struct else {
        return matrix_bytes(model_view_projection);
    };
    let mut bytes = vec![0u8; layout.byte_size.max(argument.buffer_data_size).max(64)];
    for member in &layout.members {
        let matrix = match member.name.as_str() {
            "modelTransform" => Some(model),
            "inverseModelTransform" => Some(inverse_model),
            "modelViewTransform" => Some(model_view),
            "inverseModelViewTransform" => Some(inverse_model_view),
            "normalTransform" => Some(normal),
            "modelViewProjectionTransform" => Some(model_view_projection),
            "inverseModelViewProjectionTransform" => Some(inverse_mvp),
            _ => None,
        };
        if let Some(matrix) = matrix {
            write_at(&mut bytes, member.offset, &matrix_bytes(matrix));
        }
    }
    bytes
}

fn pack_frame_buffer(argument: &ReflectedArgument, context: &DrawContext) -> Vec<u8> {
    let projection = metal_z_projection(context.projection);
    let inverse_view = matrix4_invert(context.view);
    let view_projection = matrix4_multiply(context.view, projection);
    let inverse_resolution = [1.0 / context.width as f32, 1.0 / context.height as f32];
    let time = context.time as f32;
    let Some(layout) = &argument.buffer_struct else {
        return matrix_bytes(view_projection);
    };
    let mut bytes = vec![0u8; layout.byte_size.max(argument.buffer_data_size).max(64)];
    for member in &layout.members {
        match member.name.as_str() {
            "viewTransform" => write_at(&mut bytes, member.offset, &matrix_bytes(context.view)),
            "inverseViewTransform" => write_at(&mut bytes, member.offset, &matrix_bytes(inverse_view)),
            "projectionTransform" => write_at(&mut bytes, member.offset, &matrix_bytes(projection)),
            "viewProjectionTransform" => write_at(&mut bytes, member.offset, &matrix_bytes(view_projection)),
            "ambientLightingColor" => write_floats(&mut bytes, member.offset, &context.ambient),
            "fogColor" => write_floats(&mut bytes, member.offset, &context.fog_color),
            "fogParameters" => write_floats(&mut bytes, member.offset, &context.fog_params),
            "inverseResolution" => write_floats(&mut bytes, member.offset, &inverse_resolution),
            "time" => write_floats(&mut bytes, member.offset, &[time]),
            "sinTime" => write_floats(&mut bytes, member.offset, &[time.sin()]),
            "cosTime" => write_floats(&mut bytes, member.offset, &[time.cos()]),
            "random01" => write_floats(&mut bytes, member.offset, &[0.5]),
            "environmentIntensity" => write_floats(&mut bytes, member.offset, &[1.0]),
            _ => {}
        }
    }
    bytes
}

fn resolve_texture_argument(
    name: &str,
    item: &DrawItem,
    material: &ResolvedMaterial,
    covering_of: &dyn Fn(&super::texture::SampledTexture) -> Option<Covering>,
) -> Option<TextureSource> {
    let owners = [material.material_id, item.geometry_id, item.node_id];
    let custom = lookup_custom_in(&owners, name);
    if custom != 0 {
        if let Some(source) = texture_source_from_object(custom, covering_of) {
            return Some(source);
        }
    }
    let lower = name.to_ascii_lowercase();
    if (lower.contains("diffuse") || lower.contains("albedo") || lower == "tex" || lower == "texture")
        && material.diffuse_texture.is_some()
    {
        return material
            .diffuse_texture
            .as_ref()
            .and_then(covering_of)
            .map(TextureSource::Covering);
    }
    None
}

pub(super) fn texture_source_from_object(
    object: Id,
    covering_of: &dyn Fn(&super::texture::SampledTexture) -> Option<Covering>,
) -> Option<TextureSource> {
    if object == 0 {
        return None;
    }
    if let Some((handle, texture_type)) = metal::texture_handle_and_type(object) {
        return Some(TextureSource::Raw { handle, texture_type });
    }
    let prop_class = runtime::class_named("SCNMaterialProperty");
    if prop_class != 0 && runtime::is_kind_of(object, prop_class) {
        let (_, texture) = resolve_property_contents(object, [1.0; 4]);
        if let Some(sampled) = texture {
            return covering_of(&sampled).map(TextureSource::Covering);
        }
        let contents = runtime::send(object, "contents", &[]);
        if let Some((handle, texture_type)) = metal::texture_handle_and_type(contents) {
            return Some(TextureSource::Raw { handle, texture_type });
        }
    }
    if let Some(bitmap) = drawing::image_bitmap(object) {
        let picture = metal::copy_as(&bitmap, Manner::default())?;
        return Some(TextureSource::Picture(picture));
    }
    None
}

// ----- Shader modifiers (`SCNShaderModifierEntryPoint*`) -----

struct ParsedArg {
    metal_type: String,
    name: String,
    is_texture: bool,
}

fn build_modifier_draw(
    context: &DrawContext,
    item: &DrawItem,
    material: &ResolvedMaterial,
    geometry_dict: Id,
    material_dict: Id,
    covering_of: &dyn Fn(&super::texture::SampledTexture) -> Option<Covering>,
) -> Option<CustomDraw> {
    let mut geometry = String::new();
    let mut surface = String::new();
    let mut lighting_model = String::new();
    let mut fragment = String::new();
    let mut args: Vec<ParsedArg> = Vec::new();
    for dict in [geometry_dict, material_dict] {
        if dict == 0 {
            continue;
        }
        for (key, target) in [
            (ENTRY_GEOMETRY, &mut geometry),
            (ENTRY_SURFACE, &mut surface),
            (ENTRY_LIGHTING, &mut lighting_model),
            (ENTRY_FRAGMENT, &mut fragment),
        ] {
            let value = collections::dictionary_named(dict, key);
            if value == 0 {
                continue;
            }
            let raw = string::get(value);
            if raw.trim().is_empty() {
                continue;
            }
            let body = parse_modifier_snippet(&raw, &mut args);
            if !target.is_empty() {
                target.push('\n');
            }
            target.push_str(&body);
        }
    }
    let owners = [material.material_id, item.geometry_id, item.node_id];
    let mut uniform_fields = String::new();
    let mut uniform_aliases = String::new();
    let mut extra_texture_inputs = String::new();
    let mut uniform_bytes = Vec::new();
    let mut fragment_textures = Vec::new();
    let mut next_texture_slot = FIRST_MODIFIER_TEXTURE_SLOT;
    for arg in &args {
        if arg.is_texture {
            let slot = next_texture_slot;
            next_texture_slot += 1;
            extra_texture_inputs.push_str(&format!(
                ", texture2d<float> {name} [[texture({slot})]], sampler {name}_sampler [[sampler({slot})]]",
                name = arg.name
            ));
            let value = lookup_custom_in(&owners, &arg.name);
            let source = texture_source_from_object(value, covering_of).unwrap_or(TextureSource::Raw {
                handle: 0,
                texture_type: 2,
            });
            fragment_textures.push((slot, source));
        } else {
            let (byte_size, align) = msl_type_layout(&arg.metal_type);
            uniform_bytes.resize(uniform_bytes.len().next_multiple_of(align), 0);
            let start = uniform_bytes.len();
            uniform_bytes.resize(start + byte_size, 0);
            let value = lookup_custom_in(&owners, &arg.name);
            if value != 0 {
                if let Some(encoded) = pack_objc_value(value, byte_size) {
                    write_at(&mut uniform_bytes, start, &encoded[..encoded.len().min(byte_size)]);
                }
            }
            uniform_fields.push_str(&format!("    {} {};\n", arg.metal_type, arg.name));
            uniform_aliases.push_str(&format!(
                "    {} {} = scn_args.{};\n",
                arg.metal_type, arg.name, arg.name
            ));
        }
    }
    uniform_bytes.resize(uniform_bytes.len().next_multiple_of(16), 0);
    let time = context.time as f32;
    for number in [time, time.sin(), time.cos(), 0.5f32] {
        uniform_bytes.extend_from_slice(&number.to_le_bytes());
    }
    let modifiers = ShaderModifiers {
        geometry,
        surface,
        lighting_model,
        fragment,
        uniform_fields,
        uniform_aliases,
        extra_texture_inputs,
    };
    if modifiers.is_empty() {
        return None;
    }
    Some(CustomDraw {
        program_pipeline: None,
        modifiers: Some(modifiers),
        vertex_buffers: vec![(MODIFIER_ARGS_SLOT, uniform_bytes.clone())],
        fragment_buffers: vec![(MODIFIER_ARGS_SLOT, uniform_bytes)],
        vertex_textures: Vec::new(),
        fragment_textures,
    })
}

fn parse_modifier_snippet(raw: &str, args: &mut Vec<ParsedArg>) -> String {
    let mut in_arguments = false;
    let mut body = String::with_capacity(raw.len());
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("#pragma") {
            let lower = trimmed.to_ascii_lowercase();
            if lower.contains("arguments") {
                in_arguments = true;
            } else if lower.contains("body") {
                in_arguments = false;
            }
            continue;
        }
        if in_arguments {
            if let Some(parsed) = parse_argument_line(trimmed) {
                if !args.iter().any(|existing| existing.name == parsed.name) {
                    args.push(parsed);
                }
            }
            continue;
        }
        if trimmed.starts_with("uniform ") {
            if let Some(parsed) = parse_argument_line(trimmed.trim_start_matches("uniform ").trim()) {
                if !args.iter().any(|existing| existing.name == parsed.name) {
                    args.push(parsed);
                }
                continue;
            }
        }
        body.push_str(line);
        body.push('\n');
    }
    replace_names(
        &body,
        &[
            ("vec2", "float2"),
            ("vec3", "float3"),
            ("vec4", "float4"),
            ("ivec2", "int2"),
            ("ivec3", "int3"),
            ("ivec4", "int4"),
            ("mat3", "float3x3"),
            ("mat4", "float4x4"),
            ("u_time", "scn_frame.time"),
            ("discard", "discard_fragment()"),
        ],
    )
}

fn parse_argument_line(line: &str) -> Option<ParsedArg> {
    let cleaned = line.trim().trim_end_matches(';').trim();
    if cleaned.is_empty() || cleaned.starts_with("//") {
        return None;
    }
    let mut parts = cleaned.split_whitespace();
    let raw_type = parts.next()?;
    let name = parts.next()?.trim_end_matches(';').to_string();
    if name.is_empty() {
        return None;
    }
    let is_texture = raw_type.starts_with("texture2d") || raw_type == "sampler2D";
    let metal_type = match raw_type {
        "vec2" => "float2",
        "vec3" => "float3",
        "vec4" => "float4",
        "mat3" => "float3x3",
        "mat4" => "float4x4",
        other => other,
    }
    .to_string();
    Some(ParsedArg {
        metal_type,
        name,
        is_texture,
    })
}

fn msl_type_layout(metal_type: &str) -> (usize, usize) {
    match metal_type {
        "float" | "int" | "uint" | "bool" => (4, 4),
        "float2" | "int2" | "uint2" => (8, 8),
        "float3" | "float4" | "int3" | "int4" | "uint3" | "uint4" => (16, 16),
        "float3x3" => (48, 16),
        "float4x4" => (64, 16),
        _ => (16, 16),
    }
}

// ----- Shared encoding helpers -----

fn lookup_custom_in(owners: &[Id], key: &str) -> Id {
    for &owner in owners {
        let value = custom_value(owner, key);
        if value != 0 {
            return value;
        }
    }
    0
}

pub(super) fn pack_objc_value(value: Id, min_size: usize) -> Option<Vec<u8>> {
    if value == 0 {
        return None;
    }
    let mut out = if collections::is_number(value) {
        (collections::number_as_f64(value) as f32).to_le_bytes().to_vec()
    } else if data::is_data(value) {
        data::bytes(value)
    } else if let Some(color) = drawing::rgba_if_color(value) {
        color
            .iter()
            .flat_map(|channel| (*channel as f32).to_le_bytes())
            .collect()
    } else if let Some(matrix) = matrix_in(value) {
        matrix_bytes(matrix)
    } else if let Some(vector) = vector_in(value) {
        vector_bytes(vector)
    } else {
        return None;
    };
    if out.len() < min_size {
        out.resize(min_size, 0);
    }
    Some(out)
}

fn matrix_bytes(matrix: ScnMatrix4) -> Vec<u8> {
    matrix.values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

fn vector_bytes(vector: ScnVector3) -> Vec<u8> {
    [vector.x, vector.y, vector.z, 0.0f32]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn write_floats(buffer: &mut [u8], offset: usize, floats: &[f32]) {
    let bytes: Vec<u8> = floats.iter().flat_map(|value| value.to_le_bytes()).collect();
    write_at(buffer, offset, &bytes);
}

pub(super) fn write_at(buffer: &mut [u8], offset: usize, source: &[u8]) {
    let end = offset.saturating_add(source.len()).min(buffer.len());
    if offset < end {
        buffer[offset..end].copy_from_slice(&source[..end - offset]);
    }
}
