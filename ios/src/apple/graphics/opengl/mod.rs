//! OpenGL ES library bridge, extension translation, texture upload overrides, and shader fixes.
//!
//! Used by `crate::apple::register`, `crate::loader::load`, `crate::apple::graphics::eagl`,
//! `crate::apple::media::core_video::texture_cache`, and `crate::iphone_32bit::apple::opengl`. Standard calls
//! pass straight to the host OpenGL ES 3/2 or ES 1 library while Apple extensions are translated.
//!
//! Uses `crate::apple::graphics::{eagl, pvrtc, texture_cache}`, `crate::apple::services::paths`,
//! and `crate::loader::{describe_address, report, symbols}`.
//!
//! Main parts, in order: submodule declarations, public re-exports of GL bindings, constants, and
//! extension helpers, and `register` for installing translated and alias OpenGL ES symbols.

mod constants;
mod errors;
pub mod es1;
mod es1_multisample;
pub mod extensions;
pub mod framebuffers;
pub mod library;
mod merged_textures;
mod shaders;
mod textures;

#[cfg(feature = "own_tests")]
mod opengl_tests;

use crate::loader::symbols::{Kind, Registry};

pub use constants::{
    ACTIVE_TEXTURE, BLEND, CLAMP_TO_EDGE, COLOR_ATTACHMENT0, COLOR_BUFFER_BIT, COLOR_CLEAR_VALUE, COLOR_WRITEMASK,
    COMPILE_STATUS, CULL_FACE, CURRENT_PROGRAM, DEPTH_TEST, DITHER, DRAW_FRAMEBUFFER, DRAW_FRAMEBUFFER_BINDING,
    FRAGMENT_SHADER, FRAMEBUFFER, FRAMEBUFFER_COMPLETE, LINEAR, LINK_STATUS, NEAREST, PACK_ALIGNMENT, PACK_ROW_LENGTH,
    PACK_SKIP_PIXELS, PACK_SKIP_ROWS, PIXEL_PACK_BUFFER, PIXEL_PACK_BUFFER_BINDING, PIXEL_UNPACK_BUFFER,
    PIXEL_UNPACK_BUFFER_BINDING, POLYGON_OFFSET_FILL, RASTERIZER_DISCARD, READ_FRAMEBUFFER, READ_FRAMEBUFFER_BINDING,
    RENDERBUFFER, RENDERBUFFER_BINDING, RENDERBUFFER_HEIGHT, RENDERBUFFER_WIDTH, RGB565, RGBA, RGBA8, SAMPLER_BINDING,
    SAMPLE_ALPHA_TO_COVERAGE, SAMPLE_COVERAGE, SCISSOR_BOX, SCISSOR_TEST, STENCIL_TEST, TEXTURE0,
    TEXTURE_BINDING_TWO_DIMENSIONAL, TEXTURE_MAG_FILTER, TEXTURE_MIN_FILTER, TEXTURE_TWO_DIMENSIONAL,
    TEXTURE_WRAP_HORIZONTAL, TEXTURE_WRAP_VERTICAL, TRANSFORM_FEEDBACK_ACTIVE, TRIANGLE_STRIP, UNPACK_ALIGNMENT,
    UNPACK_ROW_LENGTH, UNPACK_SKIP_PIXELS, UNPACK_SKIP_ROWS, UNSIGNED_BYTE, VERTEX_ARRAY_BINDING, VERTEX_SHADER,
    VIEWPORT,
};
pub(crate) use errors::check_operation;
pub(crate) use es1_multisample::{
    destroy_context as destroy_es1_multisample_context, has_copy_texture as has_es1_multisample_texture,
};
pub use extensions::{extension_names, standard_name, system_has_extension};
pub(crate) use framebuffers::glBindVertexArray as bind_vertex_array_for_context;
pub use framebuffers::{
    framebuffer_function, glBindFramebuffer, glBindRenderbuffer, glBlendEquation, glBlendEquationSeparate,
    glBlendFuncSeparate, glCheckFramebufferStatus, glDeleteFramebuffers, glDeleteRenderbuffers,
    glFramebufferRenderbuffer, glFramebufferTexture2D, glGenFramebuffers, glGenRenderbuffers, glGenerateMipmap,
    glGetFramebufferAttachmentParameteriv, glGetRenderbufferParameteriv, glIsFramebuffer, glIsRenderbuffer,
    glRenderbufferStorage,
};
pub(crate) use library::system;
pub use library::{
    core_function, eglGetCurrentContext, eglGetCurrentDisplay, eglQueryContext, egl_library, extension_function,
    glActiveTexture, glAttachShader, glBindBuffer, glBindSampler, glBindTexture, glBindVertexArray, glBlitFramebuffer,
    glClear, glClearColor, glColorMask, glCompileShader, glCompressedTexImage2D, glCreateProgram, glCreateShader,
    glDeleteShader, glDisable, glDrawArrays, glEnable, glFinish, glGenTextures, glGenVertexArrays, glGetBooleanv,
    glGetBufferParameteriv, glGetBufferPointerv, glGetError, glGetFloatv, glGetIntegerv, glGetProgramInfoLog,
    glGetProgramiv, glGetShaderInfoLog, glGetShaderiv, glGetString, glGetTexLevelParameteriv, glGetUniformLocation,
    glInvalidateFramebuffer, glIsEnabled, glLinkProgram, glMapBufferRange, glPixelStorei, glReadPixels,
    glRenderbufferStorageMultisample, glScissor, glShaderSource, glTexImage2D, glTexParameterf, glTexParameterfv,
    glTexParameteri, glTexParameteriv, glTexSubImage2D, glUniform1f, glUniform1i, glUniform4fv, glUnmapBuffer,
    glUseProgram, glViewport, gles1_library, gles_library, required, Enum,
};
pub use shaders::move_global_initializers;
pub(crate) use textures::upload_compressed;

/// Registers translated OpenGL ES functions, Apple/OES/EXT aliases, and ES 1 extension entry points.
pub fn register(registry: &mut Registry) {
    if gles_library() == 0 || egl_library() == 0 {
        crate::log!("graphics: no OpenGL ES library on this system; drawing calls will stop the run");
        return;
    }
    for (apple, standard) in extensions::SAME_AS_STANDARD {
        let found = library::symbol(gles_library(), standard);
        let found = if found != 0 {
            found
        } else {
            library::get_proc_address(standard)
        };
        if found != 0 {
            registry.function(apple, found);
        }
    }
    registry.function("glGetError", errors::game_error as usize);
    registry.function("glGetStringi", extensions::get_string_indexed as usize);
    registry.function("glGetString", extensions::get_string as usize);
    registry.function("glGetIntegerv", extensions::get_integerv as usize);
    registry.function("glGetInteger64v", extensions::get_integer_sixty_four as usize);
    registry.function("glGetFloatv", extensions::get_float as usize);
    registry.function("glGetBooleanv", extensions::get_boolean as usize);
    registry.function("glDeleteRenderbuffers", framebuffers::delete_renderbuffers as usize);
    registry.function("glRenderbufferStorage", framebuffers::renderbuffer_storage as usize);
    registry.function(
        "glFramebufferRenderbuffer",
        framebuffers::framebuffer_renderbuffer as usize,
    );
    registry.function(
        "glFramebufferTexture2D",
        framebuffers::framebuffer_texture_two_dimensional as usize,
    );
    registry.function(
        "glCheckFramebufferStatus",
        framebuffers::check_framebuffer_status as usize,
    );
    registry.function(
        "glGetRenderbufferParameteriv",
        framebuffers::get_renderbuffer_parameteriv as usize,
    );
    registry.function(
        "glGetFramebufferAttachmentParameteriv",
        framebuffers::get_framebuffer_attachment_parameteriv as usize,
    );
    registry.function("glGenFramebuffers", framebuffers::gen_framebuffers as usize);
    registry.function("glDeleteFramebuffers", framebuffers::delete_framebuffers as usize);
    registry.function("glBindFramebuffer", framebuffers::bind_framebuffer as usize);
    registry.function(
        "glRenderbufferStorageMultisampleAPPLE",
        framebuffers::storage_multisample_apple as usize,
    );
    registry.function(
        "glResolveMultisampleFramebufferAPPLE",
        framebuffers::resolve_multisample_apple as usize,
    );
    registry.function("glMapBufferOES", framebuffers::map_buffer_oes as usize);
    registry.function("glTexImage2D", textures::tex_image_two_dimensional as usize);
    registry.function("glTexSubImage2D", textures::tex_sub_image_two_dimensional as usize);
    registry.function(
        "glCompressedTexImage2D",
        textures::compressed_tex_image_two_dimensional as usize,
    );
    registry.function(
        "glCompressedTexSubImage2D",
        textures::compressed_tex_sub_image_two_dimensional as usize,
    );
    registry.function("glTexStorage2D", textures::tex_storage_two_dimensional as usize);
    registry.function("glTexParameteri", textures::tex_parameter_int as usize);
    registry.function("glTexParameterf", textures::tex_parameter_float as usize);
    registry.function("glTexParameteriv", textures::tex_parameter_int_vector as usize);
    registry.function("glTexParameterfv", textures::tex_parameter_float_vector as usize);
    registry.function("glShaderSource", shaders::shader_source as usize);
    registry.function("glCompileShader", shaders::compile_shader as usize);
    registry.function("glLinkProgram", shaders::link_program as usize);
    registry.function("glLabelObjectEXT", shaders::debug_label as usize);
    registry.function("glGetObjectLabelEXT", shaders::debug_get_label as usize);
    registry.function("glInsertEventMarkerEXT", shaders::debug_marker as usize);
    registry.function("glPushGroupMarkerEXT", shaders::debug_marker as usize);
    registry.function("glPopGroupMarkerEXT", shaders::debug_pop as usize);
    registry.function("glDiscardFramebufferEXT", framebuffers::discard_framebuffer as usize);
    // Framebuffer functions go to the name the current context has (ES 1: OES).
    for (name, address) in framebuffers::framebuffer_family() {
        if registry.get(name).is_none() {
            registry.function(name, address);
        }
    }
    // An extension name of a standard function translated here takes the translation too.
    for (apple, standard) in extensions::SAME_AS_STANDARD {
        if let Some((address, Kind::Function)) = registry.get(standard) {
            registry.function(apple, address);
        }
    }
    for name in extensions::ES1_EXTENSION_FUNCTIONS {
        let found = library::symbol(gles1_library(), name);
        let found = if found != 0 {
            found
        } else {
            library::get_proc_address(name)
        };
        if found != 0 {
            registry.function(name, found);
        }
    }
}
