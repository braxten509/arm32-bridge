//! OpenGL ES 3 constants, dynamic system-call bindings, and Metal-to-GLES enum converters.
//!
//! Used by `super::{gles_backend, gles_blit_compute, gles_draw, gles_present, gles_textures}` to
//! share GLES 3 entry points and enum mappings in one place.
//!
//! Uses `super::constants` and `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: EGL and GLES 3 numeric constants, `system!` GLES 3 function declarations,
//! and enum conversion helpers.

use super::constants::{
    COMPARE_ALWAYS, COMPARE_EQUAL, COMPARE_GREATER, COMPARE_GREATER_EQUAL, COMPARE_LESS, COMPARE_LESS_EQUAL,
    COMPARE_NEVER, COMPARE_NOT_EQUAL, TEXTURE_TYPE_CUBE, TEXTURE_TYPE_CUBE_ARRAY, TEXTURE_TYPE_THREE_DIMENSIONAL,
    TEXTURE_TYPE_TWO_DIMENSIONAL_ARRAY, TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE_ARRAY,
};
use crate::apple::graphics::metal_shaders::ResourceKind;
use crate::apple::graphics::opengl::{system, Enum};

pub(super) const EGL_DRAW: i32 = 0x3059;
pub(super) const EGL_READ: i32 = 0x305A;
pub(super) const EGL_CONTEXT_CLIENT_VERSION: i32 = 0x3098;
pub(super) const EGL_WIDTH: i32 = 0x3057;
pub(super) const EGL_HEIGHT: i32 = 0x3056;
pub(super) const EGL_NONE: i32 = 0x3038;

pub(super) const GL_MAJOR_VERSION: Enum = 0x821B;
pub(super) const GL_MINOR_VERSION: Enum = 0x821C;
pub(super) const GL_UNIFORM_BUFFER_OFFSET_ALIGNMENT: Enum = 0x8A34;
pub(super) const GL_ARRAY_BUFFER: Enum = 0x8892;
pub(super) const GL_ELEMENT_ARRAY_BUFFER: Enum = 0x8893;
pub(super) const GL_COPY_READ_BUFFER: Enum = 0x8F36;
pub(super) const GL_COPY_WRITE_BUFFER: Enum = 0x8F37;
pub(super) const GL_UNIFORM_BUFFER: Enum = 0x8A11;
pub(super) const GL_SHADER_STORAGE_BUFFER: Enum = 0x90D2;
pub(super) const GL_DYNAMIC_DRAW: Enum = 0x88E8;
pub(super) const GL_MAP_READ_BIT: u32 = 0x0001;
pub(super) const GL_TEXTURE_TWO_DIMENSIONAL: Enum = 0x0DE1;
pub(super) const GL_TEXTURE_THREE_DIMENSIONAL: Enum = 0x806F;
pub(super) const GL_TEXTURE_TWO_DIMENSIONAL_ARRAY: Enum = 0x8C1A;
pub(super) const GL_TEXTURE_MULTISAMPLE: Enum = 0x9100;
pub(super) const GL_TEXTURE_MULTISAMPLE_ARRAY: Enum = 0x9102;
pub(super) const GL_TEXTURE_CUBE_MAP: Enum = 0x8513;
pub(super) const GL_TEXTURE_CUBE_MAP_ARRAY: Enum = 0x9009;
pub(super) const GL_TEXTURE_CUBE_MAP_POSITIVE_X: Enum = 0x8515;
pub(super) const GL_TEXTURE_MIN_FILTER: Enum = 0x2801;
pub(super) const GL_TEXTURE_MAG_FILTER: Enum = 0x2800;
pub(super) const GL_TEXTURE_WRAP_HORIZONTAL: Enum = 0x2802;
pub(super) const GL_TEXTURE_WRAP_VERTICAL: Enum = 0x2803;
pub(super) const GL_TEXTURE_WRAP_DEPTH: Enum = 0x8072;
pub(super) const GL_TEXTURE_MIN_LOD: Enum = 0x813A;
pub(super) const GL_TEXTURE_MAX_LOD: Enum = 0x813B;
pub(super) const GL_TEXTURE_COMPARE_MODE: Enum = 0x884C;
pub(super) const GL_TEXTURE_COMPARE_FUNC: Enum = 0x884D;
pub(super) const GL_COMPARE_REF_TO_TEXTURE: i32 = 0x884E;
pub(super) const GL_TEXTURE_BASE_LEVEL: Enum = 0x813C;
pub(super) const GL_TEXTURE_MAX_LEVEL: Enum = 0x813D;
/// The first of four, for red, green, blue and alpha.
pub(super) const GL_TEXTURE_SWIZZLE_RED: Enum = 0x8E42;
/// What `GL_TEXTURE_SWIZZLE_*` takes for each `MTLTextureSwizzle`: zero, one, red, green, blue, alpha.
pub(super) const GL_CHANNEL_SOURCES: [i32; 6] = [0, 1, 0x1903, 0x1904, 0x1905, 0x1906];
pub(super) const GL_NEAREST: i32 = 0x2600;
pub(super) const GL_LINEAR: i32 = 0x2601;
pub(super) const GL_NEAREST_MIPMAP_NEAREST: i32 = 0x2700;
pub(super) const GL_LINEAR_MIPMAP_NEAREST: i32 = 0x2701;
pub(super) const GL_NEAREST_MIPMAP_LINEAR: i32 = 0x2702;
pub(super) const GL_LINEAR_MIPMAP_LINEAR: i32 = 0x2703;
pub(super) const GL_CLAMP_TO_EDGE: i32 = 0x812F;
pub(super) const GL_REPEAT: i32 = 0x2901;
pub(super) const GL_MIRRORED_REPEAT: i32 = 0x8370;
pub(super) const GL_COMPUTE_SHADER: Enum = 0x91B9;
pub(super) const GL_INVALID_INDEX: u32 = u32::MAX;

system! {
    glGenBuffers(count: i32, out: *mut u32);
    glDeleteBuffers(count: i32, buffers: *const u32);
    glBufferData(target: Enum, size: isize, data: *const u8, usage: Enum);
    glBufferSubData(target: Enum, offset: isize, size: isize, data: *const u8);
    glCopyBufferSubData(
        read_target: Enum,
        write_target: Enum,
        read_offset: isize,
        write_offset: isize,
        size: isize
    );
    glBindBufferRange(target: Enum, index: u32, buffer: u32, offset: isize, size: isize);
    glDeleteTextures(count: i32, textures: *const u32);
    glTexStorage2D(target: Enum, levels: i32, internal: Enum, width: i32, height: i32);
    glTexStorage3D(target: Enum, levels: i32, internal: Enum, width: i32, height: i32, depth: i32);
    glTexSubImage3D(
        target: Enum,
        level: i32,
        x: i32,
        y: i32,
        z: i32,
        width: i32,
        height: i32,
        depth: i32,
        format: Enum,
        kind: Enum,
        data: *const u8
    );
    glCompressedTexSubImage3D(
        target: Enum,
        level: i32,
        x: i32,
        y: i32,
        z: i32,
        width: i32,
        height: i32,
        depth: i32,
        format: Enum,
        size: i32,
        data: *const u8
    );
    glCompressedTexSubImage2D(
        target: Enum,
        level: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        format: Enum,
        size: i32,
        data: *const u8
    );
    glGenSamplers(count: i32, out: *mut u32);
    glDeleteSamplers(count: i32, samplers: *const u32);
    glSamplerParameteri(sampler: u32, name: Enum, value: i32);
    glSamplerParameterf(sampler: u32, name: Enum, value: f32);
    glSamplerParameterfv(sampler: u32, name: Enum, values: *const f32);
    glDeleteProgram(program: u32);
    glGetUniformBlockIndex(program: u32, name: *const libc::c_char) -> u32;
    glUniformBlockBinding(program: u32, block_index: u32, binding_point: u32);
    glEnableVertexAttribArray(index: u32);
    glDisableVertexAttribArray(index: u32);
    glVertexAttribPointer(
        index: u32,
        size: i32,
        kind: Enum,
        normalized: u8,
        stride: i32,
        pointer: usize
    );
    glVertexAttribIPointer(index: u32, size: i32, kind: Enum, stride: i32, pointer: usize);
    glVertexAttribDivisor(index: u32, divisor: u32);
    glDrawArraysInstanced(mode: Enum, first: i32, count: i32, instances: i32);
    glDrawElementsInstanced(mode: Enum, count: i32, kind: Enum, indices: usize, instances: i32);
    glDrawBuffers(count: i32, buffers: *const Enum);
    glFramebufferTextureLayer(target: Enum, attachment: Enum, texture: u32, level: i32, layer: i32);
    glClearBufferfv(buffer: Enum, draw_buffer: i32, value: *const f32);
    glClearBufferfi(buffer: Enum, draw_buffer: i32, depth: f32, stencil: i32);
    glClearBufferiv(buffer: Enum, draw_buffer: i32, value: *const i32);
    glClearBufferuiv(buffer: Enum, draw_buffer: i32, value: *const u32);
    glUniform2f(location: i32, first: f32, second: f32);
    glUniform3ui(location: i32, first: u32, second: u32, third: u32);
    glUniform4iv(location: i32, count: i32, values: *const i32);
    glDepthFunc(function: Enum);
    glDepthMask(enabled: u8);
    glDepthRangef(near: f32, far: f32);
    glStencilFuncSeparate(face: Enum, function: Enum, reference: i32, mask: u32);
    glStencilOpSeparate(face: Enum, fail: Enum, depth_fail: Enum, pass: Enum);
    glStencilMaskSeparate(face: Enum, mask: u32);
    glBlendColor(red: f32, green: f32, blue: f32, alpha: f32);
    glCullFace(mode: Enum);
    glFrontFace(mode: Enum);
    glPolygonOffset(factor: f32, units: f32);
    glGenQueries(count: i32, out: *mut u32);
    glDeleteQueries(count: i32, queries: *const u32);
    glBeginQuery(target: Enum, query: u32);
    glEndQuery(target: Enum);
    glGetQueryObjectuiv(query: u32, name: Enum, out: *mut u32);
    glFenceSync(condition: Enum, flags: u32) -> usize;
    glClientWaitSync(fence: usize, flags: u32, nanoseconds: u64) -> Enum;
    glDeleteSync(fence: usize);
}

/// Waits for all submitted OpenGL ES commands on the current context to finish on the GPU.
pub(super) fn wait_gpu_fence() {
    const GL_SYNC_GPU_COMMANDS_COMPLETE: Enum = 0x9117;
    const GL_SYNC_FLUSH_COMMANDS_BIT: u32 = 0x0000_0001;
    const GL_TIMEOUT_IGNORED: u64 = u64::MAX;
    const GL_TIMEOUT_EXPIRED: Enum = 0x911B;
    const GL_WAIT_FAILED: Enum = 0x911D;
    if let (Some(fence_address), Some(wait_address), Some(delete_address)) = (
        crate::apple::graphics::opengl::core_function("glFenceSync"),
        crate::apple::graphics::opengl::core_function("glClientWaitSync"),
        crate::apple::graphics::opengl::core_function("glDeleteSync"),
    ) {
        // SAFETY: the Metal EGL context is current and these are standard GLES 3.0 entry points.
        unsafe {
            let gl_fence_sync: unsafe extern "C" fn(Enum, u32) -> *mut libc::c_void =
                std::mem::transmute(fence_address);
            let gl_client_wait_sync: unsafe extern "C" fn(*mut libc::c_void, u32, u64) -> Enum =
                std::mem::transmute(wait_address);
            let gl_delete_sync: unsafe extern "C" fn(*mut libc::c_void) = std::mem::transmute(delete_address);
            let sync = gl_fence_sync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
            if !sync.is_null() {
                let status = gl_client_wait_sync(sync, GL_SYNC_FLUSH_COMMANDS_BIT, GL_TIMEOUT_IGNORED);
                gl_delete_sync(sync);
                if status != GL_TIMEOUT_EXPIRED && status != GL_WAIT_FAILED {
                    return;
                }
            }
        }
    }
    unsafe { crate::apple::graphics::opengl::glFinish() };
}

/// Returns the GLES 3 texture target enum for an `MTLTextureType`.
pub(super) fn texture_target_for(texture_type: usize) -> Enum {
    match texture_type {
        TEXTURE_TYPE_CUBE => GL_TEXTURE_CUBE_MAP,
        TEXTURE_TYPE_CUBE_ARRAY => GL_TEXTURE_CUBE_MAP_ARRAY,
        TEXTURE_TYPE_TWO_DIMENSIONAL_ARRAY => GL_TEXTURE_TWO_DIMENSIONAL_ARRAY,
        TEXTURE_TYPE_THREE_DIMENSIONAL => GL_TEXTURE_THREE_DIMENSIONAL,
        TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE_ARRAY => GL_TEXTURE_MULTISAMPLE_ARRAY,
        _ => GL_TEXTURE_TWO_DIMENSIONAL,
    }
}

/// Returns the GLES 3 texture target enum for a shader `ResourceKind`.
pub(super) fn target_for_resource_kind(kind: &ResourceKind) -> Enum {
    match kind {
        ResourceKind::TextureCube => GL_TEXTURE_CUBE_MAP,
        ResourceKind::TextureCubeArray => GL_TEXTURE_CUBE_MAP_ARRAY,
        ResourceKind::Texture3D => GL_TEXTURE_THREE_DIMENSIONAL,
        ResourceKind::Texture2DArray => GL_TEXTURE_TWO_DIMENSIONAL_ARRAY,
        ResourceKind::Texture2DSamples => GL_TEXTURE_MULTISAMPLE,
        ResourceKind::Texture2DSamplesArray => GL_TEXTURE_MULTISAMPLE_ARRAY,
        _ => GL_TEXTURE_TWO_DIMENSIONAL,
    }
}

/// Converts an `MTLCompareFunction` to its GLES 3 comparison enum.
pub(super) fn gl_compare_func(function: usize) -> Enum {
    match function {
        COMPARE_NEVER => 0x0200,
        COMPARE_LESS => 0x0201,
        COMPARE_EQUAL => 0x0202,
        COMPARE_LESS_EQUAL => 0x0203,
        COMPARE_GREATER => 0x0204,
        COMPARE_NOT_EQUAL => 0x0205,
        COMPARE_GREATER_EQUAL => 0x0206,
        COMPARE_ALWAYS => 0x0207,
        _ => 0x0207,
    }
}
