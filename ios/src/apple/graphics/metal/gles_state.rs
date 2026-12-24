//! OpenGL ES 3 fixed-function state, FBO attachment/clear/resolve, and vertex format helpers.
//!
//! Used by `super::gles_draw` to apply `ColorAttachmentBlend` and `DepthStencilSpec` states,
//! attach/clear/resolve render-pass FBO targets, and decode `MTLPrimitiveType`/`MTLVertexFormat`.
//!
//! Uses `super::{backend, constants, gles_backend, gles_symbols, gles_textures}` and
//! `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: GL constants, `apply_blend_state`, `apply_depth_stencil_state`,
//! FBO attach/clear/resolve helpers, and primitive/vertex-format decoders.

use super::backend::{ColorAttachmentBlend, DepthStencilSpec, RenderAttachmentSpec, RenderPassSpec, StencilOpSpec};
use super::constants::{
    pixel_format_info, BLEND_FACTOR_BLEND_ALPHA, BLEND_FACTOR_BLEND_COLOR, BLEND_FACTOR_DESTINATION_ALPHA,
    BLEND_FACTOR_DESTINATION_COLOR, BLEND_FACTOR_ONE, BLEND_FACTOR_ONE_MINUS_BLEND_ALPHA,
    BLEND_FACTOR_ONE_MINUS_BLEND_COLOR, BLEND_FACTOR_ONE_MINUS_DESTINATION_ALPHA,
    BLEND_FACTOR_ONE_MINUS_DESTINATION_COLOR, BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA, BLEND_FACTOR_ONE_MINUS_SOURCE_COLOR,
    BLEND_FACTOR_SOURCE_ALPHA, BLEND_FACTOR_SOURCE_ALPHA_SATURATED, BLEND_FACTOR_SOURCE_COLOR, BLEND_FACTOR_ZERO,
    BLEND_OPERATION_ADD, BLEND_OPERATION_MAX, BLEND_OPERATION_MIN, BLEND_OPERATION_REVERSE_SUBTRACT,
    BLEND_OPERATION_SUBTRACT, COMPARE_ALWAYS, LOAD_ACTION_CLEAR, PRIMITIVE_LINE, PRIMITIVE_LINE_STRIP, PRIMITIVE_POINT,
    PRIMITIVE_TRIANGLE_STRIP, STENCIL_DECREMENT_CLAMP, STENCIL_DECREMENT_WRAP, STENCIL_INCREMENT_CLAMP,
    STENCIL_INCREMENT_WRAP, STENCIL_INVERT, STENCIL_KEEP, STENCIL_REPLACE, STENCIL_ZERO,
    STORE_ACTION_MULTISAMPLE_RESOLVE, STORE_ACTION_STORE_AND_MULTISAMPLE_RESOLVE,
};
use super::gles_backend::GlesState;
use super::gles_symbols::{
    glClearBufferfi, glClearBufferfv, glClearBufferiv, glDepthFunc, glDepthMask, glStencilFuncSeparate,
    glStencilMaskSeparate, glStencilOpSeparate, gl_compare_func, GL_TEXTURE_TWO_DIMENSIONAL,
};
use super::gles_textures::attach_texture_raw;
use crate::apple::graphics::opengl::{self, Enum};

pub(super) const GL_FRONT: Enum = 0x0404;
pub(super) const GL_BACK: Enum = 0x0405;
const GL_COLOR: Enum = 0x1800;
const GL_DEPTH: Enum = 0x1801;
const GL_STENCIL: Enum = 0x1802;
const GL_DEPTH_STENCIL: Enum = 0x84F9;
const GL_DEPTH_ATTACHMENT: Enum = 0x8D00;
const GL_STENCIL_ATTACHMENT: Enum = 0x8D20;
const GL_DEPTH_STENCIL_ATTACHMENT: Enum = 0x821A;

/// Applies blend equation, blend factors, and RGBA color write mask for an attachment.
pub(super) fn apply_blend_state(attachment: &ColorAttachmentBlend) {
    unsafe {
        if attachment.blending_enabled {
            opengl::glEnable(opengl::BLEND);
            opengl::glBlendEquationSeparate(
                gl_blend_operation(attachment.rgb_operation),
                gl_blend_operation(attachment.alpha_operation),
            );
            opengl::glBlendFuncSeparate(
                gl_blend_factor(attachment.source_rgb_factor),
                gl_blend_factor(attachment.destination_rgb_factor),
                gl_blend_factor(attachment.source_alpha_factor),
                gl_blend_factor(attachment.destination_alpha_factor),
            );
        } else {
            opengl::glDisable(opengl::BLEND);
        }
        opengl::glColorMask(
            u8::from(attachment.write_mask & 8 != 0),
            u8::from(attachment.write_mask & 4 != 0),
            u8::from(attachment.write_mask & 2 != 0),
            u8::from(attachment.write_mask & 1 != 0),
        );
    }
}

/// Applies depth test, depth write mask, and separate front/back stencil rules.
pub(super) fn apply_depth_stencil_state(spec: &DepthStencilSpec, front_reference: u32, back_reference: u32) {
    unsafe {
        if spec.depth_compare != COMPARE_ALWAYS || spec.depth_write_enabled {
            opengl::glEnable(opengl::DEPTH_TEST);
            glDepthFunc(gl_compare_func(spec.depth_compare));
        } else {
            opengl::glDisable(opengl::DEPTH_TEST);
        }
        glDepthMask(u8::from(spec.depth_write_enabled));

        if spec.front_stencil.is_some() || spec.back_stencil.is_some() {
            opengl::glEnable(opengl::STENCIL_TEST);
            let front = spec.front_stencil.unwrap_or_default();
            let back = spec.back_stencil.unwrap_or_default();
            apply_stencil_face(GL_FRONT, &front, front_reference);
            apply_stencil_face(GL_BACK, &back, back_reference);
        } else {
            opengl::glDisable(opengl::STENCIL_TEST);
        }
    }
}

/// Maps `MTLPrimitiveType` to its GLES 3 primitive topology enum.
pub(super) fn gl_primitive_mode(primitive: usize) -> Enum {
    match primitive {
        PRIMITIVE_POINT => 0x0000,
        PRIMITIVE_LINE => 0x0001,
        PRIMITIVE_LINE_STRIP => 0x0003,
        PRIMITIVE_TRIANGLE_STRIP => 0x0005,
        _ => 0x0004,
    }
}

/// Decodes an Apple `MTLVertexFormat` into `(components, gl_type, normalized, is_integer)`.
pub(super) fn decode_vertex_format(format: usize) -> (i32, Enum, bool, bool) {
    match format {
        1 => (2, 0x1401, false, true),
        2 => (3, 0x1401, false, true),
        3 => (4, 0x1401, false, true),
        4 => (2, 0x1400, false, true),
        5 => (3, 0x1400, false, true),
        6 => (4, 0x1400, false, true),
        7 => (2, 0x1401, true, false),
        8 => (3, 0x1401, true, false),
        9 | 42 => (4, 0x1401, true, false),
        10 => (2, 0x1400, true, false),
        11 => (3, 0x1400, true, false),
        12 => (4, 0x1400, true, false),
        13 => (2, 0x1403, false, true),
        14 => (3, 0x1403, false, true),
        15 => (4, 0x1403, false, true),
        16 => (2, 0x1402, false, true),
        17 => (3, 0x1402, false, true),
        18 => (4, 0x1402, false, true),
        19 => (2, 0x1403, true, false),
        20 => (3, 0x1403, true, false),
        21 => (4, 0x1403, true, false),
        22 => (2, 0x1402, true, false),
        23 => (3, 0x1402, true, false),
        24 => (4, 0x1402, true, false),
        25 => (2, 0x140B, false, false),
        26 => (3, 0x140B, false, false),
        27 => (4, 0x140B, false, false),
        28 => (1, 0x1406, false, false),
        29 => (2, 0x1406, false, false),
        30 => (3, 0x1406, false, false),
        31 => (4, 0x1406, false, false),
        32 => (1, 0x1404, false, true),
        33 => (2, 0x1404, false, true),
        34 => (3, 0x1404, false, true),
        35 => (4, 0x1404, false, true),
        36 => (1, 0x1405, false, true),
        37 => (2, 0x1405, false, true),
        38 => (3, 0x1405, false, true),
        39 => (4, 0x1405, false, true),
        40 => (4, 0x8D9F, true, false),
        41 => (4, 0x8368, true, false),
        45 => (1, 0x1401, false, true),
        46 => (1, 0x1400, false, true),
        47 => (1, 0x1401, true, false),
        48 => (1, 0x1400, true, false),
        49 => (1, 0x1403, false, true),
        50 => (1, 0x1402, false, true),
        51 => (1, 0x1403, true, false),
        52 => (1, 0x1402, true, false),
        53 => (1, 0x140B, false, false),
        _ => (4, 0x1406, false, false),
    }
}

unsafe fn apply_stencil_face(face: Enum, spec: &StencilOpSpec, reference: u32) {
    glStencilFuncSeparate(
        face,
        gl_compare_func(spec.compare_function),
        reference as i32,
        spec.read_mask,
    );
    glStencilOpSeparate(
        face,
        gl_stencil_operation(spec.stencil_failure),
        gl_stencil_operation(spec.depth_failure),
        gl_stencil_operation(spec.depth_stencil_pass),
    );
    glStencilMaskSeparate(face, spec.write_mask);
}

fn gl_blend_operation(operation: usize) -> Enum {
    match operation {
        BLEND_OPERATION_SUBTRACT => 0x800A,
        BLEND_OPERATION_REVERSE_SUBTRACT => 0x800B,
        BLEND_OPERATION_MIN => 0x8007,
        BLEND_OPERATION_MAX => 0x8008,
        BLEND_OPERATION_ADD => 0x8006,
        _ => 0x8006,
    }
}

fn gl_blend_factor(factor: usize) -> Enum {
    match factor {
        BLEND_FACTOR_ZERO => 0,
        BLEND_FACTOR_ONE => 1,
        BLEND_FACTOR_SOURCE_COLOR => 0x0300,
        BLEND_FACTOR_ONE_MINUS_SOURCE_COLOR => 0x0301,
        BLEND_FACTOR_SOURCE_ALPHA => 0x0302,
        BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA => 0x0303,
        BLEND_FACTOR_DESTINATION_ALPHA => 0x0304,
        BLEND_FACTOR_ONE_MINUS_DESTINATION_ALPHA => 0x0305,
        BLEND_FACTOR_DESTINATION_COLOR => 0x0306,
        BLEND_FACTOR_ONE_MINUS_DESTINATION_COLOR => 0x0307,
        BLEND_FACTOR_SOURCE_ALPHA_SATURATED => 0x0308,
        BLEND_FACTOR_BLEND_COLOR => 0x8001,
        BLEND_FACTOR_ONE_MINUS_BLEND_COLOR => 0x8002,
        BLEND_FACTOR_BLEND_ALPHA => 0x8003,
        BLEND_FACTOR_ONE_MINUS_BLEND_ALPHA => 0x8004,
        _ => 1,
    }
}

fn gl_stencil_operation(operation: usize) -> Enum {
    match operation {
        STENCIL_ZERO => 0,
        STENCIL_REPLACE => 0x1E01,
        STENCIL_INCREMENT_CLAMP => 0x1E02,
        STENCIL_DECREMENT_CLAMP => 0x1E03,
        STENCIL_INVERT => 0x150A,
        STENCIL_INCREMENT_WRAP => 0x8507,
        STENCIL_DECREMENT_WRAP => 0x8508,
        STENCIL_KEEP => 0x1E00,
        _ => 0x1E00,
    }
}

/// Attaches a Metal render-pass texture attachment to `target` at `attachment_point`.
pub(super) fn attach_to_fbo(
    state: &GlesState,
    target: Enum,
    attachment_point: Enum,
    attachment: &RenderAttachmentSpec,
) {
    if let Some(texture) = state.textures.get(&attachment.texture_handle) {
        attach_texture_raw(
            target,
            attachment_point,
            texture.gl_name,
            texture.target,
            attachment.level,
            attachment.slice,
        );
    }
}

/// Binds the depth and stencil attachments of `pass` onto the active framebuffer.
pub(super) fn attach_depth_stencil(state: &GlesState, pass: &RenderPassSpec) {
    unsafe {
        opengl::glFramebufferTexture2D(
            opengl::FRAMEBUFFER,
            GL_DEPTH_STENCIL_ATTACHMENT,
            GL_TEXTURE_TWO_DIMENSIONAL,
            0,
            0,
        );
        opengl::glFramebufferTexture2D(
            opengl::FRAMEBUFFER,
            GL_DEPTH_ATTACHMENT,
            GL_TEXTURE_TWO_DIMENSIONAL,
            0,
            0,
        );
        opengl::glFramebufferTexture2D(
            opengl::FRAMEBUFFER,
            GL_STENCIL_ATTACHMENT,
            GL_TEXTURE_TWO_DIMENSIONAL,
            0,
            0,
        );
    }
    match (&pass.depth_attachment, &pass.stencil_attachment) {
        (Some(depth), Some(stencil)) if depth.texture_handle == stencil.texture_handle => {
            attach_to_fbo(state, opengl::FRAMEBUFFER, GL_DEPTH_STENCIL_ATTACHMENT, depth);
        }
        (depth_option, stencil_option) => {
            if let Some(depth) = depth_option {
                let point = if pixel_format_info(depth.texture_spec.pixel_format).is_stencil {
                    GL_DEPTH_STENCIL_ATTACHMENT
                } else {
                    GL_DEPTH_ATTACHMENT
                };
                attach_to_fbo(state, opengl::FRAMEBUFFER, point, depth);
            }
            if let Some(stencil) = stencil_option {
                let same_as_depth = depth_option.as_ref().is_some_and(|depth| {
                    depth.texture_handle == stencil.texture_handle
                        || pixel_format_info(depth.texture_spec.pixel_format).is_stencil
                });
                if !same_as_depth {
                    attach_to_fbo(state, opengl::FRAMEBUFFER, GL_STENCIL_ATTACHMENT, stencil);
                }
            }
        }
    }
}

/// Clears every color, depth, and stencil attachment configured with `MTLLoadActionClear`.
pub(super) fn apply_pass_clears(pass: &RenderPassSpec) {
    unsafe {
        opengl::glDisable(opengl::SCISSOR_TEST);
        opengl::glColorMask(1, 1, 1, 1);
        glDepthMask(1);
        glStencilMaskSeparate(GL_FRONT, u32::MAX);
        glStencilMaskSeparate(GL_BACK, u32::MAX);
        for (slot, attachment) in pass.color_attachments.iter().enumerate() {
            if let Some(attachment) = attachment {
                if attachment.load_action == LOAD_ACTION_CLEAR {
                    let color = [
                        attachment.clear_color.red as f32,
                        attachment.clear_color.green as f32,
                        attachment.clear_color.blue as f32,
                        attachment.clear_color.alpha as f32,
                    ];
                    glClearBufferfv(GL_COLOR, slot as i32, color.as_ptr());
                }
            }
        }
        let clear_depth = pass
            .depth_attachment
            .as_ref()
            .filter(|attachment| attachment.load_action == LOAD_ACTION_CLEAR)
            .map(|attachment| attachment.clear_depth as f32);
        let clear_stencil = pass
            .stencil_attachment
            .as_ref()
            .filter(|attachment| attachment.load_action == LOAD_ACTION_CLEAR)
            .map(|attachment| attachment.clear_stencil as i32);
        match (clear_depth, clear_stencil) {
            (Some(depth), Some(stencil)) => glClearBufferfi(GL_DEPTH_STENCIL, 0, depth, stencil),
            (Some(depth), None) => glClearBufferfv(GL_DEPTH, 0, &depth),
            (None, Some(stencil)) => glClearBufferiv(GL_STENCIL, 0, &stencil),
            (None, None) => {}
        }
    }
}

/// Copies resolved color attachments into their destination textures at pass end.
pub(super) fn resolve_attachments(state: &GlesState, pass: &RenderPassSpec) {
    for attachment in pass.color_attachments.iter().flatten() {
        let should_resolve = matches!(
            attachment.store_action,
            STORE_ACTION_MULTISAMPLE_RESOLVE | STORE_ACTION_STORE_AND_MULTISAMPLE_RESOLVE
        );
        let (Some(resolve_handle), true) = (attachment.resolve_handle, should_resolve) else {
            continue;
        };
        let (Some(source), Some(destination)) = (
            state.textures.get(&attachment.texture_handle),
            state.textures.get(&resolve_handle),
        ) else {
            continue;
        };
        unsafe {
            opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, state.read_fbo);
            opengl::glFramebufferTexture2D(
                opengl::READ_FRAMEBUFFER,
                opengl::COLOR_ATTACHMENT0,
                GL_TEXTURE_TWO_DIMENSIONAL,
                source.gl_name,
                0,
            );
            opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, state.draw_fbo);
            opengl::glFramebufferTexture2D(
                opengl::DRAW_FRAMEBUFFER,
                opengl::COLOR_ATTACHMENT0,
                GL_TEXTURE_TWO_DIMENSIONAL,
                destination.gl_name,
                0,
            );
            opengl::glDisable(opengl::SCISSOR_TEST);
            opengl::glBlitFramebuffer(
                0,
                0,
                pass.width as i32,
                pass.height as i32,
                0,
                0,
                pass.width as i32,
                pass.height as i32,
                opengl::COLOR_BUFFER_BIT,
                opengl::NEAREST,
            );
            opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, 0);
            opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, 0);
        }
    }
}
