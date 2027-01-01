//! `MTLRenderCommandEncoder` Objective-C class recording render state and draws.
//!
//! Used by `super::commands` when a command buffer creates a render encoder from an
//! `MTLRenderPassDescriptor`, and flushes its recorded `RenderAction` list back into the command
//! buffer on `endEncoding`; `super::render_bindings` records resource bindings through it.
//!
//! Uses `super::{backend, buffers, commands, pass_descriptors, pipelines, render_bindings,
//! define_metal_class, MetalScissorRect, MetalViewport}`, `crate::apple::core_data::string`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: encoder state table, `register`, `make_render_encoder`, recording
//! helpers, state-setting handlers, draw handlers, and encoding lifecycle handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::backend::{RecordedCommand, RenderAction, RenderAttachmentSpec, RenderPassSpec};
use super::buffers::buffer_info;
use super::chip_pictures::ChipPicture;
use super::commands::{append_recorded_command, hold_picture, hold_resource};
use super::gles_visibility::VisibilityTarget;
use super::pass_descriptors::{pass_textures, render_pass_spec};
use super::pipelines::{depth_stencil_state_spec, render_pipeline_handle};
use super::{
    amplification, argument_encoders, define_metal_class, draws_from_buffers, indirect_commands, render_bindings,
    tessellation, MetalScissorRect, MetalViewport,
};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MTLDepthClipModeClamp`.
const DEPTH_CLIP_MODE_CLAMP: usize = 1;
/// `MTLTriangleFillModeLines`.
const FILL_MODE_LINES: usize = 1;
/// `MTLVisibilityResultMode…`: no questions, or a number of pixels as the answer (1 is yes or no).
const VISIBILITY_MODE_DISABLED: usize = 0;
const VISIBILITY_MODE_COUNTING: usize = 2;

struct RenderEncoderState {
    device: Id,
    command_buffer: Id,
    pass: RenderPassSpec,
    actions: Vec<RenderAction>,
    sync_in_buffers: Vec<Id>,
    sync_out_buffers: Vec<Id>,
    /// The buffer for answers about what can be seen, and whether any were asked for.
    visibility_buffer: Id,
    asked_visibility: bool,
    ended: bool,
    label: String,
}

static RENDER_ENCODERS: OnceLock<Mutex<HashMap<Id, RenderEncoderState>>> = OnceLock::new();

fn render_encoders() -> &'static Mutex<HashMap<Id, RenderEncoderState>> {
    RENDER_ENCODERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The command buffer an encoder records into, or 0.
pub(super) fn command_buffer_of(encoder: Id) -> Id {
    let guard = render_encoders()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.get(&encoder).map_or(0, |state| state.command_buffer)
}

/// Registers the `MTLRenderCommandEncoder` Objective-C class.
pub(super) fn register() {
    let encoder = define_metal_class(
        "MTLRenderCommandEncoder",
        "NSObject",
        &["MTLRenderCommandEncoder", "MTLCommandEncoder"],
    );
    methods(
        encoder,
        &[
            ("device", encoder_device as usize),
            ("label", encoder_label as usize),
            ("setLabel:", encoder_set_label as usize),
            ("setRenderPipelineState:", encoder_set_pipeline as usize),
            ("setDepthStencilState:", encoder_set_depth_stencil as usize),
            ("setViewport:", encoder_set_viewport as usize),
            ("setViewports:count:", encoder_set_viewports as usize),
            ("setScissorRect:", encoder_set_scissor as usize),
            ("setScissorRects:count:", encoder_set_scissors as usize),
            ("setCullMode:", encoder_set_cull_mode as usize),
            ("setFrontFacingWinding:", encoder_set_front_facing as usize),
            ("setDepthBias:slopeScale:clamp:", encoder_set_depth_bias as usize),
            ("setDepthClipMode:", encoder_set_depth_clip as usize),
            ("setTriangleFillMode:", encoder_set_fill_mode as usize),
            ("setBlendColorRed:green:blue:alpha:", encoder_set_blend_color as usize),
            ("setStencilReferenceValue:", encoder_set_stencil_ref as usize),
            (
                "setStencilFrontReferenceValue:backReferenceValue:",
                encoder_set_stencil_front_back_ref as usize,
            ),
            (
                "setVisibilityResultMode:offset:",
                encoder_set_visibility as usize,
            ),
            (
                "drawPrimitives:vertexStart:vertexCount:",
                encoder_draw_primitives as usize,
            ),
            (
                "drawPrimitives:vertexStart:vertexCount:instanceCount:",
                encoder_draw_primitives_instanced as usize,
            ),
            (
                "drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:",
                encoder_draw_primitives_base_instance as usize,
            ),
            (
                "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:",
                encoder_draw_indexed as usize,
            ),
            (
                "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:",
                encoder_draw_indexed_instanced as usize,
            ),
            (
                "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:",
                encoder_draw_indexed_full as usize,
            ),
            ("updateFence:afterStages:", encoder_noop_two_usize as usize),
            ("waitForFence:beforeStages:", encoder_noop_two_usize as usize),
            (
                "memoryBarrierWithScope:afterStages:beforeStages:",
                encoder_memory_barrier_scope as usize,
            ),
            (
                "memoryBarrierWithResources:count:afterStages:beforeStages:",
                encoder_memory_barrier_resources as usize,
            ),
            ("insertDebugSignpost:", encoder_noop_usize as usize),
            ("pushDebugGroup:", encoder_noop_usize as usize),
            ("popDebugGroup", encoder_noop as usize),
            ("setColorStoreAction:atIndex:", encoder_set_color_store as usize),
            ("setDepthStoreAction:", encoder_set_depth_store as usize),
            ("setStencilStoreAction:", encoder_set_stencil_store as usize),
            ("setColorStoreActionOptions:atIndex:", encoder_noop_two_usize as usize),
            ("setDepthStoreActionOptions:", encoder_noop_usize as usize),
            ("setStencilStoreActionOptions:", encoder_noop_usize as usize),
            ("endEncoding", encoder_end_encoding as usize),
        ],
    );
    render_bindings::register(encoder);
    draws_from_buffers::register_draws(encoder);
    tessellation::register_draws(encoder);
    amplification::register(encoder);
    argument_encoders::register_uses(encoder);
    indirect_commands::register_running(encoder);
}

/// Allocates an autoreleased `MTLRenderCommandEncoder` bound to `command_buffer`.
pub(super) fn make_render_encoder(device: Id, command_buffer: Id, descriptor: Id) -> Id {
    make_render_encoder_of("MTLRenderCommandEncoder", device, command_buffer, descriptor)
}

/// The same as an object of `class`, which builds on the render encoder.
pub(super) fn make_render_encoder_of(class: &str, device: Id, command_buffer: Id, descriptor: Id) -> Id {
    let pass = render_pass_spec(descriptor);
    let visibility_buffer = property_get(descriptor, "visibilityResultBuffer").unwrap_or(0) as Id;
    let object = runtime::alloc_instance(runtime::class_named(class));
    render_encoders()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object,
            RenderEncoderState {
                device,
                command_buffer,
                pass,
                actions: Vec::new(),
                sync_in_buffers: Vec::new(),
                sync_out_buffers: Vec::new(),
                visibility_buffer,
                asked_visibility: false,
                ended: false,
                label: String::new(),
            },
        );
    counted::track(object, free_render_encoder);
    for texture in pass_textures(descriptor) {
        hold_resource(command_buffer, texture);
    }
    hold_resource(command_buffer, visibility_buffer);
    counted::autorelease(object)
}

fn free_render_encoder(object: Id) {
    render_encoders()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
}

/// The size in pixels of what an encoder draws into.
pub(crate) fn pass_size(this: Id) -> (usize, usize) {
    let encoders = render_encoders()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    encoders
        .get(&this)
        .map_or((0, 0), |state| (state.pass.width, state.pass.height))
}

pub(super) fn push_action(this: Id, action: RenderAction) {
    if let Some(state) = render_encoders()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        if !state.ended {
            state.actions.push(action);
        }
    }
}

/// Keeps a resource alive until the command buffer has run.
pub(super) fn hold(this: Id, resource: Id) {
    let command_buffer = render_encoders()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|state| state.command_buffer);
    if let Some(command_buffer) = command_buffer {
        hold_resource(command_buffer, resource);
    }
}

/// Keeps a picture this encoder's pass shows until its command buffer has run.
pub(super) fn hold_chip_picture(this: Id, picture: &ChipPicture) {
    let command_buffer = render_encoders()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|state| state.command_buffer);
    if let Some(command_buffer) = command_buffer {
        hold_picture(command_buffer, picture);
    }
}

pub(super) fn note_sync_buffer(this: Id, buffer_object: Id) {
    if buffer_object == 0 {
        return;
    }
    hold(this, buffer_object);
    if let Some(state) = render_encoders()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        if !state.sync_in_buffers.contains(&buffer_object) {
            state.sync_in_buffers.push(buffer_object);
        }
    }
}

pub(super) fn note_written_buffer(this: Id, buffer_object: Id) {
    if buffer_object == 0 {
        return;
    }
    hold(this, buffer_object);
    if let Some(state) = render_encoders()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        if !state.sync_out_buffers.contains(&buffer_object) {
            state.sync_out_buffers.push(buffer_object);
        }
    }
}

pub(super) fn set_pipeline(this: Id, pipeline: Id) {
    encoder_set_pipeline(this, 0, pipeline);
}

extern "C" fn encoder_device(this: Id, _: Sel) -> Id {
    render_encoders()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.device)
        .unwrap_or(0)
}

extern "C" fn encoder_label(this: Id, _: Sel) -> Id {
    render_encoders()
        .lock()
        .unwrap()
        .get(&this)
        .filter(|state| !state.label.is_empty())
        .map(|state| string::make(&state.label))
        .unwrap_or(0)
}

extern "C" fn encoder_set_label(this: Id, _: Sel, label: Id) {
    let text = if label != 0 { string::get(label) } else { String::new() };
    if let Some(state) = render_encoders().lock().unwrap().get_mut(&this) {
        state.label = text;
    }
}

extern "C" fn encoder_set_pipeline(this: Id, _: Sel, pipeline: Id) {
    let handle = render_pipeline_handle(pipeline);
    if handle != 0 {
        hold(this, pipeline);
        push_action(this, RenderAction::SetPipeline(handle));
    }
}

extern "C" fn encoder_set_depth_stencil(this: Id, _: Sel, state_object: Id) {
    let spec = depth_stencil_state_spec(state_object).unwrap_or_default();
    push_action(this, RenderAction::SetDepthStencil(spec));
}

extern "C" fn encoder_set_viewport(this: Id, _: Sel, viewport: MetalViewport) {
    push_action(this, RenderAction::SetViewport(viewport));
}

extern "C" fn encoder_set_viewports(this: Id, _: Sel, viewports: *const MetalViewport, count: usize) {
    if !viewports.is_null() && count > 0 {
        let slice = unsafe { std::slice::from_raw_parts(viewports, count.min(16)) };
        push_action(this, RenderAction::SetViewports(slice.to_vec()));
    }
}

extern "C" fn encoder_set_scissor(this: Id, _: Sel, scissor: MetalScissorRect) {
    push_action(this, RenderAction::SetScissor(scissor));
}

extern "C" fn encoder_set_scissors(this: Id, _: Sel, scissors: *const MetalScissorRect, count: usize) {
    if !scissors.is_null() && count > 0 {
        let slice = unsafe { std::slice::from_raw_parts(scissors, count.min(16)) };
        push_action(this, RenderAction::SetScissors(slice.to_vec()));
    }
}

extern "C" fn encoder_set_cull_mode(this: Id, _: Sel, mode: usize) {
    push_action(this, RenderAction::SetCullMode(mode));
}

extern "C" fn encoder_set_front_facing(this: Id, _: Sel, winding: usize) {
    push_action(this, RenderAction::SetFrontFacing(winding));
}

extern "C" fn encoder_set_depth_bias(this: Id, _: Sel, bias: f32, slope_scale: f32, clamp: f32) {
    push_action(
        this,
        RenderAction::SetDepthBias {
            bias,
            slope_scale,
            clamp,
        },
    );
}

extern "C" fn encoder_set_blend_color(this: Id, _: Sel, red: f32, green: f32, blue: f32, alpha: f32) {
    push_action(this, RenderAction::SetBlendColor([red, green, blue, alpha]));
}

extern "C" fn encoder_set_stencil_ref(this: Id, _: Sel, reference: u32) {
    push_action(
        this,
        RenderAction::SetStencilReference {
            front: reference,
            back: reference,
        },
    );
}

extern "C" fn encoder_set_stencil_front_back_ref(this: Id, _: Sel, front: u32, back: u32) {
    push_action(this, RenderAction::SetStencilReference { front, back });
}

extern "C" fn encoder_draw_primitives(
    this: Id,
    _: Sel,
    primitive_type: usize,
    vertex_start: usize,
    vertex_count: usize,
) {
    encoder_draw_primitives_base_instance(this, 0, primitive_type, vertex_start, vertex_count, 1, 0);
}

extern "C" fn encoder_draw_primitives_instanced(
    this: Id,
    _: Sel,
    primitive_type: usize,
    vertex_start: usize,
    vertex_count: usize,
    instance_count: usize,
) {
    encoder_draw_primitives_base_instance(this, 0, primitive_type, vertex_start, vertex_count, instance_count, 0);
}

extern "C" fn encoder_draw_primitives_base_instance(
    this: Id,
    _: Sel,
    primitive_type: usize,
    vertex_start: usize,
    vertex_count: usize,
    instance_count: usize,
    base_instance: usize,
) {
    push_action(
        this,
        RenderAction::DrawPrimitives {
            primitive_type,
            vertex_start,
            vertex_count,
            instance_count,
            base_instance,
        },
    );
}

extern "C" fn encoder_draw_indexed(
    this: Id,
    _: Sel,
    primitive_type: usize,
    index_count: usize,
    index_type: usize,
    index_buffer: Id,
    index_buffer_offset: usize,
) {
    encoder_draw_indexed_full(
        this,
        0,
        primitive_type,
        index_count,
        index_type,
        index_buffer,
        index_buffer_offset,
        1,
        0,
        0,
    );
}

extern "C" fn encoder_draw_indexed_instanced(
    this: Id,
    _: Sel,
    primitive_type: usize,
    index_count: usize,
    index_type: usize,
    index_buffer: Id,
    index_buffer_offset: usize,
    instance_count: usize,
) {
    encoder_draw_indexed_full(
        this,
        0,
        primitive_type,
        index_count,
        index_type,
        index_buffer,
        index_buffer_offset,
        instance_count,
        0,
        0,
    );
}

#[allow(clippy::too_many_arguments)]
extern "C" fn encoder_draw_indexed_full(
    this: Id,
    _: Sel,
    primitive_type: usize,
    index_count: usize,
    index_type: usize,
    index_buffer: Id,
    index_buffer_offset: usize,
    instance_count: usize,
    base_vertex: isize,
    base_instance: usize,
) {
    let Some((index_buffer_handle, _)) = buffer_info(index_buffer) else {
        return;
    };
    note_sync_buffer(this, index_buffer);
    push_action(
        this,
        RenderAction::DrawIndexedPrimitives {
            primitive_type,
            index_count,
            index_type,
            index_buffer_handle,
            index_buffer_offset,
            instance_count,
            base_vertex,
            base_instance,
        },
    );
}

extern "C" fn encoder_set_color_store(this: Id, _: Sel, action: usize, index: usize) {
    set_store_action(this, action, |pass| pass.color_attachments.get_mut(index)?.as_mut());
}

extern "C" fn encoder_set_depth_store(this: Id, _: Sel, action: usize) {
    set_store_action(this, action, |pass| pass.depth_attachment.as_mut());
}

extern "C" fn encoder_set_stencil_store(this: Id, _: Sel, action: usize) {
    set_store_action(this, action, |pass| pass.stencil_attachment.as_mut());
}

/// Decides what is kept of one attachment, for a pass that began with `MTLStoreActionUnknown`.
fn set_store_action(
    encoder: Id,
    action: usize,
    attachment: impl FnOnce(&mut RenderPassSpec) -> Option<&mut RenderAttachmentSpec>,
) {
    let mut encoders = render_encoders()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let open = encoders.get_mut(&encoder).filter(|state| !state.ended);
    if let Some(attachment) = open.and_then(|state| attachment(&mut state.pass)) {
        attachment.store_action = action;
    }
}

extern "C" fn encoder_end_encoding(this: Id, _: Sel) {
    let finished = {
        let mut guard = render_encoders()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.get_mut(&this) else { return };
        if state.ended {
            return;
        }
        state.ended = true;
        (
            state.command_buffer,
            std::mem::take(&mut state.pass),
            std::mem::take(&mut state.actions),
            std::mem::take(&mut state.sync_in_buffers),
            std::mem::take(&mut state.sync_out_buffers),
            state.asked_visibility.then_some(state.visibility_buffer),
        )
    };
    let (command_buffer, pass, actions, sync_in, mut sync_out, answers) = finished;
    if let Some(answer_buffer) = answers {
        if !sync_out.contains(&answer_buffer) {
            sync_out.push(answer_buffer);
        }
    }
    super::newer::encoders::ended(this, command_buffer);
    append_recorded_command(
        command_buffer,
        RecordedCommand::RenderPass {
            pass: Box::new(pass),
            actions,
        },
        sync_in,
        sync_out,
    );
}

extern "C" fn encoder_set_fill_mode(this: Id, _: Sel, mode: usize) {
    push_action(this, RenderAction::SetFillLines(mode == FILL_MODE_LINES));
}

extern "C" fn encoder_set_depth_clip(this: Id, _: Sel, mode: usize) {
    push_action(this, RenderAction::SetDepthClamp(mode == DEPTH_CLIP_MODE_CLAMP));
}

extern "C" fn encoder_set_visibility(this: Id, _: Sel, mode: usize, offset: usize) {
    let buffer = {
        let mut guard = render_encoders()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.get_mut(&this) else { return };
        state.asked_visibility |= mode != VISIBILITY_MODE_DISABLED && state.visibility_buffer != 0;
        state.visibility_buffer
    };
    let target = (mode != VISIBILITY_MODE_DISABLED)
        .then(|| buffer_info(buffer))
        .flatten()
        .map(|(buffer, _)| VisibilityTarget {
            buffer,
            offset,
            counting: mode == VISIBILITY_MODE_COUNTING,
        });
    push_action(this, RenderAction::SetVisibility(target));
}

extern "C" fn encoder_memory_barrier_scope(this: Id, _: Sel, scope: usize, _after: usize, _before: usize) {
    if scope != 0 {
        push_action(this, RenderAction::MemoryBarrier);
    }
}

extern "C" fn encoder_memory_barrier_resources(
    this: Id,
    _: Sel,
    resources: *const Id,
    count: usize,
    _after: usize,
    _before: usize,
) {
    if !resources.is_null() && count > 0 {
        push_action(this, RenderAction::MemoryBarrier);
    }
}

extern "C" fn encoder_noop(_this: Id, _: Sel) {}
extern "C" fn encoder_noop_usize(_this: Id, _: Sel, _first: usize) {}
extern "C" fn encoder_noop_two_usize(_this: Id, _: Sel, _first: usize, _second: usize) {}
