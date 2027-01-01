//! iPhone OpenGL ES extension tables, capability filtering, and `glGetString`/`glGetIntegerv`.
//!
//! Used by `super::{framebuffers, merged_textures, mod, opengl_tests, textures}`,
//! `crate::apple::graphics::eagl`, and `crate::iphone_32bit::apple::opengl`. Uses `super::{constants,
//! library}`, `crate::apple::graphics::eagl`, and `crate::loader::symbols`.
//!
//! Main parts, in order: extension-mapping and advertised-extension tables, public queries
//! (`extension_names`, `standard_name`, `system_has_extension`), sibling helpers and GL query
//! overrides (`pvrtc_on_chip`, `get_string`, `get_integerv`), and private chip capability checks.

use super::constants::{
    COMPRESSED_TEXTURE_FORMATS, COMPRESSED_TEXTURE_FORMAT_COUNT, DRAW_FRAMEBUFFER_BINDING, EXTENSIONS,
    MAX_CUBE_MAP_TEXTURE_SIZE, MAX_RENDERBUFFER_SIZE, MAX_SAMPLES, MAX_TEXTURE_SIZE, PROGRAM_BINARY_FORMATS,
    PROGRAM_BINARY_FORMAT_COUNT, PVRTC_FORMATS, READ_FRAMEBUFFER_BINDING,
};
use super::errors::report_error;
use super::es1_multisample;
use super::library::{glGetBooleanv, glGetFloatv, glGetInteger64v, glGetIntegerv, glGetString, glGetStringi, Enum};
use crate::apple::graphics::eagl;
use crate::loader::symbols::leak_cstr;
use std::sync::OnceLock;

/// Maximum texture and renderbuffer dimension reported to games, matching the iPhone 5s.
const VERSION: Enum = 0x1F02;
const VENDOR: Enum = 0x1F00;
const RENDERER: Enum = 0x1F01;
const SHADING_LANGUAGE_VERSION: Enum = 0x8B8C;
const MAJOR_VERSION: Enum = 0x821B;
const MINOR_VERSION: Enum = 0x821C;
const EXTENSION_COUNT: Enum = 0x821D;
const INVALID_ENUM: Enum = 0x0500;
const INVALID_VALUE: Enum = 0x0501;

const IPHONE_MAX_SURFACE_DIMENSION: i32 = 4096;

/// Extension functions that match a standard OpenGL ES 3 function with identical arguments.
///
/// OpenGL ES 1's OES framebuffer and blending functions are the standard ones under another name;
/// the system's libraries serve them for ES 1 contexts under the standard name too.
pub(super) const SAME_AS_STANDARD: &[(&str, &str)] = &[
    ("glGenQueriesEXT", "glGenQueries"),
    ("glDeleteQueriesEXT", "glDeleteQueries"),
    ("glIsQueryEXT", "glIsQuery"),
    ("glBeginQueryEXT", "glBeginQuery"),
    ("glEndQueryEXT", "glEndQuery"),
    ("glGetQueryivEXT", "glGetQueryiv"),
    ("glGetQueryObjectuivEXT", "glGetQueryObjectuiv"),
    ("glBindVertexArrayOES", "glBindVertexArray"),
    ("glGenVertexArraysOES", "glGenVertexArrays"),
    ("glDeleteVertexArraysOES", "glDeleteVertexArrays"),
    ("glIsVertexArrayOES", "glIsVertexArray"),
    ("glUnmapBufferOES", "glUnmapBuffer"),
    ("glGetBufferPointervOES", "glGetBufferPointerv"),
    ("glMapBufferRangeEXT", "glMapBufferRange"),
    ("glFlushMappedBufferRangeEXT", "glFlushMappedBufferRange"),
    ("glTexStorage2DEXT", "glTexStorage2D"),
    ("glDrawArraysInstancedEXT", "glDrawArraysInstanced"),
    ("glDrawElementsInstancedEXT", "glDrawElementsInstanced"),
    ("glVertexAttribDivisorEXT", "glVertexAttribDivisor"),
    ("glDrawBuffersEXT", "glDrawBuffers"),
    ("glFenceSyncAPPLE", "glFenceSync"),
    ("glIsSyncAPPLE", "glIsSync"),
    ("glDeleteSyncAPPLE", "glDeleteSync"),
    ("glClientWaitSyncAPPLE", "glClientWaitSync"),
    ("glWaitSyncAPPLE", "glWaitSync"),
    ("glGetInteger64vAPPLE", "glGetInteger64v"),
    ("glGetSyncivAPPLE", "glGetSynciv"),
    // OES_framebuffer_object, OpenGL ES 1's names for framebuffers: iOS
    // answers them in ES 2 contexts too, and older engines use them there.
    ("glGenFramebuffersOES", "glGenFramebuffers"),
    ("glDeleteFramebuffersOES", "glDeleteFramebuffers"),
    ("glBindFramebufferOES", "glBindFramebuffer"),
    ("glIsFramebufferOES", "glIsFramebuffer"),
    ("glCheckFramebufferStatusOES", "glCheckFramebufferStatus"),
    ("glFramebufferRenderbufferOES", "glFramebufferRenderbuffer"),
    ("glFramebufferTexture2DOES", "glFramebufferTexture2D"),
    (
        "glGetFramebufferAttachmentParameterivOES",
        "glGetFramebufferAttachmentParameteriv",
    ),
    ("glGenRenderbuffersOES", "glGenRenderbuffers"),
    ("glDeleteRenderbuffersOES", "glDeleteRenderbuffers"),
    ("glBindRenderbufferOES", "glBindRenderbuffer"),
    ("glIsRenderbufferOES", "glIsRenderbuffer"),
    ("glRenderbufferStorageOES", "glRenderbufferStorage"),
    ("glGetRenderbufferParameterivOES", "glGetRenderbufferParameteriv"),
    ("glGenerateMipmapOES", "glGenerateMipmap"),
    ("glBlendEquationOES", "glBlendEquation"),
    ("glBlendEquationSeparateOES", "glBlendEquationSeparate"),
    ("glBlendFuncSeparateOES", "glBlendFuncSeparate"),
];

/// OpenGL ES 1 extension functions with no standard twin, loaded from the system driver.
pub(super) const ES1_EXTENSION_FUNCTIONS: &[&str] = &[
    // OES_draw_texture
    "glDrawTexsOES",
    "glDrawTexiOES",
    "glDrawTexxOES",
    "glDrawTexfOES",
    "glDrawTexsvOES",
    "glDrawTexivOES",
    "glDrawTexxvOES",
    "glDrawTexfvOES",
    // OES_point_size_array
    "glPointSizePointerOES",
    // OES_matrix_palette
    "glCurrentPaletteMatrixOES",
    "glLoadPaletteFromModelViewMatrixOES",
    "glMatrixIndexPointerOES",
    "glWeightPointerOES",
    // OES_texture_cube_map
    "glTexGenfOES",
    "glTexGenfvOES",
    "glTexGeniOES",
    "glTexGenivOES",
    "glGetTexGenfvOES",
    "glGetTexGenivOES",
];

/// Extension functions translated directly in this layer beyond `SAME_AS_STANDARD`.
const TRANSLATED_EXTENSIONS: &[&str] = &[
    "glDiscardFramebufferEXT",
    "glRenderbufferStorageMultisampleAPPLE",
    "glResolveMultisampleFramebufferAPPLE",
    "glMapBufferOES",
    "glLabelObjectEXT",
    "glGetObjectLabelEXT",
    "glInsertEventMarkerEXT",
    "glPushGroupMarkerEXT",
    "glPopGroupMarkerEXT",
];

/// Extensions reported by an iPhone 5s (Apple A7, iOS 8), filtered to what works here.
const IPHONE_EXTENSIONS: &[&str] = &[
    "GL_APPLE_clip_distance",
    "GL_APPLE_color_buffer_packed_float",
    "GL_APPLE_framebuffer_multisample",
    "GL_APPLE_rgb_422",
    "GL_APPLE_sync",
    "GL_APPLE_texture_format_BGRA8888",
    "GL_APPLE_texture_max_level",
    "GL_APPLE_texture_packed_float",
    "GL_EXT_blend_minmax",
    "GL_EXT_color_buffer_half_float",
    "GL_EXT_debug_label",
    "GL_EXT_debug_marker",
    "GL_EXT_discard_framebuffer",
    "GL_EXT_draw_instanced",
    "GL_EXT_instanced_arrays",
    "GL_EXT_map_buffer_range",
    "GL_EXT_occlusion_query_boolean",
    "GL_EXT_pvrtc_sRGB",
    "GL_EXT_read_format_bgra",
    "GL_EXT_shader_framebuffer_fetch",
    "GL_EXT_shader_texture_lod",
    "GL_EXT_shadow_samplers",
    "GL_EXT_sRGB",
    "GL_EXT_texture_filter_anisotropic",
    "GL_EXT_texture_rg",
    "GL_EXT_texture_storage",
    "GL_IMG_read_format",
    "GL_IMG_texture_compression_pvrtc",
    "GL_OES_depth24",
    "GL_OES_depth_texture",
    "GL_OES_element_index_uint",
    "GL_OES_fbo_render_mipmap",
    "GL_OES_mapbuffer",
    "GL_OES_packed_depth_stencil",
    "GL_OES_rgb8_rgba8",
    "GL_OES_standard_derivatives",
    "GL_OES_texture_float",
    "GL_OES_texture_half_float",
    "GL_OES_texture_half_float_linear",
    "GL_OES_vertex_array_object",
];

/// Extensions translated by this layer or built into OpenGL ES 3 with matching semantics.
const ALWAYS_AVAILABLE: &[&str] = &[
    "GL_EXT_discard_framebuffer",
    "GL_APPLE_framebuffer_multisample",
    "GL_EXT_occlusion_query_boolean",
    "GL_OES_vertex_array_object",
    "GL_OES_mapbuffer",
    "GL_EXT_map_buffer_range",
    "GL_APPLE_texture_format_BGRA8888",
    "GL_APPLE_sync",
    "GL_EXT_texture_storage",
    "GL_EXT_instanced_arrays",
    "GL_EXT_draw_instanced",
    "GL_EXT_debug_label",
    "GL_EXT_debug_marker",
    "GL_OES_texture_half_float",
    "GL_OES_depth24",
    "GL_OES_depth_texture",
    "GL_OES_element_index_uint",
    "GL_OES_fbo_render_mipmap",
    "GL_OES_packed_depth_stencil",
    "GL_OES_rgb8_rgba8",
    "GL_EXT_texture_rg",
    "GL_EXT_blend_minmax",
    "GL_APPLE_texture_max_level",
    // The games' textures are PVRTC; where the chip lacks it they are decoded here.
    "GL_IMG_texture_compression_pvrtc",
];

/// Extensions reported by an iPhone (PowerVR SGX, iOS 6) in an OpenGL ES 1 context.
const IPHONE_ES1_EXTENSIONS: &[&str] = &[
    "GL_APPLE_texture_2D_limited_npot",
    "GL_APPLE_texture_format_BGRA8888",
    "GL_APPLE_texture_max_level",
    "GL_EXT_blend_minmax",
    "GL_EXT_debug_label",
    "GL_EXT_debug_marker",
    "GL_EXT_discard_framebuffer",
    "GL_EXT_read_format_bgra",
    "GL_EXT_texture_filter_anisotropic",
    "GL_EXT_texture_lod_bias",
    "GL_IMG_read_format",
    "GL_IMG_texture_compression_pvrtc",
    "GL_OES_blend_equation_separate",
    "GL_OES_blend_func_separate",
    "GL_OES_blend_subtract",
    "GL_OES_compressed_paletted_texture",
    "GL_OES_depth24",
    "GL_OES_draw_texture",
    "GL_OES_fbo_render_mipmap",
    "GL_OES_framebuffer_object",
    "GL_OES_mapbuffer",
    "GL_OES_matrix_palette",
    "GL_OES_packed_depth_stencil",
    "GL_OES_point_size_array",
    "GL_OES_point_sprite",
    "GL_OES_read_format",
    "GL_OES_rgb8_rgba8",
    "GL_OES_stencil_wrap",
    "GL_OES_stencil8",
    "GL_OES_texture_mirrored_repeat",
    "GL_OES_vertex_array_object",
];

/// Extensions always provided by this layer in an OpenGL ES 1 context.
const ALWAYS_AVAILABLE_ES1: &[&str] = &[
    "GL_EXT_discard_framebuffer",
    "GL_APPLE_texture_format_BGRA8888",
    "GL_EXT_debug_label",
    "GL_EXT_debug_marker",
    "GL_IMG_texture_compression_pvrtc",
];

/// Non-power-of-two extension aliases that satisfy `GL_APPLE_texture_2D_limited_npot`.
const LIMITED_NPOT_ALIASES: &[&str] = &[
    "GL_APPLE_texture_2D_limited_npot",
    "GL_OES_texture_npot",
    "GL_ARB_texture_non_power_of_two",
    "GL_IMG_texture_npot",
];

/// Returns every Apple/EXT/OES function this layer exposes for the extensions it advertises.
pub fn extension_names() -> Vec<&'static str> {
    SAME_AS_STANDARD
        .iter()
        .map(|(apple, _)| *apple)
        .chain(TRANSLATED_EXTENSIONS.iter().copied())
        .chain(ES1_EXTENSION_FUNCTIONS.iter().copied())
        .collect()
}

/// Returns the standard OpenGL ES 3 function equivalent to an extension function name.
pub fn standard_name(name: &str) -> Option<&'static str> {
    SAME_AS_STANDARD
        .iter()
        .find(|(apple, _)| *apple == name)
        .map(|(_, standard)| *standard)
}

/// Reports whether the current context's native extension string includes `name`.
pub fn system_has_extension(name: &str) -> bool {
    let text = unsafe { glGetString(EXTENSIONS) };
    !text.is_null()
        && unsafe { std::ffi::CStr::from_ptr(text as *const libc::c_char) }
            .to_string_lossy()
            .split_whitespace()
            .any(|extension| extension == name)
}

/// Reports whether the host GPU natively accepts PVRTC textures (checked once).
pub(super) fn pvrtc_on_chip() -> bool {
    static ON_CHIP: OnceLock<bool> = OnceLock::new();
    *ON_CHIP.get_or_init(|| {
        let found = system_has_extension("GL_IMG_texture_compression_pvrtc");
        crate::log!(
            "graphics: PVRTC textures {}",
            if found {
                "go straight to the graphics chip"
            } else {
                "are decoded here (the chip has no PVRTC)"
            }
        );
        found
    })
}

struct ExtensionStrings {
    joined: usize,
    indexed: Vec<usize>,
}

fn extensions(api: usize) -> &'static ExtensionStrings {
    static ES_ONE: OnceLock<ExtensionStrings> = OnceLock::new();
    static ES_TWO: OnceLock<ExtensionStrings> = OnceLock::new();
    static ES_THREE: OnceLock<ExtensionStrings> = OnceLock::new();
    let (slot, iphone, always) = match api {
        1 => (&ES_ONE, IPHONE_ES1_EXTENSIONS, ALWAYS_AVAILABLE_ES1),
        2 => (&ES_TWO, IPHONE_EXTENSIONS, ALWAYS_AVAILABLE),
        _ => (&ES_THREE, IPHONE_EXTENSIONS, ALWAYS_AVAILABLE),
    };
    slot.get_or_init(|| {
        let hidden = std::env::var("IOS_GL_HIDE").unwrap_or_default();
        let list: Vec<&str> = iphone
            .iter()
            .copied()
            .filter(|extension| always.contains(extension) || chip_has(extension))
            .filter(|extension| !hidden.split(',').any(|entry| entry.trim() == *extension))
            .collect();
        ExtensionStrings {
            joined: leak_cstr(&list.join(" ")),
            indexed: list.into_iter().map(leak_cstr).collect(),
        }
    })
}

/// Reports the game-facing API instead of the newer host context used to implement it.
pub(super) extern "C" fn get_string(name: Enum) -> *const u8 {
    let api = eagl::current_api();
    if api == 0 {
        return unsafe { glGetString(name) };
    }
    match (name, api) {
        (EXTENSIONS, _) => extensions(api).joined as *const u8,
        (VERSION, 1) => c"OpenGL ES-CM 1.1 Apple A8 GPU - 50.5.1".as_ptr().cast(),
        (VERSION, 2) => c"OpenGL ES 2.0 Apple A8 GPU - 50.5.1".as_ptr().cast(),
        (VERSION, _) => c"OpenGL ES 3.0 Apple A8 GPU - 53.13".as_ptr().cast(),
        (SHADING_LANGUAGE_VERSION, 2) => c"OpenGL ES GLSL ES 1.00".as_ptr().cast(),
        (SHADING_LANGUAGE_VERSION, 3) => c"OpenGL ES GLSL ES 3.00".as_ptr().cast(),
        (VENDOR, _) => c"Apple Inc.".as_ptr().cast(),
        (RENDERER, _) => c"Apple A8 GPU".as_ptr().cast(),
        _ => unsafe { glGetString(name) },
    }
}

pub(super) extern "C" fn get_string_indexed(name: Enum, index: u32) -> *const u8 {
    let api = eagl::current_api();
    let error = if api == 0 {
        return unsafe { glGetStringi(name, index) };
    } else if api < 3 || name != EXTENSIONS {
        INVALID_ENUM
    } else if let Some(&text) = extensions(api).indexed.get(index as usize) {
        return text as *const u8;
    } else {
        INVALID_VALUE
    };
    report_error(error);
    std::ptr::null()
}

fn context_integer(name: Enum) -> Option<Result<i32, Enum>> {
    if !matches!(name, EXTENSION_COUNT | MAJOR_VERSION | MINOR_VERSION) {
        return None;
    }
    match eagl::current_api() {
        0 => None,
        1 | 2 => Some(Err(INVALID_ENUM)),
        api => Some(Ok(match name {
            EXTENSION_COUNT => extensions(api).indexed.len() as i32,
            MAJOR_VERSION => api as i32,
            _ => 0,
        })),
    }
}

macro_rules! context_getter {
    ($name:ident, $native:ident, $value:ty, $convert:expr) => {
        pub(super) extern "C" fn $name(name: Enum, out: *mut $value) {
            if out.is_null() {
                return;
            }
            unsafe {
                match context_integer(name) {
                    Some(Ok(value)) => *out = ($convert)(value),
                    Some(Err(error)) => report_error(error),
                    None => $native(name, out),
                }
            }
        }
    };
}

context_getter!(get_integer_sixty_four, glGetInteger64v, i64, i64::from);
context_getter!(get_float, glGetFloatv, f32, |value| value as f32);
context_getter!(get_boolean, glGetBooleanv, u8, |value| u8::from(value != 0));

/// `glGetIntegerv`: matches iPhone 5s PVRTC formats, 4096 size cap, and zero program binaries.
///
/// Reporting zero program binary formats disables Unity's shader cache, whose colliding file names
/// otherwise hand shaders each other's compiled programs.
pub(super) extern "C" fn get_integerv(name: Enum, out: *mut i32) {
    if out.is_null() {
        return;
    }
    if let Some(value) = context_integer(name) {
        match value {
            Ok(value) => unsafe { *out = value },
            Err(error) => report_error(error),
        }
        return;
    }
    if eagl::current_is_es1() {
        match name {
            MAX_SAMPLES => {
                unsafe { *out = es1_multisample::max_samples() };
                return;
            }
            READ_FRAMEBUFFER_BINDING => {
                unsafe { *out = es1_multisample::read_binding() };
                return;
            }
            DRAW_FRAMEBUFFER_BINDING => {
                unsafe { *out = es1_multisample::draw_binding() };
                return;
            }
            _ => {}
        }
    }
    unsafe {
        match name {
            COMPRESSED_TEXTURE_FORMAT_COUNT => *out = PVRTC_FORMATS.count() as i32,
            COMPRESSED_TEXTURE_FORMATS => {
                for (i, format) in PVRTC_FORMATS.enumerate() {
                    *out.add(i) = format as i32;
                }
            }
            PROGRAM_BINARY_FORMAT_COUNT => *out = 0,
            PROGRAM_BINARY_FORMATS => {}
            MAX_TEXTURE_SIZE | MAX_CUBE_MAP_TEXTURE_SIZE | MAX_RENDERBUFFER_SIZE => {
                glGetIntegerv(name, out);
                *out = (*out).min(IPHONE_MAX_SURFACE_DIMENSION);
            }
            _ => glGetIntegerv(name, out),
        }
    }
}

/// Checks whether the host GPU provides `name`, allowing equivalent vendor aliases.
fn chip_has(name: &str) -> bool {
    match name {
        // Any sides (Apple's limits: no mipmaps or repeat, which every other kind allows too).
        "GL_APPLE_texture_2D_limited_npot" => LIMITED_NPOT_ALIASES.iter().any(|alias| system_has_extension(alias)),
        _ => system_has_extension(name),
    }
}
