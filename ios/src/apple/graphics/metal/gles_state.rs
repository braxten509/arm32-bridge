//! OpenGL ES 3 fixed-function state, FBO attachment/clear/resolve, and vertex format helpers.
//!
//! Used by `super::gles_draw` to apply `ColorAttachmentBlend` and `DepthStencilSpec` states,
//! attach/clear/resolve render-pass FBO targets, and decode `MTLPrimitiveType`/`MTLVertexFormat`.
//!
//! Uses `super::{backend, constants, gles_backend, gles_symbols, gles_textures}` and
//! `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: GL constants, `DrawAbilities`, `apply_blend_states`, `apply_depth_stencil_state`,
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
use super::gles_joined_depth::{holds_both, is_joined};
use super::gles_repack::quantize_clear_float;
use super::gles_symbols::{
    glClearBufferfi, glClearBufferfv, glClearBufferiv, glClearBufferuiv, glDepthFunc, glDepthMask, glDrawBuffers,
    glPolygonOffset, glStencilFuncSeparate, glStencilMaskSeparate, glStencilOpSeparate, gl_compare_func,
    GL_TEXTURE_TWO_DIMENSIONAL,
};
use super::gles_textures::attach_texture_raw;
use crate::apple::graphics::opengl::{self, Enum};

pub(super) const GL_FRONT: Enum = 0x0404;
pub(super) const GL_BACK: Enum = 0x0405;
const GL_DEPTH_CLAMP: Enum = 0x864F;
const GL_FIRST_CLIP_PLANE: Enum = 0x3000;
const GL_COLOR: Enum = 0x1800;
const GL_DEPTH: Enum = 0x1801;
const GL_STENCIL: Enum = 0x1802;
const GL_DEPTH_STENCIL: Enum = 0x84F9;
const GL_DEPTH_ATTACHMENT: Enum = 0x8D00;
const GL_STENCIL_ATTACHMENT: Enum = 0x8D20;
const GL_DEPTH_STENCIL_ATTACHMENT: Enum = 0x821A;
const GL_RED_INTEGER: Enum = 0x8D94;
const GL_RG_INTEGER: Enum = 0x8228;
const GL_RGBA_INTEGER: Enum = 0x8D99;
const GL_BYTE: Enum = 0x1400;
const GL_SHORT: Enum = 0x1402;
const GL_INT: Enum = 0x1404;
const GL_NONE_ATTACHMENT: Enum = 0;

/// Blend calls that set one color target of several, from OpenGL ES 3.2.
#[derive(Clone, Copy)]
struct PerTargetBlend {
    enable: unsafe extern "C" fn(Enum, u32),
    disable: unsafe extern "C" fn(Enum, u32),
    equation: unsafe extern "C" fn(u32, Enum, Enum),
    factors: unsafe extern "C" fn(u32, Enum, Enum, Enum, Enum),
    mask: unsafe extern "C" fn(u32, u8, u8, u8, u8),
}

/// Drawing calls the graphics chip offers beyond plain OpenGL ES 3.0.
#[derive(Default)]
pub(super) struct DrawAbilities {
    per_target: Option<PerTargetBlend>,
    limited_bias: Option<unsafe extern "C" fn(f32, f32, f32)>,
    /// Draws with a number added to every index, which the shader's vertex number then includes.
    pub(super) base_vertex: Option<DrawBaseVertex>,
    /// Copies pixels of any format from texture to texture.
    pub(super) copy_image: Option<CopyImage>,
    /// Whether pixels outside the depth range are clamped, on a chip that can.
    depth_clamp: Option<std::cell::Cell<bool>>,
    /// How many of a vertex shader's own clipping planes are switched on.
    clip_planes: std::cell::Cell<u32>,
}

pub(super) type DrawBaseVertex = unsafe extern "C" fn(Enum, i32, Enum, usize, i32, i32);
/// Takes name, target, level and a corner for both textures, then the size.
#[rustfmt::skip]
pub(super) type CopyImage = unsafe extern "C" fn(
    u32, Enum, i32, i32, i32, i32,
    u32, Enum, i32, i32, i32, i32,
    i32, i32, i32,
);

/// A function OpenGL ES 3.2 has, and older chips may offer as an extension.
fn newer_function(version: (i32, i32), name: &str, extension: &str) -> Option<usize> {
    if version >= (3, 2) {
        return opengl::core_function(name);
    }
    extension_function(name, extension)
}

/// A function that a chip may offer as an extension of either kind.
pub(super) fn extension_function(name: &str, extension: &str) -> Option<usize> {
    ["EXT", "OES"]
        .iter()
        .find(|maker| opengl::system_has_extension(&format!("GL_{maker}_{extension}")))
        .and_then(|maker| opengl::extension_function(&format!("{name}{maker}")))
}

impl DrawAbilities {
    /// Asks the system; Metal's context must be current.
    pub(super) fn find(version: (i32, i32)) -> Self {
        let names = [
            "glEnablei",
            "glDisablei",
            "glBlendEquationSeparatei",
            "glBlendFuncSeparatei",
            "glColorMaski",
        ];
        let functions = names.map(|name| (version >= (3, 2)).then(|| opengl::core_function(name)).flatten());
        let per_target = match functions {
            [Some(enable), Some(disable), Some(equation), Some(factors), Some(mask)] => unsafe {
                Some(PerTargetBlend {
                    enable: std::mem::transmute::<usize, unsafe extern "C" fn(Enum, u32)>(enable),
                    disable: std::mem::transmute::<usize, unsafe extern "C" fn(Enum, u32)>(disable),
                    equation: std::mem::transmute::<usize, unsafe extern "C" fn(u32, Enum, Enum)>(equation),
                    factors: std::mem::transmute::<usize, unsafe extern "C" fn(u32, Enum, Enum, Enum, Enum)>(factors),
                    mask: std::mem::transmute::<usize, unsafe extern "C" fn(u32, u8, u8, u8, u8)>(mask),
                })
            },
            _ => None,
        };
        let limited_bias = opengl::system_has_extension("GL_EXT_polygon_offset_clamp")
            .then(|| opengl::extension_function("glPolygonOffsetClampEXT"))
            .flatten()
            .map(|address| unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(f32, f32, f32)>(address) });
        let base_vertex = newer_function(
            version,
            "glDrawElementsInstancedBaseVertex",
            "draw_elements_base_vertex",
        );
        let copy_image = newer_function(version, "glCopyImageSubData", "copy_image");
        Self {
            per_target,
            limited_bias,
            base_vertex: base_vertex.map(|address| unsafe { std::mem::transmute::<usize, DrawBaseVertex>(address) }),
            copy_image: copy_image.map(|address| unsafe { std::mem::transmute::<usize, CopyImage>(address) }),
            depth_clamp: opengl::system_has_extension("GL_EXT_depth_clamp").then(Default::default),
            clip_planes: std::cell::Cell::new(0),
        }
    }

    /// Metal's `MTLDepthClipModeClamp`, which shadow maps use for what is behind their near side.
    pub(super) fn clamp_depth(&self, wanted: bool) {
        let Some(now) = &self.depth_clamp else { return };
        if now.replace(wanted) != wanted {
            unsafe {
                match wanted {
                    true => opengl::glEnable(GL_DEPTH_CLAMP),
                    false => opengl::glDisable(GL_DEPTH_CLAMP),
                }
            }
        }
    }

    /// Switches on the clipping planes a shader sets, which Metal has on by itself, and no others.
    pub(super) fn use_clip_planes(&self, wanted: u32) {
        let before = self.clip_planes.replace(wanted);
        for plane in 0..before.max(wanted) {
            match (plane < before, plane < wanted) {
                (false, true) => unsafe { opengl::glEnable(GL_FIRST_CLIP_PLANE + plane) },
                (true, false) => unsafe { opengl::glDisable(GL_FIRST_CLIP_PLANE + plane) },
                _ => {}
            }
        }
    }

    /// Moves depths by a constant and by slope, no further than `limit` when that is not zero.
    pub(super) fn set_depth_bias(&self, bias: f32, slope_scale: f32, limit: f32) {
        unsafe {
            if bias == 0.0 && slope_scale == 0.0 {
                opengl::glDisable(opengl::POLYGON_OFFSET_FILL);
                return;
            }
            opengl::glEnable(opengl::POLYGON_OFFSET_FILL);
            match self.limited_bias {
                Some(limited) if limit != 0.0 => limited(slope_scale, bias, limit),
                _ => glPolygonOffset(slope_scale, bias),
            }
        }
    }
}

/// Applies each color target's blending and write mask.
///
/// Chips without per-target calls use the first target's rules for all.
pub(super) fn apply_blend_states(abilities: &DrawAbilities, attachments: &[ColorAttachmentBlend]) {
    let Some(first) = attachments.first() else {
        return;
    };
    let same = attachments.iter().all(|attachment| attachment == first);
    match abilities.per_target {
        Some(calls) if !same => {
            for (target, attachment) in attachments.iter().enumerate() {
                apply_target_blend(&calls, target as u32, attachment);
            }
        }
        _ => apply_blend_state(first),
    }
}

/// Red, green, blue and alpha of a write mask, as OpenGL takes them.
fn mask_channels(mask: usize) -> [u8; 4] {
    [8, 4, 2, 1].map(|channel| u8::from(mask & channel != 0))
}

fn apply_target_blend(calls: &PerTargetBlend, target: u32, attachment: &ColorAttachmentBlend) {
    let [red, green, blue, alpha] = mask_channels(attachment.write_mask);
    unsafe {
        (calls.mask)(target, red, green, blue, alpha);
        if !attachment.blending_enabled {
            (calls.disable)(opengl::BLEND, target);
            return;
        }
        (calls.enable)(opengl::BLEND, target);
        (calls.equation)(
            target,
            gl_blend_operation(attachment.rgb_operation),
            gl_blend_operation(attachment.alpha_operation),
        );
        (calls.factors)(
            target,
            gl_blend_factor(attachment.source_rgb_factor),
            gl_blend_factor(attachment.destination_rgb_factor),
            gl_blend_factor(attachment.source_alpha_factor),
            gl_blend_factor(attachment.destination_alpha_factor),
        );
    }
}

fn apply_blend_state(attachment: &ColorAttachmentBlend) {
    let [red, green, blue, alpha] = mask_channels(attachment.write_mask);
    unsafe {
        opengl::glColorMask(red, green, blue, alpha);
        if !attachment.blending_enabled {
            opengl::glDisable(opengl::BLEND);
            return;
        }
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

/// Attaches a Metal render-pass texture attachment to `target` at `attachment_point` with a layer offset.
fn attach_to_fbo_at(
    state: &GlesState,
    target: Enum,
    attachment_point: Enum,
    attachment: &RenderAttachmentSpec,
    layer_offset: usize,
) {
    if let Some(texture) = state.textures.get(&attachment.texture_handle) {
        attach_texture_raw(
            target,
            attachment_point,
            texture.gl_name,
            texture.target,
            attachment.level,
            attachment.slice + layer_offset,
        );
    }
}

/// Binds the color attachments of `pass` at `layer_offset` onto the active framebuffer.
pub(super) fn attach_colors(state: &mut GlesState, pass: &RenderPassSpec, layer_offset: usize) {
    // What an earlier pass left in a further slot would cut this pass to its own size.
    let left_over = state.colors_attached.saturating_sub(pass.color_attachments.len());
    let slots = pass
        .color_attachments
        .iter()
        .chain(std::iter::repeat_n(&None, left_over));
    state.colors_attached = pass
        .color_attachments
        .iter()
        .rposition(Option::is_some)
        .map_or(0, |last| last + 1);
    let mut draw_buffers = Vec::with_capacity(pass.color_attachments.len() + left_over);
    for (slot, attachment) in slots.enumerate() {
        let color_slot = opengl::COLOR_ATTACHMENT0 + slot as Enum;
        if let Some(attachment) = attachment {
            attach_to_fbo_at(state, opengl::FRAMEBUFFER, color_slot, attachment, layer_offset);
            draw_buffers.push(color_slot);
        } else {
            unsafe {
                opengl::glFramebufferTexture2D(opengl::FRAMEBUFFER, color_slot, GL_TEXTURE_TWO_DIMENSIONAL, 0, 0);
            }
            draw_buffers.push(GL_NONE_ATTACHMENT);
        }
    }
    // Some chips take only 4 entries, so the list ends at the last slot in use.
    while draw_buffers.len() > 1 && draw_buffers.last() == Some(&GL_NONE_ATTACHMENT) {
        draw_buffers.pop();
    }
    // A new framebuffer draws to its first slot until it is told otherwise.
    if draw_buffers.is_empty() {
        draw_buffers.push(GL_NONE_ATTACHMENT);
    }
    unsafe { glDrawBuffers(draw_buffers.len() as i32, draw_buffers.as_ptr()) };
}

/// Binds the depth and stencil attachments of `pass` at `layer_offset` onto the active framebuffer.
pub(super) fn attach_depth_stencil(state: &GlesState, pass: &RenderPassSpec, layer_offset: usize) {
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
    let texture_of = |attachment: &RenderAttachmentSpec| state.textures.get(&attachment.texture_handle);
    match (&pass.depth_attachment, &pass.stencil_attachment) {
        (Some(depth), stencil) => {
            // A stencil that another texture's passes left beside this depth is not this pass's.
            let foreign = stencil.is_none() && texture_of(depth).is_some_and(is_joined);
            let together = !foreign && texture_of(depth).is_some_and(holds_both);
            let point = if together {
                GL_DEPTH_STENCIL_ATTACHMENT
            } else {
                GL_DEPTH_ATTACHMENT
            };
            attach_to_fbo_at(state, opengl::FRAMEBUFFER, point, depth, layer_offset);
            if let Some(stencil) = stencil.as_ref().filter(|_| !together) {
                attach_to_fbo_at(state, opengl::FRAMEBUFFER, GL_STENCIL_ATTACHMENT, stencil, layer_offset);
            }
        }
        (None, Some(stencil)) => {
            let mut stencil = stencil.clone();
            if let Some(holder) = state.depth_pairs.holder(state.views.owner(stencil.texture_handle)) {
                stencil.texture_handle = holder;
            }
            attach_to_fbo_at(
                state,
                opengl::FRAMEBUFFER,
                GL_STENCIL_ATTACHMENT,
                &stencil,
                layer_offset,
            );
        }
        (None, None) => {}
    }
}

/// Clears every color, depth, and stencil attachment configured with `MTLLoadActionClear`.
pub(super) fn apply_pass_clears(state: &GlesState, pass: &RenderPassSpec) {
    unsafe {
        opengl::glDisable(opengl::SCISSOR_TEST);
        // Left on by a pipeline that draws nothing, this would throw clears away as well.
        opengl::glDisable(opengl::RASTERIZER_DISCARD);
        opengl::glColorMask(1, 1, 1, 1);
        glDepthMask(1);
        glStencilMaskSeparate(GL_FRONT, u32::MAX);
        glStencilMaskSeparate(GL_BACK, u32::MAX);
        for (slot, attachment) in pass.color_attachments.iter().enumerate() {
            if let Some(attachment) = attachment {
                if attachment.load_action == LOAD_ACTION_CLEAR {
                    clear_color_target(state, slot as i32, attachment);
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

/// Clears one color target with numbers of the kind it stores.
fn clear_color_target(state: &GlesState, slot: i32, attachment: &RenderAttachmentSpec) {
    let clear = &attachment.clear_color;
    let color = [clear.red, clear.green, clear.blue, clear.alpha];
    let format = pixel_format_info(attachment.texture_spec.pixel_format);
    let whole = matches!(format.gl_format, GL_RED_INTEGER | GL_RG_INTEGER | GL_RGBA_INTEGER);
    unsafe {
        if whole && matches!(format.gl_type, GL_BYTE | GL_SHORT | GL_INT) {
            glClearBufferiv(GL_COLOR, slot, color.map(|channel| channel as i32).as_ptr());
        } else if whole {
            glClearBufferuiv(GL_COLOR, slot, color.map(|channel| channel as u32).as_ptr());
        } else {
            let mut floats = color.map(|channel| channel as f32);
            if let Some(texture) = state.textures.get(&attachment.texture_handle) {
                floats = quantize_clear_float(texture.original_internal, texture.stored_internal, floats);
            }
            glClearBufferfv(GL_COLOR, slot, floats.as_ptr());
        }
    }
}

/// The texture an attachment's samples are joined into when the pass ends, if they are.
pub(super) fn resolve_target(attachment: &RenderAttachmentSpec) -> Option<u64> {
    let resolves = matches!(
        attachment.store_action,
        STORE_ACTION_MULTISAMPLE_RESOLVE | STORE_ACTION_STORE_AND_MULTISAMPLE_RESOLVE
    );
    attachment.resolve_handle.filter(|_| resolves)
}

/// Copies resolved color attachments at `layer_offset` into their destination textures at pass end.
pub(super) fn resolve_attachments(state: &GlesState, pass: &RenderPassSpec, layer_offset: usize) {
    for attachment in pass.color_attachments.iter().flatten() {
        let Some(resolve_handle) = resolve_target(attachment) else {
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
            attach_texture_raw(
                opengl::READ_FRAMEBUFFER,
                opengl::COLOR_ATTACHMENT0,
                source.gl_name,
                source.target,
                attachment.level,
                attachment.slice + layer_offset,
            );
            opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, state.draw_fbo);
            attach_texture_raw(
                opengl::DRAW_FRAMEBUFFER,
                opengl::COLOR_ATTACHMENT0,
                destination.gl_name,
                destination.target,
                attachment.resolve_level,
                attachment.resolve_slice + layer_offset,
            );
            opengl::glDisable(opengl::SCISSOR_TEST);
            opengl::glColorMask(1, 1, 1, 1);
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
