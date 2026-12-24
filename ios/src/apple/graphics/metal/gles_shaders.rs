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

use super::backend::{ComputePipelineSpec, RenderPipelineSpec};
use super::gles_backend::{BoundBlockInfo, BoundTextureInfo, CompiledComputePipeline, CompiledRenderPipeline};
use super::gles_symbols::{
    glDeleteProgram, glGetUniformBlockIndex, glUniformBlockBinding, target_for_resource_kind, GL_COMPUTE_SHADER,
    GL_INVALID_INDEX,
};
use crate::apple::graphics::metal_shaders::{ResourceKind, ShaderStage};
use crate::apple::graphics::opengl::{self, Enum};

const SHADER_LOG_BYTES: usize = 2048;
const GL_RGBA8: Enum = 0x8058;
const GL_RGBA8UI: Enum = 0x8D7C;
const GL_RGBA8I: Enum = 0x8D8E;
const MINIMAL_FRAGMENT_GLSL: &str = "#version 300 es\nprecision mediump float;\nvoid main() {}\n";
const DEPTH_REMAP_LINE: &str = "gl_Position.z = gl_Position.z * 2.0 - gl_Position.w;";
const FLIPPED_POINT_COORD: &str = "vec2(gl_PointCoord.x, 1.0 - gl_PointCoord.y)";

/// Compiles, links, and reflects an OpenGL ES 3 render program from `spec`.
pub(super) fn build_render_pipeline(spec: &RenderPipelineSpec) -> Result<CompiledRenderPipeline, String> {
    let vertex_source = rewrite_vertex_y_flip(&spec.vertex_function.glsl_source);
    // The flipped picture turns points over too: Metal counts their `y` from the top.
    let fragment_source = spec
        .fragment_function
        .as_ref()
        .map(|function| function.glsl_source.as_str())
        .unwrap_or(MINIMAL_FRAGMENT_GLSL)
        .replace("gl_PointCoord", FLIPPED_POINT_COORD);
    let program = compile_and_link_render_program(&vertex_source, &fragment_source)?;
    let (blocks, textures) = bind_render_program_resources(program, spec);
    let shader_integer_locations = spec
        .vertex_function
        .vertex_attributes
        .iter()
        .filter(|attribute| attribute.is_integer)
        .map(|attribute| attribute.location)
        .collect();
    Ok(CompiledRenderPipeline {
        program,
        blocks,
        textures,
        vertex_attributes: spec.vertex_attributes.clone(),
        vertex_layouts: spec.vertex_layouts.clone(),
        shader_integer_locations,
        color_attachments: spec.color_attachments.clone(),
        alpha_to_coverage: spec.alpha_to_coverage,
        rasterization_enabled: spec.rasterization_enabled,
    })
}

/// Compiles, links, and reflects an OpenGL ES 3.1 compute program from `spec`.
pub(super) fn build_compute_pipeline(spec: &ComputePipelineSpec) -> Result<CompiledComputePipeline, String> {
    let program = compile_and_link_compute_program(&spec.compute_function.glsl_source)?;
    let mut blocks = Vec::new();
    let mut textures = Vec::new();
    let mut next_texture_unit = 0u32;
    unsafe { opengl::glUseProgram(program) };
    for binding in &spec.compute_function.bindings {
        match binding.kind {
            ResourceKind::Buffer => blocks.push(BoundBlockInfo {
                stage: ShaderStage::Compute,
                metal_index: binding.metal_index as usize,
                binding_point: binding.gl_binding,
                byte_size: binding.byte_size.unwrap_or(0) as usize,
            }),
            ResourceKind::Texture2D
            | ResourceKind::TextureCube
            | ResourceKind::Texture3D
            | ResourceKind::Texture2DArray => {
                let source = &spec.compute_function.glsl_source;
                if let Some(format) = written_image_format(source, &binding.name) {
                    // An image's unit is fixed by its `binding` in the source.
                    textures.push(BoundTextureInfo {
                        stage: ShaderStage::Compute,
                        metal_index: binding.metal_index as usize,
                        texture_unit: binding.gl_binding,
                        default_target: target_for_resource_kind(&binding.kind),
                        image_format: Some(format),
                    });
                } else if let Ok(cstring_name) = CString::new(binding.name.as_str()) {
                    let location = unsafe { opengl::glGetUniformLocation(program, cstring_name.as_ptr()) };
                    if location >= 0 {
                        unsafe { opengl::glUniform1i(location, next_texture_unit as i32) };
                        textures.push(BoundTextureInfo {
                            stage: ShaderStage::Compute,
                            metal_index: binding.metal_index as usize,
                            texture_unit: next_texture_unit,
                            default_target: target_for_resource_kind(&binding.kind),
                            image_format: None,
                        });
                        next_texture_unit += 1;
                    }
                }
            }
            ResourceKind::Sampler => {}
        }
    }
    unsafe { opengl::glUseProgram(0) };
    Ok(CompiledComputePipeline {
        program,
        blocks,
        textures,
    })
}

/// Queries UBO block indices and sampler uniform locations by `binding.name` on `program`.
fn bind_render_program_resources(
    program: u32,
    spec: &RenderPipelineSpec,
) -> (Vec<BoundBlockInfo>, Vec<BoundTextureInfo>) {
    let mut blocks = Vec::new();
    let mut textures = Vec::new();
    let mut next_block_point = 0u32;
    let mut next_texture_unit = 0u32;
    unsafe { opengl::glUseProgram(program) };
    let mut stages = vec![(ShaderStage::Vertex, spec.vertex_function.bindings.as_slice())];
    if let Some(fragment) = &spec.fragment_function {
        stages.push((ShaderStage::Fragment, fragment.bindings.as_slice()));
    }
    for (stage, bindings) in stages {
        for binding in bindings {
            match binding.kind {
                ResourceKind::Buffer => {
                    let Ok(cstring_name) = CString::new(binding.name.as_str()) else {
                        continue;
                    };
                    let block_index = unsafe { glGetUniformBlockIndex(program, cstring_name.as_ptr()) };
                    if block_index != GL_INVALID_INDEX {
                        unsafe { glUniformBlockBinding(program, block_index, next_block_point) };
                        blocks.push(BoundBlockInfo {
                            stage,
                            metal_index: binding.metal_index as usize,
                            binding_point: next_block_point,
                            byte_size: binding.byte_size.unwrap_or(16) as usize,
                        });
                        next_block_point += 1;
                    }
                }
                ResourceKind::Texture2D
                | ResourceKind::TextureCube
                | ResourceKind::Texture3D
                | ResourceKind::Texture2DArray => {
                    let Ok(cstring_name) = CString::new(binding.name.as_str()) else {
                        continue;
                    };
                    let location = unsafe { opengl::glGetUniformLocation(program, cstring_name.as_ptr()) };
                    if location >= 0 {
                        unsafe { opengl::glUniform1i(location, next_texture_unit as i32) };
                        textures.push(BoundTextureInfo {
                            stage,
                            metal_index: binding.metal_index as usize,
                            texture_unit: next_texture_unit,
                            default_target: target_for_resource_kind(&binding.kind),
                            image_format: None,
                        });
                        next_texture_unit += 1;
                    }
                }
                ResourceKind::Sampler => {}
            }
        }
    }
    unsafe { opengl::glUseProgram(0) };
    (blocks, textures)
}

/// Returns the image format of the uniform `name` if the source declares it as a written image.
fn written_image_format(source: &str, name: &str) -> Option<Enum> {
    let ending = format!(" {name};");
    let declaration = source
        .lines()
        .find(|line| line.contains("writeonly uniform ") && line.ends_with(&ending))?;
    Some(if declaration.contains("rgba8ui") {
        GL_RGBA8UI
    } else if declaration.contains("rgba8i") {
        GL_RGBA8I
    } else {
        GL_RGBA8
    })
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

fn compile_and_link_render_program(vertex_source: &str, fragment_source: &str) -> Result<u32, String> {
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

fn compile_and_link_compute_program(compute_source: &str) -> Result<u32, String> {
    let shader = compile_shader_stage(GL_COMPUTE_SHADER, compute_source)?;
    let program = unsafe { opengl::glCreateProgram() };
    unsafe { opengl::glAttachShader(program, shader) };
    let linked = link_program(program);
    unsafe { opengl::glDeleteShader(shader) };
    linked
}
