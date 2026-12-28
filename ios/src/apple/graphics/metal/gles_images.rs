//! Textures that shaders write (Metal's write access) as OpenGL ES images: formats and binding.
//!
//! Used by `gles_compute.rs` for kernels, `gles_draw.rs` for vertex and fragment functions, and
//! `gles_textures.rs` for choosing GLES image-compatible substitute storage formats. Uses
//! `gles_shaders.rs` to rebuild a render program when bound textures have different pixel formats.
//!
//! Main parts, in order: image format tables and substitutes, declaration rewriting with single-unit
//! read-write collapsing and binding compaction, `bind_written_image`, and `RenderImages`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::backend::RenderPipelineSpec;
use super::constants::{PixelFormatInfo, TEXTURE_USAGE_RENDER_TARGET, TEXTURE_USAGE_SHADER_WRITE};
use super::gles_backend::{BoundTextureInfo, CompiledRenderPipeline, GlesState, GlesTexture};
use super::gles_repack::{image_store_converter, wrap_image_stores};
use super::gles_shaders::{build_render_pipeline_exact, UnitLimits};
use super::gles_symbols::GL_TEXTURE_TWO_DIMENSIONAL;
use crate::apple::graphics::metal_shaders::{ResourceBinding, ShaderStage, TranslatedFunction};
use crate::apple::graphics::opengl::{self, Enum};

const GL_READ_WRITE: Enum = 0x88BA;
pub(super) const GL_RGBA8: Enum = 0x8058;
const GL_RGBA8_SNORM: Enum = 0x8F97;
const GL_RGBA16_FLOAT: Enum = 0x881A;
const GL_RGBA32_FLOAT: Enum = 0x8814;
const GL_RED32_FLOAT: Enum = 0x822E;
const GL_RED32_SIGNED: Enum = 0x8235;
const GL_RED32_UNSIGNED: Enum = 0x8236;
const GL_RGBA8_SIGNED: Enum = 0x8D8E;
const GL_RGBA16_SIGNED: Enum = 0x8D88;
const GL_RGBA32_SIGNED: Enum = 0x8D82;
const GL_RGBA8_UNSIGNED: Enum = 0x8D7C;
const GL_RGBA16_UNSIGNED: Enum = 0x8D76;
const GL_RGBA32_UNSIGNED: Enum = 0x8D70;

/// Stored GLES image format paired with the texture's original Metal-mapped GL internal format.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct ImageFormat {
    pub stored: Enum,
    pub original: Enum,
}

impl ImageFormat {
    pub(super) const fn native(format: Enum) -> Self {
        Self {
            stored: format,
            original: format,
        }
    }
}

/// What a picture's channels hold, which the shader's declaration has to agree with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Numbers {
    Real,
    Signed,
    Unsigned,
}

/// Returns a GLES 3.1 image-compatible storage format substitute when `usage` includes shader write
/// and `format.gl_internal` is not natively accepted by `glBindImageTexture`.
pub(super) fn image_substitute(format: &PixelFormatInfo, usage: usize) -> Option<Enum> {
    if usage & TEXTURE_USAGE_SHADER_WRITE == 0
        || format.is_compressed
        || format.is_depth
        || format.is_stencil
        || format.pvrtc_two_bits.is_some()
        || image_qualifier(format.gl_internal).is_some()
    {
        return None;
    }
    static COLOR_BUFFER_FLOAT: OnceLock<bool> = OnceLock::new();
    let float_renderable =
        *COLOR_BUFFER_FLOAT.get_or_init(|| opengl::system_has_extension("GL_EXT_color_buffer_float"));
    let render_target = usage & TEXTURE_USAGE_RENDER_TARGET != 0;
    let wide_red = if !render_target || float_renderable {
        GL_RED32_FLOAT
    } else {
        GL_RGBA16_FLOAT
    };
    let wide_red_green = if !render_target || float_renderable {
        GL_RGBA32_FLOAT
    } else {
        GL_RGBA16_FLOAT
    };
    Some(match format.gl_internal {
        // Keep exact per-channel bit depth and clamping on R8/R16F/R8I/R8UI/R16I/R16UI via RGBA equivalents.
        0x8229 | 0x822B | 0x8D62 | 0x8057 | 0x8056 => GL_RGBA8,
        0x8F94 | 0x8F95 => GL_RGBA8_SNORM,
        0x822D | 0x822F | 0x8059 | 0x8C3A | 0x8C3D => GL_RGBA16_FLOAT,
        0x822A | 0x8F98 => wide_red,
        0x822C | 0x8F99 => wide_red_green,
        0x8230 => GL_RGBA32_FLOAT,
        0x8232 | 0x8238 => GL_RGBA8_UNSIGNED,
        0x8234 | 0x823A | 0x906F => GL_RGBA16_UNSIGNED,
        0x823C => GL_RGBA32_UNSIGNED,
        0x8231 | 0x8237 => GL_RGBA8_SIGNED,
        0x8233 | 0x8239 => GL_RGBA16_SIGNED,
        0x823B => GL_RGBA32_SIGNED,
        _ => return None,
    })
}

/// The line that declares `name` as a picture the shader writes, or reads while it writes it.
pub(super) fn written_declaration<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    let ending = format!(" {name};");
    source.lines().find(|line| {
        let access = line.contains("writeonly uniform ")
            || line.contains("readonly uniform ")
            || line.contains("coherent uniform ");
        access && line.ends_with(&ending)
    })
}

/// Extracts the `binding = N` unit number from a declared image uniform in `source`.
pub(super) fn declared_image_binding(source: &str, name: &str) -> Option<u32> {
    let line = written_declaration(source, name)?;
    let (_, after) = line.split_once("binding = ")?;
    let digits: String = after
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// The bindings of a function that are written pictures, in the order they are declared.
pub(super) fn written_bindings(function: &TranslatedFunction) -> impl Iterator<Item = &ResourceBinding> {
    let source = &function.glsl_source;
    function
        .bindings
        .iter()
        .filter(|binding| written_declaration(source, &binding.name).is_some())
}

/// Minimum image units needed if every read-write pair collapses onto one `r32*` unit.
pub(super) fn min_image_units(function: &TranslatedFunction, source: &str) -> u32 {
    let bindings: Vec<&ResourceBinding> = written_bindings(function).collect();
    let mut pairs = 0u32;
    let mut total = 0u32;
    for binding in &bindings {
        let Some(declaration) = written_declaration(source, &binding.name) else {
            continue;
        };
        total += 1;
        let paired_read = format!("{}_read", binding.name);
        if declaration.contains("coherent writeonly uniform ")
            && bindings
                .iter()
                .any(|other| other.name == paired_read && other.metal_index == binding.metal_index)
        {
            pairs += 1;
        }
    }
    total.saturating_sub(pairs)
}

/// Rewrites every declared image uniform in `source` to match the bound texture `formats`,
/// collapsing `r32f`/`r32i`/`r32ui` read-write pairs onto one image unit, compacting `binding`
/// indices starting at `first_unit`, and wrapping `imageStore` writes for substituted formats.
pub(super) fn with_formats_at(
    function: &TranslatedFunction,
    source: &str,
    formats: &[ImageFormat],
    first_unit: u32,
) -> (String, u32) {
    let bindings: Vec<&ResourceBinding> = written_bindings(function).collect();
    let mut updated = source.to_string();
    let mut next_unit = first_unit;
    let mut skipped_reads: Vec<(String, String)> = Vec::new();
    let mut converters: Vec<&'static str> = Vec::new();

    for (position, binding) in bindings.iter().enumerate() {
        let Some(&format) = formats.get(position) else {
            continue;
        };
        if skipped_reads.iter().any(|(read_name, _)| *read_name == binding.name) {
            continue;
        }
        let Some(declaration) = written_declaration(&function.glsl_source, &binding.name) else {
            continue;
        };
        let single_unit_rw = matches!(format.stored, GL_RED32_FLOAT | GL_RED32_SIGNED | GL_RED32_UNSIGNED);
        let paired_read = format!("{}_read", binding.name);
        let has_paired_read = single_unit_rw
            && declaration.contains("coherent writeonly uniform ")
            && bindings
                .iter()
                .any(|other| other.name == paired_read && other.metal_index == binding.metal_index);

        let mut replacement = if let Some((qualifier, numbers)) = image_qualifier(format.stored) {
            with_image_format(declaration, qualifier, numbers)
        } else {
            declaration.to_string()
        };
        if has_paired_read {
            replacement = replacement.replace("coherent writeonly uniform ", "coherent uniform ");
            if let Some(read_line) = written_declaration(&function.glsl_source, &paired_read) {
                updated = updated.replace(&format!("{read_line}\n"), "");
                updated = updated.replace(read_line, "");
                skipped_reads.push((paired_read, binding.name.clone()));
            }
        }
        replacement = replace_binding_number(&replacement, next_unit);
        next_unit += 1;
        updated = updated.replace(declaration, &replacement);

        if let Some((converter_name, converter_def)) = image_store_converter(format.original, format.stored) {
            let wrapped = wrap_image_stores(&updated, &binding.name, converter_name);
            if wrapped != updated {
                updated = wrapped;
                if !converters.contains(&converter_def) {
                    converters.push(converter_def);
                }
            }
        }
    }

    for (read_name, write_name) in &skipped_reads {
        updated = replace_identifier(&updated, read_name, write_name);
    }
    if !converters.is_empty() {
        let helpers: String = converters.into_iter().collect();
        if let Some(position) = updated.find("void main()") {
            updated.insert_str(position, &helpers);
        }
    }
    (updated, next_unit)
}

/// The declaration with another pixel format, if the shader writes that kind of number.
fn with_image_format(declaration: &str, qualifier: &str, numbers: Numbers) -> String {
    let shader_writes = if declaration.contains(" iimage") {
        Numbers::Signed
    } else if declaration.contains(" uimage") {
        Numbers::Unsigned
    } else {
        Numbers::Real
    };
    let start = "layout(";
    match declaration.strip_prefix(start).and_then(|rest| rest.split_once(',')) {
        Some((_, rest)) if numbers == shader_writes => format!("{start}{qualifier},{rest}"),
        _ => declaration.to_string(),
    }
}

/// Replaces `binding = <old>` in an image layout declaration with `binding = <unit>`.
fn replace_binding_number(declaration: &str, unit: u32) -> String {
    let Some((before, after)) = declaration.split_once("binding = ") else {
        return declaration.to_string();
    };
    let rest = after.trim_start_matches(|character: char| character.is_ascii_digit());
    format!("{before}binding = {unit}{rest}")
}

/// Replaces whole-word occurrences of `old_name` with `new_name` in GLSL source.
fn replace_identifier(source: &str, old_name: &str, new_name: &str) -> String {
    let bytes = source.as_bytes();
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut result = String::with_capacity(source.len());
    let mut start = 0;
    while let Some(found) = source[start..].find(old_name) {
        let begin = start + found;
        let end = begin + old_name.len();
        let left_ok = begin == 0 || !is_word(bytes[begin - 1]);
        let right_ok = end == bytes.len() || !is_word(bytes[end]);
        result.push_str(&source[start..begin]);
        if left_ok && right_ok {
            result.push_str(new_name);
        } else {
            result.push_str(old_name);
        }
        start = end;
    }
    result.push_str(&source[start..]);
    result
}

/// The GLSL name of a picture format OpenGL ES 3.1 can write, and what it holds.
fn image_qualifier(format: Enum) -> Option<(&'static str, Numbers)> {
    Some(match format {
        GL_RGBA32_FLOAT => ("rgba32f", Numbers::Real),
        GL_RGBA16_FLOAT => ("rgba16f", Numbers::Real),
        GL_RED32_FLOAT => ("r32f", Numbers::Real),
        GL_RGBA8 => ("rgba8", Numbers::Real),
        GL_RGBA8_SNORM => ("rgba8_snorm", Numbers::Real),
        GL_RGBA32_SIGNED => ("rgba32i", Numbers::Signed),
        GL_RGBA16_SIGNED => ("rgba16i", Numbers::Signed),
        GL_RGBA8_SIGNED => ("rgba8i", Numbers::Signed),
        GL_RED32_SIGNED => ("r32i", Numbers::Signed),
        GL_RGBA32_UNSIGNED => ("rgba32ui", Numbers::Unsigned),
        GL_RGBA16_UNSIGNED => ("rgba16ui", Numbers::Unsigned),
        GL_RGBA8_UNSIGNED => ("rgba8ui", Numbers::Unsigned),
        GL_RED32_UNSIGNED => ("r32ui", Numbers::Unsigned),
        _ => return None,
    })
}

/// The stored and original formats of the texture in `slot`.
pub(super) fn format_in(textures: &HashMap<u64, GlesTexture>, slot: Option<&(u64, usize)>) -> ImageFormat {
    let Some(texture) = slot.and_then(|(handle, _)| textures.get(handle)) else {
        return ImageFormat::native(GL_RGBA8);
    };
    if image_qualifier(texture.stored_internal).is_some() {
        ImageFormat {
            stored: texture.stored_internal,
            original: texture.original_internal,
        }
    } else {
        ImageFormat::native(GL_RGBA8)
    }
}

/// Binds level 0 of a texture to image unit `unit` for a shader to write, or unbinds the unit
/// when the slot is empty so stale textures cannot be read or modified.
pub(super) fn bind_written_image(state: &GlesState, slot: Option<&(u64, usize)>, item: &BoundTextureInfo, unit: u32) {
    let Some(bind) = state.compute_limits.image_binder() else {
        return;
    };
    let Some(texture) = slot.and_then(|(handle, _)| state.textures.get(handle)) else {
        unsafe {
            bind(unit, 0, 0, 0, 0, GL_READ_WRITE, GL_RGBA8);
            if item.levels_location >= 0 {
                opengl::glUniform1i(item.levels_location, 0);
            }
        }
        return;
    };
    // All layers of a cube, array or 3D texture are bound at once.
    let layered = u8::from(texture.target != GL_TEXTURE_TWO_DIMENSIONAL);
    let format = format_in(&state.textures, slot).stored;
    unsafe {
        // The shader's declaration says which way it is used.
        bind(unit, texture.gl_name, 0, layered, 0, GL_READ_WRITE, format);
        if item.levels_location >= 0 {
            opengl::glUniform1i(item.levels_location, texture.levels);
        }
    }
}

/// Returns the single-unit collapsed `r32*` image formats matching each written image declaration.
pub(super) fn collapsed_formats(function: &TranslatedFunction) -> Vec<ImageFormat> {
    written_bindings(function)
        .map(|binding| {
            let format = match written_declaration(&function.glsl_source, &binding.name) {
                Some(declaration) if declaration.contains(" iimage") => GL_RED32_SIGNED,
                Some(declaration) if declaration.contains(" uimage") => GL_RED32_UNSIGNED,
                _ => GL_RED32_FLOAT,
            };
            ImageFormat::native(format)
        })
        .collect()
}

/// A render pipeline that writes pictures, built once for each set of pixel formats it meets.
pub(super) struct RenderImages {
    spec: RenderPipelineSpec,
    version: (i32, i32),
    limits: UnitLimits,
    has_default: bool,
    built: Mutex<HashMap<Vec<ImageFormat>, Option<Arc<CompiledRenderPipeline>>>>,
}

impl RenderImages {
    /// `None` for a pipeline whose shaders write no pictures.
    pub(super) fn of(
        spec: &RenderPipelineSpec,
        version: (i32, i32),
        limits: UnitLimits,
        has_default: bool,
    ) -> Option<Self> {
        let functions = std::iter::once(&spec.vertex_function).chain(&spec.fragment_function);
        let mut written = functions.flat_map(written_bindings);
        written.next()?;
        let mut initial = HashMap::new();
        if !has_default {
            // Precompile the collapsed R32* variant on the compile context when uncollapsed RGBA8 does not fit.
            let vertex = collapsed_formats(&spec.vertex_function);
            let fragment = spec
                .fragment_function
                .as_ref()
                .map(collapsed_formats)
                .unwrap_or_default();
            let shape: Vec<ImageFormat> = vertex.iter().chain(&fragment).copied().collect();
            if let Some(program) = build_render_variant(spec, version, limits, &vertex, &fragment) {
                initial.insert(shape, Some(program));
            }
        }
        Some(Self {
            spec: spec.clone(),
            version,
            limits,
            has_default,
            built: Mutex::new(initial),
        })
    }

    /// The programs built for other formats, which end with the pipeline.
    pub(super) fn programs(&self) -> Vec<u32> {
        let built = self.built.lock().unwrap_or_else(PoisonError::into_inner);
        built.values().flatten().map(|pipeline| pipeline.program).collect()
    }

    /// The program for the textures now bound; `None` when the usual one fits them.
    pub(super) fn fitting(
        &self,
        state: &GlesState,
        vertex_textures: &HashMap<usize, (u64, usize)>,
        fragment_textures: &HashMap<usize, (u64, usize)>,
    ) -> Option<Arc<CompiledRenderPipeline>> {
        let formats_of = |function: &TranslatedFunction| {
            let textures = match function.stage {
                ShaderStage::Fragment => fragment_textures,
                _ => vertex_textures,
            };
            let slots = written_bindings(function).map(|binding| textures.get(&(binding.metal_index as usize)));
            slots.map(|slot| format_in(&state.textures, slot)).collect::<Vec<_>>()
        };
        let vertex = formats_of(&self.spec.vertex_function);
        let fragment = self.spec.fragment_function.as_ref().map(formats_of).unwrap_or_default();
        if self.has_default
            && vertex
                .iter()
                .chain(&fragment)
                .all(|&format| format == ImageFormat::native(GL_RGBA8))
        {
            return None;
        }
        let shape: Vec<ImageFormat> = vertex.iter().chain(&fragment).copied().collect();
        let mut built = self.built.lock().unwrap_or_else(PoisonError::into_inner);
        let program = built
            .entry(shape)
            .or_insert_with(|| build_render_variant(&self.spec, self.version, self.limits, &vertex, &fragment));
        program.clone()
    }
}

fn build_render_variant(
    base: &RenderPipelineSpec,
    version: (i32, i32),
    limits: UnitLimits,
    vertex: &[ImageFormat],
    fragment: &[ImageFormat],
) -> Option<Arc<CompiledRenderPipeline>> {
    let mut spec = base.clone();
    let mut next_unit = 0;
    if let (Some(original), Some(changed)) = (&base.fragment_function, &mut spec.fragment_function) {
        let (source, after) = with_formats_at(original, &original.glsl_source, fragment, next_unit);
        changed.glsl_source = source;
        next_unit = after;
    }
    let (source, _) = with_formats_at(
        &base.vertex_function,
        &spec.vertex_function.glsl_source,
        vertex,
        next_unit,
    );
    spec.vertex_function.glsl_source = source;
    match build_render_pipeline_exact(&spec, version, limits) {
        Ok(program) => Some(Arc::new(program)),
        Err(reason) => {
            crate::log!("Metal: a pipeline that writes textures failed: {reason}");
            None
        }
    }
}
