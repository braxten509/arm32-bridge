//! A Metal render encoder over Vulkan: its targets, its state and its visibility questions.
//!
//! Used by `super::vulkan_backend`. Uses `super::{backend, vulkan_draws, vulkan_frame, vulkan_patches,
//! vulkan_compute}`.
//!
//! Vulkan lets nothing but draws happen inside a render pass, so a barrier, a tile kernel, a shader
//! that is drawn layer by layer or a job the chip does before a draw ends the pass and starts it again
//! with its targets kept.
//!
//! Main parts, in order: `Bindings`, `run`, and applying each `RenderAction`.

use std::collections::HashMap;

use super::backend::{DepthStencilSpec, RenderAction, RenderPassSpec};
use super::backend_extras::FactorBuffer;
use super::gles_visibility::VisibilityTarget;
use super::vulkan_backend::State;
use super::vulkan_bindings::Slots;
use super::vulkan_draws::{draw, Draw, Extra};
use super::vulkan_frame::{Encoder, Targets};
use super::{vulkan_patches, vulkan_read_draws, vulkan_tiles, MetalScissorRect, MetalViewport};

/// The state a render encoder's commands have set up so far.
#[derive(Clone, Default)]
pub(super) struct Bindings {
    pub(super) pipeline: u64,
    pub(super) depth_stencil: DepthStencilSpec,
    pub(super) references: [u32; 2],
    pub(super) vertex: Slots,
    pub(super) fragment: Slots,
    pub(super) viewports: Vec<MetalViewport>,
    pub(super) scissors: Vec<MetalScissorRect>,
    pub(super) cull: usize,
    pub(super) winding: usize,
    /// Constant, slope and clamp.
    pub(super) depth_bias: [f32; 3],
    pub(super) depth_clamp: bool,
    pub(super) fill_lines: bool,
    pub(super) blend_color: [f32; 4],
    pub(super) strides: HashMap<usize, usize>,
    pub(super) visibility: Option<VisibilityTarget>,
    pub(super) factors: Option<FactorBuffer>,
    /// The factor scale the game set; 1 until it does.
    pub(super) factor_scale: Option<f32>,
}

pub(super) fn run(state: &mut State, pass: &RenderPassSpec, actions: &[RenderAction]) -> Result<(), String> {
    let Some(targets) = Targets::new(state, pass)? else {
        return Ok(());
    };
    let restarts = needs_restarts(state, &targets, actions);
    let mut encoder = Encoder::new(state, targets, restarts, actions)?;
    encoder.begin(state, None)?;
    let mut bindings = Bindings {
        viewports: vec![MetalViewport {
            width: pass.width as f64,
            height: pass.height as f64,
            zfar: 1.0,
            ..MetalViewport::default()
        }],
        ..Bindings::default()
    };
    let mut outcome = Ok(());
    for action in actions {
        outcome = apply(state, &mut encoder, &mut bindings, action);
        if outcome.is_err() {
            break;
        }
    }
    let finished = encoder.finish(state);
    outcome.and(finished)
}

/// Whether the pass may have to be ended and started again on the way. Every place that calls
/// `Encoder::pause` needs its reason named here: only then is each instance's work kept for the next.
fn needs_restarts(state: &State, targets: &Targets, actions: &[RenderAction]) -> bool {
    any(actions, &|action| match action {
        RenderAction::MemoryBarrier
        | RenderAction::DispatchTile { .. }
        | RenderAction::DrawPatches(_)
        | RenderAction::DrawFromBuffer { .. } => true,
        &RenderAction::SetAmplification { views, first } => views > 1 || first > 0,
        // A shader that writes textures may write one that shows a buffer, which ends the pass.
        RenderAction::SetPipeline(handle) => state
            .render_pipelines
            .get(handle)
            .is_some_and(|pipeline| (targets.layers > 1 && pipeline.loops_layers) || pipeline.writes_images),
        _ => false,
    })
}

fn any(actions: &[RenderAction], wanted: &dyn Fn(&RenderAction) -> bool) -> bool {
    actions.iter().any(|action| match action {
        RenderAction::Group(inner) => any(inner, wanted),
        action => wanted(action),
    })
}

fn apply(
    state: &mut State,
    encoder: &mut Encoder,
    bindings: &mut Bindings,
    action: &RenderAction,
) -> Result<(), String> {
    match action {
        RenderAction::SetPipeline(handle) => bindings.pipeline = *handle,
        RenderAction::SetDepthStencil(spec) => bindings.depth_stencil = *spec,
        RenderAction::SetViewport(viewport) => bindings.viewports = vec![*viewport],
        RenderAction::SetViewports(viewports) => {
            if !viewports.is_empty() {
                bindings.viewports = viewports.clone();
            }
        }
        RenderAction::SetScissor(scissor) => bindings.scissors = vec![*scissor],
        RenderAction::SetScissors(scissors) => {
            if !scissors.is_empty() {
                bindings.scissors = scissors.clone();
            }
        }
        RenderAction::SetCullMode(mode) => bindings.cull = *mode,
        RenderAction::SetFillLines(lines) => bindings.fill_lines = *lines,
        RenderAction::SetVertexStride { index, stride } => {
            bindings.strides.insert(*index, *stride);
        }
        RenderAction::SetFrontFacing(winding) => bindings.winding = *winding,
        &RenderAction::SetDepthBias {
            bias,
            slope_scale,
            clamp,
        } => bindings.depth_bias = [bias, slope_scale, clamp],
        RenderAction::SetDepthClamp(clamps) => bindings.depth_clamp = *clamps,
        RenderAction::SetVisibility(target) => bindings.visibility = *target,
        RenderAction::SetBlendColor(color) => bindings.blend_color = *color,
        &RenderAction::SetStencilReference { front, back } => bindings.references = [front, back],
        RenderAction::SetVertexBuffer { index, binding } => bindings.vertex.set_buffer(*index, binding),
        RenderAction::SetVertexBufferOffset { index, offset } => bindings.vertex.set_offset(*index, *offset),
        &RenderAction::SetVertexTexture {
            index,
            handle,
            texture_type,
        } => {
            bindings.vertex.textures.insert(index, (handle, texture_type));
        }
        &RenderAction::SetVertexSampler { index, handle } => {
            bindings.vertex.samplers.insert(index, handle);
        }
        RenderAction::SetFragmentBuffer { index, binding } => bindings.fragment.set_buffer(*index, binding),
        RenderAction::SetFragmentBufferOffset { index, offset } => bindings.fragment.set_offset(*index, *offset),
        &RenderAction::SetFragmentTexture {
            index,
            handle,
            texture_type,
        } => {
            bindings.fragment.textures.insert(index, (handle, texture_type));
        }
        &RenderAction::SetFragmentSampler { index, handle } => {
            bindings.fragment.samplers.insert(index, handle);
        }
        &RenderAction::DrawPrimitives {
            primitive_type,
            vertex_start,
            vertex_count,
            instance_count,
            base_instance,
        } => {
            let counted = Draw::Counted {
                first: vertex_start as u32,
                count: vertex_count as u32,
                instances: instance_count as u32,
                base_instance: base_instance as u32,
            };
            if vertex_count > 0 && instance_count > 0 {
                draw(state, encoder, bindings, primitive_type, counted, &Extra::default())?;
            }
        }
        &RenderAction::DrawIndexedPrimitives {
            primitive_type,
            index_count,
            index_type,
            index_buffer_handle,
            index_buffer_offset,
            instance_count,
            base_vertex,
            base_instance,
        } => {
            let indexed = Draw::Indexed {
                count: index_count,
                index_type,
                buffer: index_buffer_handle,
                offset: index_buffer_offset,
                instances: instance_count as u32,
                base_vertex: base_vertex as i32,
                base_instance: base_instance as u32,
            };
            if index_count > 0 && instance_count > 0 {
                draw(state, encoder, bindings, primitive_type, indexed, &Extra::default())?;
            }
        }
        &RenderAction::DrawFromBuffer {
            primitive_type,
            indices,
            counts,
        } => {
            if state.device.features.first_instance_indirect {
                let indirect = Draw::Indirect { indices, counts };
                draw(state, encoder, bindings, primitive_type, indirect, &Extra::default())?;
            } else if let Some(direct) = vulkan_read_draws::counts(state, encoder, indices, counts)? {
                draw(state, encoder, bindings, primitive_type, direct, &Extra::default())?;
            }
        }
        &RenderAction::SetAmplification { views, first } => {
            let views = views.max(1);
            if views > 1 && !state.device.features.multiview {
                return Err("Vulkan: the chip draws to one view at a time".to_string());
            }
            if first.saturating_add(views) > encoder.targets.layers {
                return Err("Vulkan: views past the layers of the pass".to_string());
            }
            encoder.set_views(state, views, first)?;
        }
        &RenderAction::SetTessellationFactors(factors) => bindings.factors = Some(factors),
        &RenderAction::SetTessellationScale(scale) => bindings.factor_scale = Some(scale),
        RenderAction::DrawPatches(patch) => {
            if patch.counts.is_none() || state.device.features.first_instance_indirect {
                vulkan_patches::draw(state, encoder, bindings, patch)?;
            } else if let Some(direct) = vulkan_read_draws::patches(state, encoder, patch)? {
                vulkan_patches::draw(state, encoder, bindings, &direct)?;
            }
        }
        RenderAction::Group(actions) => {
            let before = bindings.clone();
            for action in actions {
                apply(state, encoder, bindings, action)?;
            }
            *bindings = before;
        }
        RenderAction::MemoryBarrier => {
            encoder.pause(state);
            state.barrier()?;
            encoder.begin(state, None)?;
        }
        RenderAction::DispatchTile { actions, tile } => {
            encoder.pause(state);
            state.barrier()?;
            vulkan_tiles::run(state, &encoder.targets.tile_pass(), *tile, actions)?;
            state.barrier()?;
            encoder.begin(state, None)?;
        }
        RenderAction::Fail(message) => return Err(message.clone()),
    }
    Ok(())
}
