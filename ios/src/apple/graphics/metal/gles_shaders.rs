//! OpenGL ES 3 shader compilation, program linking, vertex Y-flip, and resource binding lookup.
//!
//! Used by `super::gles_backend` when creating `MTLRenderPipelineState` and
//! `MTLComputePipelineState` programs. Queries uniform block indices and texture sampler uniforms
//! by `binding.name` so stage-prefixed Step 3A GLSL declarations match cleanly; written textures
//! are image uniforms, bound by the unit their declaration names.
//!
//! Uses `super::{backend, gles_backend, gles_symbols, gles_varyings}` and
//! `crate::apple::graphics::{metal_shaders, opengl}`.
//!
//! Main parts, in order: shader constants, `build_render_pipeline`, `build_compute_pipeline`,
//! and private GLSL rewrite, compile, and link helpers.

use std::ffi::CString;

use super::backend::RenderPipelineSpec;
use super::gles_backend::{BoundBlockInfo, BoundTextureInfo, CompiledRenderPipeline};
use super::gles_images::{declared_image_binding, min_image_units, RenderImages};
use super::gles_samplers::{level_bound_places, PixelFlag};
use super::gles_symbols::{
    glDeleteProgram, glGetUniformBlockIndex, glUniformBlockBinding, target_for_resource_kind, GL_COMPUTE_SHADER,
    GL_INVALID_INDEX,
};
use super::gles_varyings::{align_varying_interpolation, straighten_values};
use crate::apple::graphics::metal_shaders::{
    self, count_name, has_name, replace_names, stage_prefix, ResourceKind, SamplerChoice, ShaderStage,
    TranslatedFunction, FIRST_INSTANCE, FIRST_VERTEX, PIXEL_SAMPLER, SAMPLE_POSITIONS, STORAGE_START, TARGET_LAYER,
    TARGET_VIEWPORT,
};
use crate::apple::graphics::opengl::{self, Enum};

const SHADER_LOG_BYTES: usize = 2048;
const SMALLEST_BLOCK: u32 = 16;
const OLD_VERSION_LINE: &str = "#version 300 es";
const NEW_VERSION_LINE: &str = "#version 310 es";
const HIGHEST_VERSION_LINE: &str = "#version 320 es";
const MINIMAL_FRAGMENT_GLSL: &str = "#version 300 es\nprecision mediump float;\nvoid main() {}\n";
const CLIP_PLANES_LINE: &str = "out highp float gl_ClipDistance[";
const CLIP_EXTENSION: &str = "GL_EXT_clip_cull_distance";
const DEPTH_REMAP_LINE: &str = "gl_Position.z = gl_Position.z * 2.0 - gl_Position.w;";
const FLIPPED_POINT_COORD: &str = "vec2(gl_PointCoord.x, 1.0 - gl_PointCoord.y)";
const GL_MAX_VERTEX_TEXTURE_IMAGE_UNITS: Enum = 0x8B4C;
const GL_MAX_TEXTURE_IMAGE_UNITS: Enum = 0x8872;
const GL_MAX_COMPUTE_TEXTURE_IMAGE_UNITS: Enum = 0x91BC;
const GL_MAX_COMBINED_TEXTURE_IMAGE_UNITS: Enum = 0x8B4D;
const GL_MAX_IMAGE_UNITS: Enum = 0x8F38;
const GL_MAX_VERTEX_IMAGE_UNIFORMS: Enum = 0x90CA;
const GL_MAX_FRAGMENT_IMAGE_UNIFORMS: Enum = 0x90CE;
const GL_MAX_COMPUTE_IMAGE_UNIFORMS: Enum = 0x91BD;
const GL_MAX_COMBINED_IMAGE_UNIFORMS: Enum = 0x90CF;

/// Real GLES driver texture and image unit limits queried when the context is created.
#[derive(Clone, Copy, Debug)]
pub(super) struct UnitLimits {
    pub vertex_textures: u32,
    pub fragment_textures: u32,
    pub compute_textures: u32,
    pub combined_textures: u32,
    pub image_units: u32,
    pub vertex_images: u32,
    pub fragment_images: u32,
    pub compute_images: u32,
    pub combined_images: u32,
}

impl Default for UnitLimits {
    fn default() -> Self {
        Self {
            vertex_textures: 16,
            fragment_textures: 16,
            compute_textures: 16,
            combined_textures: 48,
            image_units: 4,
            vertex_images: 0,
            fragment_images: 0,
            compute_images: 4,
            combined_images: 4,
        }
    }
}

impl UnitLimits {
    /// Queries the current GLES context for its real per-stage texture and image unit limits.
    pub(super) fn read(version: (i32, i32)) -> Self {
        let query = |name: Enum, fallback: u32| {
            let mut value = 0i32;
            unsafe { opengl::glGetIntegerv(name, &mut value) };
            u32::try_from(value).ok().filter(|&count| count > 0).unwrap_or(fallback)
        };
        let query_zero_ok = |name: Enum| {
            let mut value = 0i32;
            unsafe { opengl::glGetIntegerv(name, &mut value) };
            u32::try_from(value).unwrap_or(0)
        };
        let mut limits = Self {
            vertex_textures: query(GL_MAX_VERTEX_TEXTURE_IMAGE_UNITS, 16),
            fragment_textures: query(GL_MAX_TEXTURE_IMAGE_UNITS, 16),
            compute_textures: 16,
            combined_textures: query(GL_MAX_COMBINED_TEXTURE_IMAGE_UNITS, 48),
            image_units: 0,
            vertex_images: 0,
            fragment_images: 0,
            compute_images: 0,
            combined_images: 0,
        };
        if version >= (3, 1) {
            limits.compute_textures = query(GL_MAX_COMPUTE_TEXTURE_IMAGE_UNITS, 16);
            limits.image_units = query(GL_MAX_IMAGE_UNITS, 4);
            limits.vertex_images = query_zero_ok(GL_MAX_VERTEX_IMAGE_UNIFORMS);
            limits.fragment_images = query_zero_ok(GL_MAX_FRAGMENT_IMAGE_UNIFORMS);
            limits.compute_images = query(GL_MAX_COMPUTE_IMAGE_UNIFORMS, 4);
            limits.combined_images = query(GL_MAX_COMBINED_IMAGE_UNIFORMS, 4);
        }
        limits
    }
}

/// Compiles, links, and reflects an OpenGL ES 3 render program from `spec`.
///
/// When uncollapsed default `RGBA8` read-write images exceed driver limits but collapsed `R32*`
/// pairs fit, defers compilation until `RenderImages::fitting` knows the bound texture formats.
pub(super) fn build_render_pipeline(
    spec: &RenderPipelineSpec,
    version: (i32, i32),
    limits: UnitLimits,
) -> Result<CompiledRenderPipeline, String> {
    build_render_pipeline_inner(spec, version, limits, false, None)
}

/// Compiles, links, and enforces exact image-unit limits for a format-specific render pipeline.
pub(super) fn build_render_pipeline_exact(
    spec: &RenderPipelineSpec,
    version: (i32, i32),
    limits: UnitLimits,
) -> Result<CompiledRenderPipeline, String> {
    build_render_pipeline_inner(spec, version, limits, true, None)
}

/// Compiles a counting-visibility variant of `spec` by applying `inject_counter` to the preprocessed
/// fragment GLSL before linking, returning `None` if counting cannot be injected safely.
pub(super) fn build_counting_render_pipeline<Output>(
    spec: &RenderPipelineSpec,
    version: (i32, i32),
    limits: UnitLimits,
    use_es32: bool,
    inject_counter: impl FnOnce(&mut String, u32, u32) -> Option<Output>,
) -> Option<(CompiledRenderPipeline, Output)> {
    let mut injected = None;
    let mut callback = Some(inject_counter);
    let mut hook = |fragment: &mut String, vertex_ssbos: u32, fragment_ssbos: u32| -> bool {
        if let Some(work) = callback.take() {
            injected = work(fragment, vertex_ssbos, fragment_ssbos);
        }
        injected.is_some()
    };
    let compiled = build_render_pipeline_inner(spec, version, limits, true, Some((use_es32, &mut hook))).ok()?;
    Some((compiled, injected?))
}

type CounterHook<'a> = (bool, &'a mut dyn FnMut(&mut String, u32, u32) -> bool);

fn build_render_pipeline_inner(
    spec: &RenderPipelineSpec,
    version: (i32, i32),
    limits: UnitLimits,
    exact_formats: bool,
    counter_hook: Option<CounterHook<'_>>,
) -> Result<CompiledRenderPipeline, String> {
    let mut vertex_source = rewrite_vertex_y_flip(&spec.vertex_function.glsl_source);
    // The flipped picture turns points over too: Metal counts their `y` from the top.
    let written = spec
        .fragment_function
        .as_ref()
        .map(|function| function.glsl_source.as_str())
        .unwrap_or(MINIMAL_FRAGMENT_GLSL);
    let mut fragment_source = replace_names(written, &[("gl_PointCoord", FLIPPED_POINT_COORD)]);
    let target_version = if counter_hook.as_ref().is_some_and(|(es32, _)| *es32) {
        Some(HIGHEST_VERSION_LINE)
    } else if version >= (3, 1) {
        Some(NEW_VERSION_LINE)
    } else {
        None
    };
    if let Some(line) = target_version {
        for source in [&mut vertex_source, &mut fragment_source] {
            *source = source
                .replacen(OLD_VERSION_LINE, line, 1)
                .replacen(NEW_VERSION_LINE, line, 1);
        }
    }
    let clip_planes = clip_planes(&mut vertex_source);
    vertex_source = align_varying_interpolation(&vertex_source, &fragment_source);
    vertex_source = straighten_values(vertex_source, &fragment_source);
    let vertex_storage_count = count_storage_blocks(&vertex_source);
    if vertex_storage_count > 0 {
        fragment_source = shift_storage_bindings(&fragment_source, vertex_storage_count);
    }
    if let Some((_, inject)) = counter_hook {
        let fragment_storage_count = count_storage_blocks(&fragment_source);
        if !inject(&mut fragment_source, vertex_storage_count, fragment_storage_count) {
            return Err("counting visibility injection declined".to_string());
        }
    }
    let writes_layer = vertex_source.contains(TARGET_LAYER);
    let writes_viewport = vertex_source.contains(TARGET_VIEWPORT);
    let min_vertex_images = min_image_units(&spec.vertex_function, &vertex_source);
    if (writes_layer || writes_viewport) && (vertex_storage_count > 0 || min_vertex_images > 0) {
        let message = format!(
            "Metal: layered/multi-viewport vertex shader '{}' with buffer or image writes is not supported on GLES",
            spec.vertex_function.name
        );
        crate::log!("{message}");
        return Err(message);
    }
    let default_fits_images = check_render_unit_limits(spec, &vertex_source, &fragment_source, limits, exact_formats)?;
    let (program, blocks, textures) = if default_fits_images {
        let program = compile_and_link_render_program(&vertex_source, &fragment_source)?;
        let mut stages = vec![(ShaderStage::Vertex, &spec.vertex_function, vertex_source.as_str())];
        stages.extend(
            spec.fragment_function
                .iter()
                .map(|function| (ShaderStage::Fragment, function, fragment_source.as_str())),
        );
        let (mut blocks, mut textures) = (Vec::new(), Vec::new());
        let (mut next_point, mut next_unit) = (0, 0);
        for (stage, function, compiled_source) in stages {
            blocks.extend(find_blocks(program, stage, function, compiled_source, &mut next_point));
            textures.extend(find_textures(program, stage, function, compiled_source, &mut next_unit));
        }
        if next_unit > limits.combined_textures {
            let message = format!(
                "Metal: render pipeline '{}' needs {next_unit} combined texture units, but the GLES driver offers {}",
                spec.vertex_function.name, limits.combined_textures
            );
            crate::log!("{message}");
            unsafe { glDeleteProgram(program) };
            return Err(message);
        }
        (program, blocks, textures)
    } else {
        (0, Vec::new(), Vec::new())
    };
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
    let location_of = |name: &str| {
        if program != 0 {
            uniform_location(program, name)
        } else {
            -1
        }
    };
    Ok(CompiledRenderPipeline {
        program,
        turns_corners,
        writes_layer,
        writes_viewport,
        held,
        blocks,
        textures,
        vertex_attributes: spec.vertex_attributes.clone(),
        vertex_layouts: spec.vertex_layouts.clone(),
        shader_integer_locations,
        first_instance_location: location_of(FIRST_INSTANCE),
        first_vertex_location: location_of(FIRST_VERTEX),
        target_layer_location: location_of(TARGET_LAYER),
        target_viewport_location: location_of(TARGET_VIEWPORT),
        sample_positions_location: location_of(SAMPLE_POSITIONS),
        color_attachments: spec.color_attachments.clone(),
        alpha_to_coverage: spec.alpha_to_coverage,
        rasterization_enabled: spec.rasterization_enabled,
        clip_planes,
        images: if exact_formats {
            None
        } else {
            RenderImages::of(spec, version, limits, default_fits_images)
        },
        counting_spec: (!exact_formats && program != 0).then(|| Box::new(spec.clone())),
    })
}

/// Checks stage and combined texture/image counts against the real GLES driver limits.
///
/// Returns `Ok(true)` when the current declarations fit directly, `Ok(false)` when default
/// uncollapsed read-write images exceed limits but collapsed `R32*` bindings can still fit
/// (only when `exact_formats` is `false`), or `Err` when the pipeline cannot fit on this driver.
fn check_render_unit_limits(
    spec: &RenderPipelineSpec,
    vertex_source: &str,
    fragment_source: &str,
    limits: UnitLimits,
    exact_formats: bool,
) -> Result<bool, String> {
    let (vertex_textures, vertex_images) = count_declared_units(&spec.vertex_function, vertex_source);
    let (fragment_textures, fragment_images) = spec
        .fragment_function
        .as_ref()
        .map(|function| count_declared_units(function, fragment_source))
        .unwrap_or((0, 0));
    let texture_checks = [
        (vertex_textures, limits.vertex_textures, "vertex texture"),
        (fragment_textures, limits.fragment_textures, "fragment texture"),
        (
            vertex_textures + fragment_textures,
            limits.combined_textures,
            "combined texture",
        ),
    ];
    for (needed, offered, label) in texture_checks {
        if needed > offered {
            let message = format!(
                "Metal: render pipeline '{}' needs {needed} {label} units, but the GLES driver offers {offered}",
                spec.vertex_function.name
            );
            crate::log!("{message}");
            return Err(message);
        }
    }
    let max_combined_images = limits.combined_images.min(limits.image_units);
    let min_vertex = if exact_formats {
        vertex_images
    } else {
        min_image_units(&spec.vertex_function, vertex_source)
    };
    let min_fragment = if exact_formats {
        fragment_images
    } else {
        spec.fragment_function
            .as_ref()
            .map(|function| min_image_units(function, fragment_source))
            .unwrap_or(0)
    };
    for (needed, offered, label) in [
        (min_vertex, limits.vertex_images, "vertex image"),
        (min_fragment, limits.fragment_images, "fragment image"),
        (min_vertex + min_fragment, max_combined_images, "combined image"),
    ] {
        if needed > offered {
            let message = format!(
                "Metal: render pipeline '{}' needs {needed} {label} units, but the GLES driver offers {offered}",
                spec.vertex_function.name
            );
            crate::log!("{message}");
            return Err(message);
        }
    }
    Ok(vertex_images <= limits.vertex_images
        && fragment_images <= limits.fragment_images
        && vertex_images + fragment_images <= max_combined_images)
}

/// Counts declared sampled-texture uniforms and image uniforms in a compiled shader source.
pub(super) fn count_declared_units(function: &TranslatedFunction, compiled_source: &str) -> (u32, u32) {
    let (mut textures, mut images) = (0u32, 0u32);
    for binding in &function.bindings {
        if matches!(binding.kind, ResourceKind::Buffer | ResourceKind::Sampler) {
            continue;
        }
        if declared_image_binding(compiled_source, &binding.name).is_some() {
            images += 1;
        } else if compiled_source.contains(&format!(" {};", binding.name)) {
            textures += 1;
        }
    }
    (textures, images)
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
        .filter(|line| !has_name(line, "gl_ClipDistance") && !line.contains(CLIP_EXTENSION));
    *source = kept.collect::<Vec<_>>().join("\n");
    0
}

/// Counts `std430` storage buffer declarations in a shader source.
fn count_storage_blocks(source: &str) -> u32 {
    source
        .lines()
        .filter(|line| line.trim_start().starts_with("layout(std430, binding = "))
        .count() as u32
}

/// Shifts fragment `std430` storage buffer bindings past the vertex stage's bindings so they do not collide.
fn shift_storage_bindings(source: &str, offset: u32) -> String {
    let mut output = String::with_capacity(source.len());
    for line in source.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("layout(std430, binding = ") {
            if let Some((digits, tail)) = rest.split_once(')') {
                if let Ok(binding) = digits.trim().parse::<u32>() {
                    output.push_str(&format!("layout(std430, binding = {}){tail}\n", binding + offset));
                    continue;
                }
            }
        }
        output.push_str(line);
        output.push('\n');
    }
    output
}

/// Finds the declared `std430` binding number for `block_name` inside `compiled_source`.
fn declared_storage_binding(compiled_source: &str, block_name: &str) -> Option<u32> {
    let marker = format!(") buffer {block_name} ");
    for line in compiled_source.lines() {
        if let Some((prefix, _)) = line.split_once(&marker) {
            if let Some(digits) = prefix.trim_start().strip_prefix("layout(std430, binding = ") {
                return digits.trim().parse::<u32>().ok();
            }
        }
    }
    None
}

/// Finds the uniform and storage blocks of both stages and gives each a binding point.
fn find_blocks(
    program: u32,
    stage: ShaderStage,
    function: &TranslatedFunction,
    compiled_source: &str,
    next_point: &mut u32,
) -> Vec<BoundBlockInfo> {
    let mut blocks = Vec::new();
    let prefix = match stage {
        ShaderStage::Vertex => "vs",
        ShaderStage::Fragment => "fs",
        ShaderStage::Compute => "cs",
    };
    for binding in function
        .bindings
        .iter()
        .filter(|binding| binding.kind == ResourceKind::Buffer)
    {
        if binding.byte_size.is_none() {
            let Some(storage_point) = declared_storage_binding(compiled_source, &binding.name) else {
                continue;
            };
            let start_name = format!("{prefix}_buffer{}{STORAGE_START}", binding.metal_index);
            blocks.push(BoundBlockInfo {
                stage,
                metal_index: binding.metal_index as usize,
                binding_point: storage_point,
                byte_size: 0,
                is_storage: true,
                start_location: uniform_location(program, &start_name),
            });
            continue;
        }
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
            is_storage: false,
            start_location: -1,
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
    compiled_source: &str,
    next_unit: &mut u32,
) -> Vec<BoundTextureInfo> {
    let mut textures = Vec::new();
    unsafe { opengl::glUseProgram(program) };
    let level_bounds = level_bound_places(program, stage, compiled_source);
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
            levels_location: uniform_location(program, &count_name(&binding.name, &binding.kind)),
            pixels: match binding.sampler {
                SamplerChoice::Slot(slot) => {
                    let name = format!("{}{PIXEL_SAMPLER}{slot}", stage_prefix(stage));
                    PixelFlag::of(uniform_location(program, &name), &textures)
                }
                _ => None,
            },
            level_bounds: Vec::new(),
            image_unit: None,
        };
        // A written picture's unit is fixed by its `binding` in the compiled source.
        if let Some(unit) = declared_image_binding(compiled_source, &binding.name) {
            found.image_unit = Some(unit);
            // One only read goes by its reading declaration, but its levels by the picture's own name.
            if let Some(own) = binding.name.strip_suffix("_read").filter(|_| found.levels_location < 0) {
                found.levels_location = uniform_location(program, &count_name(own, &binding.kind));
            }
            textures.push(found);
            continue;
        }
        let location = uniform_location(program, &binding.name);
        // A shader may ask only for a texture's number of levels.
        if location >= 0 || found.levels_location >= 0 {
            unsafe { opengl::glUniform1i(location, *next_unit as i32) };
            found.texture_unit = *next_unit;
            found.level_bounds = level_bounds.clone();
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
    if let Err(reason) = &linked {
        metal_shaders::keep_failed(
            &format!("{vertex_source}\n// The fragment half:\n{fragment_source}"),
            reason,
        );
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
