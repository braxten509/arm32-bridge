//! OpenGL ES 3 shader compilation, program linking, vertex Y-flip, and resource binding lookup.
//!
//! Used by `super::gles_backend` when creating `MTLRenderPipelineState` and
//! `MTLComputePipelineState` programs. Queries uniform block indices and texture sampler uniforms
//! by `binding.name` so stage-prefixed Step 3A GLSL declarations match cleanly; written textures
//! are image uniforms, bound by the unit their declaration names.
//!
//! Uses `super::{backend, gles_backend, gles_symbols}` and
//! `crate::apple::graphics::{metal_shaders, opengl}`.
//!
//! Main parts, in order: shader constants, `build_render_pipeline`, `build_compute_pipeline`,
//! and private GLSL rewrite, compile, and link helpers.

use std::ffi::CString;

use super::backend::RenderPipelineSpec;
use super::gles_backend::{BoundBlockInfo, BoundTextureInfo, CompiledRenderPipeline};
use super::gles_images::{written_declaration, RenderImages};
use super::gles_symbols::{
    glDeleteProgram, glGetUniformBlockIndex, glUniformBlockBinding, target_for_resource_kind, GL_COMPUTE_SHADER,
    GL_INVALID_INDEX,
};
use crate::apple::graphics::metal_shaders::{
    ResourceKind, ShaderStage, TranslatedFunction, FIRST_INSTANCE, FIRST_VERTEX,
};
use crate::apple::graphics::opengl::{self, Enum};

const SHADER_LOG_BYTES: usize = 2048;
const SMALLEST_BLOCK: u32 = 16;
const OLD_VERSION_LINE: &str = "#version 300 es";
const NEW_VERSION_LINE: &str = "#version 310 es";
const MINIMAL_FRAGMENT_GLSL: &str = "#version 300 es\nprecision mediump float;\nvoid main() {}\n";
const CLIP_PLANES_LINE: &str = "out highp float gl_ClipDistance[";
const CLIP_EXTENSION: &str = "GL_EXT_clip_cull_distance";
const DEPTH_REMAP_LINE: &str = "gl_Position.z = gl_Position.z * 2.0 - gl_Position.w;";
const FLIPPED_POINT_COORD: &str = "vec2(gl_PointCoord.x, 1.0 - gl_PointCoord.y)";

/// Compiles, links, and reflects an OpenGL ES 3 render program from `spec`.
///
/// `version` is the system's: 3.1 adds shader calls that some games' shaders need.
pub(super) fn build_render_pipeline(
    spec: &RenderPipelineSpec,
    version: (i32, i32),
) -> Result<CompiledRenderPipeline, String> {
    let mut vertex_source = rewrite_vertex_y_flip(&spec.vertex_function.glsl_source);
    // The flipped picture turns points over too: Metal counts their `y` from the top.
    let mut fragment_source = spec
        .fragment_function
        .as_ref()
        .map(|function| function.glsl_source.as_str())
        .unwrap_or(MINIMAL_FRAGMENT_GLSL)
        .replace("gl_PointCoord", FLIPPED_POINT_COORD);
    if version >= (3, 1) {
        for source in [&mut vertex_source, &mut fragment_source] {
            *source = source.replacen(OLD_VERSION_LINE, NEW_VERSION_LINE, 1);
        }
    }
    let clip_planes = clip_planes(&mut vertex_source);
    let program = compile_and_link_render_program(&vertex_source, &fragment_source)?;
    let mut stages = vec![(ShaderStage::Vertex, &spec.vertex_function)];
    stages.extend(
        spec.fragment_function
            .iter()
            .map(|function| (ShaderStage::Fragment, function)),
    );
    let (mut blocks, mut textures) = (Vec::new(), Vec::new());
    let (mut next_point, mut next_unit) = (0, 0);
    for (stage, function) in stages {
        blocks.extend(find_blocks(program, stage, function, &mut next_point));
        textures.extend(find_textures(program, stage, function, &mut next_unit));
    }
    let mut held = vec![(ShaderStage::Vertex, spec.vertex_function.held.clone())];
    if let Some(fragment) = &spec.fragment_function {
        held.push((ShaderStage::Fragment, fragment.held.clone()));
    }
    held.retain(|(_, items)| !items.is_empty());
    let shader_integer_locations = spec
        .vertex_function
        .vertex_attributes
        .iter()
        .filter(|attribute| attribute.is_integer)
        .map(|attribute| attribute.location)
        .collect();
    let turns_corners = spec.fragment_function.as_ref().is_some_and(|fragment| {
        let by_corner = &spec.vertex_function.corner_varyings;
        fragment.corner_varyings.iter().any(|name| by_corner.contains(name))
    });
    Ok(CompiledRenderPipeline {
        program,
        turns_corners,
        held,
        blocks,
        textures,
        vertex_attributes: spec.vertex_attributes.clone(),
        vertex_layouts: spec.vertex_layouts.clone(),
        shader_integer_locations,
        first_instance_location: uniform_location(program, FIRST_INSTANCE),
        first_vertex_location: uniform_location(program, FIRST_VERTEX),
        color_attachments: spec.color_attachments.clone(),
        alpha_to_coverage: spec.alpha_to_coverage,
        rasterization_enabled: spec.rasterization_enabled,
        clip_planes,
        images: RenderImages::of(spec, version),
    })
}

/// How many clipping planes a vertex shader sets; on a chip without them, the shader leaves them out.
fn clip_planes(source: &mut String) -> u32 {
    let declared = source
        .split_once(CLIP_PLANES_LINE)
        .and_then(|(_, rest)| rest.split_once(']'));
    let Some(count) = declared.and_then(|(count, _)| count.parse().ok()) else {
        return 0;
    };
    if opengl::system_has_extension(CLIP_EXTENSION) {
        return count;
    }
    let kept = source
        .lines()
        .filter(|line| !line.contains("gl_ClipDistance") && !line.contains(CLIP_EXTENSION));
    *source = kept.collect::<Vec<_>>().join("\n");
    0
}

/// Finds the uniform blocks of both stages and gives each a binding point.
fn find_blocks(
    program: u32,
    stage: ShaderStage,
    function: &TranslatedFunction,
    next_point: &mut u32,
) -> Vec<BoundBlockInfo> {
    let mut blocks = Vec::new();
    for binding in function
        .bindings
        .iter()
        .filter(|binding| binding.kind == ResourceKind::Buffer)
    {
        let name = CString::new(binding.name.as_str()).unwrap_or_default();
        let index = unsafe { glGetUniformBlockIndex(program, name.as_ptr()) };
        if index == GL_INVALID_INDEX {
            continue;
        }
        unsafe { glUniformBlockBinding(program, index, *next_point) };
        blocks.push(BoundBlockInfo {
            stage,
            metal_index: binding.metal_index as usize,
            binding_point: *next_point,
            byte_size: binding.byte_size.unwrap_or(SMALLEST_BLOCK) as usize,
        });
        *next_point += 1;
    }
    blocks
}

/// Finds the textures a shader looks at or writes, and gives each looked-at one a texture unit.
pub(super) fn find_textures(
    program: u32,
    stage: ShaderStage,
    function: &TranslatedFunction,
    next_unit: &mut u32,
) -> Vec<BoundTextureInfo> {
    let mut textures = Vec::new();
    unsafe { opengl::glUseProgram(program) };
    for binding in &function.bindings {
        if matches!(binding.kind, ResourceKind::Buffer | ResourceKind::Sampler) {
            continue;
        }
        let mut found = BoundTextureInfo {
            stage,
            metal_index: binding.metal_index as usize,
            texture_unit: 0,
            default_target: target_for_resource_kind(&binding.kind),
            sampler: binding.sampler,
            compares: binding.compares,
            levels_location: uniform_location(program, &format!("{}_levels", binding.name)),
            image_unit: None,
        };
        // A written picture's unit is fixed by its `binding` in the source.
        if written_declaration(&function.glsl_source, &binding.name).is_some() {
            found.image_unit = Some(binding.gl_binding);
            textures.push(found);
            continue;
        }
        let location = uniform_location(program, &binding.name);
        // A shader may ask only for a texture's number of levels.
        if location >= 0 || found.levels_location >= 0 {
            unsafe { opengl::glUniform1i(location, *next_unit as i32) };
            found.texture_unit = *next_unit;
            textures.push(found);
            *next_unit += 1;
        }
    }
    unsafe { opengl::glUseProgram(0) };
    textures
}

/// Where a uniform is in a program, or -1 when the program has none of that name.
pub(super) fn uniform_location(program: u32, name: &str) -> i32 {
    let name = CString::new(name).unwrap_or_default();
    unsafe { opengl::glGetUniformLocation(program, name.as_ptr()) }
}

/// Flips `gl_Position.y` right after Step 3A's depth remap so FBO row 0 matches Metal's top.
fn rewrite_vertex_y_flip(source: &str) -> String {
    if source.contains(DEPTH_REMAP_LINE) {
        source.replace(
            DEPTH_REMAP_LINE,
            "gl_Position.z = gl_Position.z * 2.0 - gl_Position.w;\n    gl_Position.y = -gl_Position.y;",
        )
    } else {
        source.to_string()
    }
}

fn compile_shader_stage(kind: Enum, source: &str) -> Result<u32, String> {
    unsafe {
        let shader = opengl::glCreateShader(kind);
        let pointer = source.as_ptr();
        let length = source.len() as i32;
        opengl::glShaderSource(shader, 1, &pointer, &length);
        opengl::glCompileShader(shader);
        let mut status = 0;
        opengl::glGetShaderiv(shader, opengl::COMPILE_STATUS, &mut status);
        if status == 0 {
            let mut log = vec![0u8; SHADER_LOG_BYTES];
            let mut written = 0;
            opengl::glGetShaderInfoLog(shader, log.len() as i32, &mut written, log.as_mut_ptr());
            log.truncate(written.max(0) as usize);
            opengl::glDeleteShader(shader);
            return Err(format!("GLSL compile failed: {}", String::from_utf8_lossy(&log).trim()));
        }
        Ok(shader)
    }
}

fn link_program(program: u32) -> Result<u32, String> {
    unsafe {
        opengl::glLinkProgram(program);
        let mut status = 0;
        opengl::glGetProgramiv(program, opengl::LINK_STATUS, &mut status);
        if status == 0 {
            let mut log = vec![0u8; SHADER_LOG_BYTES];
            let mut written = 0;
            opengl::glGetProgramInfoLog(program, log.len() as i32, &mut written, log.as_mut_ptr());
            log.truncate(written.max(0) as usize);
            glDeleteProgram(program);
            return Err(format!("GLSL link failed: {}", String::from_utf8_lossy(&log).trim()));
        }
        Ok(program)
    }
}

pub(super) fn compile_and_link_render_program(vertex_source: &str, fragment_source: &str) -> Result<u32, String> {
    let vertex = compile_shader_stage(opengl::VERTEX_SHADER, vertex_source)?;
    let fragment = match compile_shader_stage(opengl::FRAGMENT_SHADER, fragment_source) {
        Ok(shader) => shader,
        Err(error) => {
            unsafe { opengl::glDeleteShader(vertex) };
            return Err(error);
        }
    };
    let program = unsafe { opengl::glCreateProgram() };
    unsafe {
        opengl::glAttachShader(program, vertex);
        opengl::glAttachShader(program, fragment);
    }
    let linked = link_program(program);
    unsafe {
        opengl::glDeleteShader(vertex);
        opengl::glDeleteShader(fragment);
    }
    linked
}

pub(super) fn compile_and_link_compute_program(compute_source: &str) -> Result<u32, String> {
    let shader = compile_shader_stage(GL_COMPUTE_SHADER, compute_source)?;
    let program = unsafe { opengl::glCreateProgram() };
    unsafe { opengl::glAttachShader(program, shader) };
    let linked = link_program(program);
    unsafe { opengl::glDeleteShader(shader) };
    linked
}
