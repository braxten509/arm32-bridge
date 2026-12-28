//! Metal's tessellation calls: what a pipeline says about patches, the factor buffer and the patch draws.
//!
//! Used by `super::pipeline_descriptors`, which gives the pipeline descriptor the properties here and
//! asks for `pipeline_extras`, and by `super::render_encoder`, whose class gets the methods here. The
//! calls are recorded as `super::backend` actions; the Vulkan way draws them.
//!
//! Main parts, in order: the descriptor properties and `pipeline_extras`, then the encoder methods.

use super::backend::RenderAction;
use super::backend_extras::{ControlIndices, FactorBuffer, PatchDraw, PipelineExtras};
use super::buffers::buffer_info;
use super::draws_from_buffers::CountsPlace;
use super::newer::linking;
use super::render_encoder::{note_sync_buffer, push_action};
use super::{define_usize_property, pipeline_descriptors};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{Class, Id, Sel};

const INDEX_NONE: usize = 0;
/// `MTLPrimitiveTopologyClassUnspecified` and `Point`.
const UNSAID_TOPOLOGY: u64 = 0;
const POINT_TOPOLOGY: u64 = 1;
const WINDING_CLOCKWISE: u64 = 0;

define_usize_property!(prop_partition, prop_set_partition, "tessellationPartitionMode", 0);
define_usize_property!(prop_winding, prop_set_winding, "tessellationOutputWindingOrder", 0);
define_usize_property!(
    prop_factor_step,
    prop_set_factor_step,
    "tessellationFactorStepFunction",
    0
);
define_usize_property!(
    prop_control_index,
    prop_set_control_index,
    "tessellationControlPointIndexType",
    INDEX_NONE
);
define_usize_property!(
    prop_factor_scaled,
    prop_set_factor_scaled,
    "tessellationFactorScaleEnabled",
    0
);

/// Gives `MTLRenderPipelineDescriptor` the tessellation properties.
pub(super) fn register_properties(descriptor: Class) {
    methods(
        descriptor,
        &[
            ("tessellationPartitionMode", prop_partition as usize),
            ("setTessellationPartitionMode:", prop_set_partition as usize),
            ("tessellationOutputWindingOrder", prop_winding as usize),
            ("setTessellationOutputWindingOrder:", prop_set_winding as usize),
            ("tessellationFactorStepFunction", prop_factor_step as usize),
            ("setTessellationFactorStepFunction:", prop_set_factor_step as usize),
            ("tessellationControlPointIndexType", prop_control_index as usize),
            ("setTessellationControlPointIndexType:", prop_set_control_index as usize),
            ("isTessellationFactorScaleEnabled", factor_scale_enabled as usize),
            ("setTessellationFactorScaleEnabled:", set_factor_scale_enabled as usize),
        ],
    );
}

extern "C" fn factor_scale_enabled(this: Id, command: Sel) -> bool {
    prop_factor_scaled(this, command) != 0
}

extern "C" fn set_factor_scale_enabled(this: Id, command: Sel, enabled: bool) {
    prop_set_factor_scaled(this, command, usize::from(enabled));
}

/// What `descriptor` says about patches, amplification and samples.
pub(super) fn pipeline_extras(descriptor: Id) -> PipelineExtras {
    let number = |key: &'static str, otherwise: u64| property_get(descriptor, key).unwrap_or(otherwise);
    PipelineExtras {
        amplification: number("maxVertexAmplificationCount", 1) as usize,
        samples: pipeline_descriptors::sample_count(descriptor),
        draws_points: matches!(
            number("inputPrimitiveTopology", UNSAID_TOPOLOGY),
            UNSAID_TOPOLOGY | POINT_TOPOLOGY
        ),
        partition: number("tessellationPartitionMode", 0) as usize,
        clockwise: number("tessellationOutputWindingOrder", WINDING_CLOCKWISE) == WINDING_CLOCKWISE,
        factor_step: number("tessellationFactorStepFunction", 0) as usize,
        control_index: number("tessellationControlPointIndexType", 0) as usize,
        factor_scaled: number("tessellationFactorScaleEnabled", 0) != 0,
        linked: linking::linked_bitcode(descriptor),
    }
}

/// Gives `MTLRenderCommandEncoder` the factor buffer and the patch draws.
pub(super) fn register_draws(encoder: Class) {
    methods(
        encoder,
        &[
            (
                "setTessellationFactorBuffer:offset:instanceStride:",
                set_factor_buffer as usize,
            ),
            ("setTessellationFactorScale:", set_factor_scale as usize),
            (
                "drawPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:instanceCount:baseInstance:",
                draw_patches as usize,
            ),
            (
                "drawPatches:patchIndexBuffer:patchIndexBufferOffset:indirectBuffer:indirectBufferOffset:",
                draw_patches_from_buffer as usize,
            ),
            (
                "drawIndexedPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:controlPointIndexBuffer:controlPointIndexBufferOffset:instanceCount:baseInstance:",
                draw_indexed_patches as usize,
            ),
            (
                "drawIndexedPatches:patchIndexBuffer:patchIndexBufferOffset:controlPointIndexBuffer:controlPointIndexBufferOffset:indirectBuffer:indirectBufferOffset:",
                draw_indexed_patches_from_buffer as usize,
            ),
        ],
    );
}

extern "C" fn set_factor_buffer(this: Id, _: Sel, buffer: Id, offset: usize, instance_stride: usize) {
    let Some((handle, _)) = buffer_info(buffer) else {
        return;
    };
    note_sync_buffer(this, buffer);
    let factors = FactorBuffer {
        handle,
        offset,
        instance_stride,
    };
    push_action(this, RenderAction::SetTessellationFactors(factors));
}

extern "C" fn set_factor_scale(this: Id, _: Sel, scale: f32) {
    push_action(this, RenderAction::SetTessellationScale(scale));
}

/// The number of the patch list's buffer, held for the run, or `None` for a draw without one.
fn patch_list(this: Id, buffer: Id) -> Option<u64> {
    let (handle, _) = buffer_info(buffer)?;
    note_sync_buffer(this, buffer);
    Some(handle)
}

fn control_indices(this: Id, buffer: Id, offset: usize) -> Option<ControlIndices> {
    let (handle, _) = buffer_info(buffer)?;
    note_sync_buffer(this, buffer);
    Some(ControlIndices { handle, offset })
}

fn counts_in(this: Id, buffer: Id, offset: usize) -> Option<CountsPlace> {
    let (handle, _) = buffer_info(buffer)?;
    note_sync_buffer(this, buffer);
    Some(CountsPlace { handle, offset })
}

#[allow(clippy::too_many_arguments)]
extern "C" fn draw_patches(
    this: Id,
    _: Sel,
    points: usize,
    first_patch: usize,
    patches: usize,
    list: Id,
    _list_offset: usize,
    instances: usize,
    base_instance: usize,
) {
    let draw = PatchDraw {
        points: points as u32,
        first_patch: first_patch as u32,
        patches: patches as u32,
        instances: instances as u32,
        base_instance: base_instance as u32,
        patch_list: patch_list(this, list),
        indices: None,
        counts: None,
    };
    push_action(this, RenderAction::DrawPatches(draw));
}

extern "C" fn draw_patches_from_buffer(
    this: Id,
    _: Sel,
    points: usize,
    list: Id,
    _list_offset: usize,
    counts: Id,
    offset: usize,
) {
    let Some(counts) = counts_in(this, counts, offset) else {
        return;
    };
    let draw = PatchDraw {
        points: points as u32,
        first_patch: 0,
        patches: 0,
        instances: 0,
        base_instance: 0,
        patch_list: patch_list(this, list),
        indices: None,
        counts: Some(counts),
    };
    push_action(this, RenderAction::DrawPatches(draw));
}

#[allow(clippy::too_many_arguments)]
extern "C" fn draw_indexed_patches(
    this: Id,
    _: Sel,
    points: usize,
    first_patch: usize,
    patches: usize,
    list: Id,
    _list_offset: usize,
    index_buffer: Id,
    index_offset: usize,
    instances: usize,
    base_instance: usize,
) {
    let Some(indices) = control_indices(this, index_buffer, index_offset) else {
        return;
    };
    let draw = PatchDraw {
        points: points as u32,
        first_patch: first_patch as u32,
        patches: patches as u32,
        instances: instances as u32,
        base_instance: base_instance as u32,
        patch_list: patch_list(this, list),
        indices: Some(indices),
        counts: None,
    };
    push_action(this, RenderAction::DrawPatches(draw));
}

#[allow(clippy::too_many_arguments)]
extern "C" fn draw_indexed_patches_from_buffer(
    this: Id,
    _: Sel,
    points: usize,
    list: Id,
    _list_offset: usize,
    index_buffer: Id,
    index_offset: usize,
    counts: Id,
    offset: usize,
) {
    let (Some(indices), Some(counts)) = (
        control_indices(this, index_buffer, index_offset),
        counts_in(this, counts, offset),
    ) else {
        return;
    };
    let draw = PatchDraw {
        points: points as u32,
        first_patch: 0,
        patches: 0,
        instances: 0,
        base_instance: 0,
        patch_list: patch_list(this, list),
        indices: Some(indices),
        counts: Some(counts),
    };
    push_action(this, RenderAction::DrawPatches(draw));
}
