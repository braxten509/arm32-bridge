//! Reflected writable-texture tracking for `IOSurface`-backed Metal textures.
//!
//! Used by `super::surface_textures` (and re-exported for `super::pipelines`) so only textures
//! actually written by render attachments, blits, or reflected writable shader bindings are marked
//! dirty on the GPU instead of triggering eager readbacks on read-only video sampling.
//!
//! Uses `super::backend` and `crate::apple::graphics::metal_shaders`.
//!
//! Main parts, in order: `PipelineMasks` registry, pipeline registration/removal functions,
//! `collect_written_handles`, and render/compute action walkers.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::backend::{BlitAction, ComputeAction, RecordedCommand, RenderAction};
use crate::apple::graphics::metal_shaders::{ReflectedArgument, ReflectedArgumentKind, ACCESS_READ_ONLY};

#[derive(Default)]
struct PipelineMasks {
    render: HashMap<u64, (u64, u64)>,
    compute: HashMap<u64, u64>,
}

#[derive(Clone, Default)]
struct RenderTrack {
    vertex_writable: u64,
    fragment_writable: u64,
    vertex_textures: HashMap<usize, u64>,
    fragment_textures: HashMap<usize, u64>,
}

static PIPELINE_MASKS: Mutex<Option<PipelineMasks>> = Mutex::new(None);

fn pipeline_masks() -> MutexGuard<'static, Option<PipelineMasks>> {
    PIPELINE_MASKS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn writable_texture_mask(arguments: &[ReflectedArgument]) -> u64 {
    let mut mask = 0u64;
    for argument in arguments {
        if argument.kind == ReflectedArgumentKind::Texture && argument.access != ACCESS_READ_ONLY {
            let count = argument.array_length.max(1);
            for offset in 0..count {
                let slot = argument.index.saturating_add(offset);
                if slot < 64 {
                    mask |= 1u64 << slot;
                }
            }
        }
    }
    mask
}

/// Records the reflected writable vertex/fragment texture slots of a compiled render pipeline.
pub(super) fn register_render_pipeline(
    handle: u64,
    vertex_args: &[ReflectedArgument],
    fragment_args: &[ReflectedArgument],
) {
    let vertex_mask = writable_texture_mask(vertex_args);
    let fragment_mask = writable_texture_mask(fragment_args);
    if vertex_mask == 0 && fragment_mask == 0 {
        return;
    }
    pipeline_masks()
        .get_or_insert_with(PipelineMasks::default)
        .render
        .insert(handle, (vertex_mask, fragment_mask));
}

/// Removes a destroyed render pipeline from the writable-texture reflection table.
pub(super) fn forget_render_pipeline(handle: u64) {
    if let Some(masks) = pipeline_masks().as_mut() {
        masks.render.remove(&handle);
    }
}

/// Records the reflected writable texture slots of a compiled compute pipeline.
pub(super) fn register_compute_pipeline(handle: u64, arguments: &[ReflectedArgument]) {
    let mask = writable_texture_mask(arguments);
    if mask == 0 {
        return;
    }
    pipeline_masks()
        .get_or_insert_with(PipelineMasks::default)
        .compute
        .insert(handle, mask);
}

/// Removes a destroyed compute pipeline from the writable-texture reflection table.
pub(super) fn forget_compute_pipeline(handle: u64) {
    if let Some(masks) = pipeline_masks().as_mut() {
        masks.compute.remove(&handle);
    }
}

/// Collects backend texture handles written by `commands` (attachments, blits, or writable shader textures).
pub(super) fn collect_written_handles(commands: &[RecordedCommand]) -> Vec<u64> {
    let mut written = Vec::new();
    let mut push = |handle: u64| {
        if handle != 0 && !written.contains(&handle) {
            written.push(handle);
        }
    };
    for command in commands {
        match command {
            RecordedCommand::RenderPass { pass, actions } => {
                for attachment in pass.color_attachments.iter().flatten() {
                    push(attachment.texture_handle);
                    if let Some(resolve) = attachment.resolve_handle {
                        push(resolve);
                    }
                }
                for attachment in [&pass.depth_attachment, &pass.stencil_attachment].into_iter().flatten() {
                    push(attachment.texture_handle);
                    if let Some(resolve) = attachment.resolve_handle {
                        push(resolve);
                    }
                }
                let mut state = RenderTrack::default();
                collect_render_writes(actions, &mut state, &mut push);
            }
            RecordedCommand::Blit(actions) => {
                for action in actions {
                    match *action {
                        BlitAction::CopyBufferToTexture { destination_handle, .. }
                        | BlitAction::CopyTextureToTexture { destination_handle, .. } => push(destination_handle),
                        BlitAction::GenerateMipmaps { texture_handle } => push(texture_handle),
                        BlitAction::CopyBufferToBuffer { .. }
                        | BlitAction::CopyTextureToBuffer { .. }
                        | BlitAction::FillBuffer { .. } => {}
                    }
                }
            }
            RecordedCommand::Compute(actions) => {
                collect_compute_writes(actions, &mut push);
            }
            RecordedCommand::Processor(_) => {}
        }
    }
    written
}

fn collect_render_writes(actions: &[RenderAction], track: &mut RenderTrack, push: &mut impl FnMut(u64)) {
    for action in actions {
        match action {
            RenderAction::SetPipeline(handle) => {
                let masks = pipeline_masks()
                    .as_ref()
                    .and_then(|table| table.render.get(handle).copied())
                    .unwrap_or((0, 0));
                track.vertex_writable = masks.0;
                track.fragment_writable = masks.1;
            }
            RenderAction::SetVertexTexture { index, handle, .. } => {
                track.vertex_textures.insert(*index, *handle);
            }
            RenderAction::SetFragmentTexture { index, handle, .. } => {
                track.fragment_textures.insert(*index, *handle);
            }
            RenderAction::DrawPrimitives { .. }
            | RenderAction::DrawIndexedPrimitives { .. }
            | RenderAction::DrawFromBuffer { .. }
            | RenderAction::DrawPatches(_) => {
                if track.vertex_writable != 0 {
                    for (&slot, &handle) in &track.vertex_textures {
                        if slot < 64 && (track.vertex_writable & (1u64 << slot)) != 0 {
                            push(handle);
                        }
                    }
                }
                if track.fragment_writable != 0 {
                    for (&slot, &handle) in &track.fragment_textures {
                        if slot < 64 && (track.fragment_writable & (1u64 << slot)) != 0 {
                            push(handle);
                        }
                    }
                }
            }
            RenderAction::Group(inner) => {
                let mut saved = track.clone();
                collect_render_writes(inner, &mut saved, push);
            }
            RenderAction::DispatchTile { actions, .. } => collect_compute_writes(actions, push),
            _ => {}
        }
    }
}

fn collect_compute_writes(actions: &[ComputeAction], push: &mut impl FnMut(u64)) {
    let mut writable = 0u64;
    let mut textures: HashMap<usize, u64> = HashMap::new();
    for action in actions {
        match action {
            ComputeAction::SetPipeline(handle) => {
                writable = pipeline_masks()
                    .as_ref()
                    .and_then(|table| table.compute.get(handle).copied())
                    .unwrap_or(0);
            }
            ComputeAction::SetTexture { index, handle, .. } => {
                textures.insert(*index, *handle);
            }
            ComputeAction::Dispatch { .. }
            | ComputeAction::DispatchFromBuffer { .. }
            | ComputeAction::DispatchThreadsFromBuffer { .. } => {
                if writable != 0 {
                    for (&slot, &handle) in &textures {
                        if slot < 64 && (writable & (1u64 << slot)) != 0 {
                            push(handle);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
