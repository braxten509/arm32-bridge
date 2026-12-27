//! Textures that shaders write (Metal's write access) as OpenGL ES images: formats and binding.
//!
//! Used by `gles_compute.rs` for kernels and `gles_draw.rs` for vertex and fragment functions.
//! Uses `gles_shaders.rs` to build a render program again when a texture has another pixel format.
//!
//! Main parts, in order: declarations and pixel formats, `bind_written_image`, and `RenderImages`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::backend::RenderPipelineSpec;
use super::constants::pixel_format_info;
use super::gles_backend::{BoundTextureInfo, CompiledRenderPipeline, GlesState, GlesTexture};
use super::gles_shaders::build_render_pipeline;
use super::gles_symbols::GL_TEXTURE_TWO_DIMENSIONAL;
use crate::apple::graphics::metal_shaders::{ResourceBinding, ShaderStage, TranslatedFunction};
use crate::apple::graphics::opengl::{self, Enum};

const GL_READ_WRITE: Enum = 0x88BA;
pub(super) const GL_RGBA8: Enum = 0x8058;

/// The line that declares `name` as a picture the shader writes, or reads while it writes it.
pub(super) fn written_declaration<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    let ending = format!(" {name};");
    source.lines().find(|line| {
        let access = line.contains("writeonly uniform ") || line.contains("readonly uniform ");
        access && line.ends_with(&ending)
    })
}

/// The bindings of a function that are written pictures, in the order they are declared.
pub(super) fn written_bindings(function: &TranslatedFunction) -> impl Iterator<Item = &ResourceBinding> {
    let source = &function.glsl_source;
    function
        .bindings
        .iter()
        .filter(|binding| written_declaration(source, &binding.name).is_some())
}

/// A function's source with each written picture declared in the pixel format it will be given.
///
/// Metal picks the format when the game runs, GLSL wants it in the source.
pub(super) fn with_formats(function: &TranslatedFunction, source: &str, formats: &[Enum]) -> String {
    let mut source = source.to_string();
    for (binding, &format) in written_bindings(function).zip(formats) {
        let Some(declaration) = written_declaration(&function.glsl_source, &binding.name) else {
            continue;
        };
        if let Some((qualifier, numbers)) = image_qualifier(format) {
            source = source.replace(declaration, &with_image_format(declaration, qualifier, numbers));
        }
    }
    source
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

/// What a picture's channels hold, which the shader's declaration has to agree with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Numbers {
    Real,
    Signed,
    Unsigned,
}

/// The GLSL name of a picture format OpenGL ES 3.1 can write, and what it holds.
fn image_qualifier(format: Enum) -> Option<(&'static str, Numbers)> {
    Some(match format {
        0x8814 => ("rgba32f", Numbers::Real),
        0x881A => ("rgba16f", Numbers::Real),
        0x822E => ("r32f", Numbers::Real),
        GL_RGBA8 => ("rgba8", Numbers::Real),
        0x8F97 => ("rgba8_snorm", Numbers::Real),
        0x8D82 => ("rgba32i", Numbers::Signed),
        0x8D88 => ("rgba16i", Numbers::Signed),
        0x8D8E => ("rgba8i", Numbers::Signed),
        0x8235 => ("r32i", Numbers::Signed),
        0x8D70 => ("rgba32ui", Numbers::Unsigned),
        0x8D76 => ("rgba16ui", Numbers::Unsigned),
        0x8D7C => ("rgba8ui", Numbers::Unsigned),
        0x8236 => ("r32ui", Numbers::Unsigned),
        _ => return None,
    })
}

/// The format a picture is declared with for the texture in `slot`.
pub(super) fn format_in(textures: &HashMap<u64, GlesTexture>, slot: Option<&(u64, usize)>) -> Enum {
    let texture = slot.and_then(|(handle, _)| textures.get(handle));
    let format = texture.map(|texture| pixel_format_info(texture.pixel_format).gl_internal);
    format
        .filter(|format| image_qualifier(*format).is_some())
        .unwrap_or(GL_RGBA8)
}

/// Binds level 0 of a texture to image unit `unit` for a shader to write.
pub(super) fn bind_written_image(state: &GlesState, slot: Option<&(u64, usize)>, item: &BoundTextureInfo, unit: u32) {
    let Some(texture) = slot.and_then(|(handle, _)| state.textures.get(handle)) else {
        return;
    };
    let Some(bind) = state.compute_limits.image_binder() else {
        return;
    };
    // All layers of a cube, array or 3D texture are bound at once.
    let layered = u8::from(texture.target != GL_TEXTURE_TWO_DIMENSIONAL);
    let format = format_in(&state.textures, slot);
    unsafe {
        // The shader's declaration says which way it is used.
        bind(unit, texture.gl_name, 0, layered, 0, GL_READ_WRITE, format);
        if item.levels_location >= 0 {
            opengl::glUniform1i(item.levels_location, texture.levels);
        }
    }
}

/// A render pipeline that writes pictures, built once for each set of pixel formats it meets.
pub(super) struct RenderImages {
    spec: RenderPipelineSpec,
    version: (i32, i32),
    built: Mutex<HashMap<Vec<Enum>, Option<Arc<CompiledRenderPipeline>>>>,
}

impl RenderImages {
    /// `None` for a pipeline whose shaders write no pictures.
    pub(super) fn of(spec: &RenderPipelineSpec, version: (i32, i32)) -> Option<Self> {
        let functions = std::iter::once(&spec.vertex_function).chain(&spec.fragment_function);
        let mut written = functions.flat_map(written_bindings);
        written.next().map(|_| Self {
            spec: spec.clone(),
            version,
            built: Mutex::new(HashMap::new()),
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
        if vertex.iter().chain(&fragment).all(|&format| format == GL_RGBA8) {
            return None;
        }
        let shape: Vec<Enum> = vertex.iter().chain(&fragment).copied().collect();
        let mut built = self.built.lock().unwrap_or_else(PoisonError::into_inner);
        let program = built.entry(shape).or_insert_with(|| {
            let mut spec = self.spec.clone();
            let source = with_formats(&self.spec.vertex_function, &spec.vertex_function.glsl_source, &vertex);
            spec.vertex_function.glsl_source = source;
            if let (Some(original), Some(changed)) = (&self.spec.fragment_function, &mut spec.fragment_function) {
                changed.glsl_source = with_formats(original, &original.glsl_source, &fragment);
            }
            match build_render_pipeline(&spec, self.version) {
                Ok(program) => Some(Arc::new(program)),
                Err(reason) => {
                    crate::log!("Metal: a pipeline that writes textures failed: {reason}");
                    None
                }
            }
        });
        program.clone()
    }
}
