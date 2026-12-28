//! The descriptors only the Vulkan way reads: vertex amplification and tessellation.
//!
//! Used by `super::backend`, whose specs and actions hold them, by the Metal objects that fill them
//! and by the `vulkan_*` files. Over OpenGL ES they are recorded and left alone.
//!
//! Main parts, in order: `PipelineExtras`, then `PatchDraw` and the indices it may name.

use super::draws_from_buffers::CountsPlace;
use crate::apple::graphics::metal_shaders::LinkedFunction;

/// What a render pipeline descriptor says beyond what both ways draw with.
#[derive(Clone, Debug, Default)]
pub(super) struct PipelineExtras {
    /// `maxVertexAmplificationCount`.
    pub(super) amplification: usize,
    /// `rasterSampleCount`.
    pub(super) samples: usize,
    /// Its primitives may be points: it says so, or says nothing.
    pub(super) draws_points: bool,
    /// `MTLTessellationPartitionMode`.
    pub(super) partition: usize,
    /// `tessellationOutputWindingOrder` is clockwise.
    pub(super) clockwise: bool,
    /// `MTLTessellationFactorStepFunction`.
    pub(super) factor_step: usize,
    /// `MTLTessellationControlPointIndexType`: none, 16 or 32 bits.
    pub(super) control_index: usize,
    /// `isTessellationFactorScaleEnabled`.
    pub(super) factor_scaled: bool,
    /// The functions its function tables can hold.
    pub(super) linked: Vec<LinkedFunction>,
}

/// Where control points' indices lie, and how wide they are.
#[derive(Clone, Copy, Debug)]
pub(super) struct ControlIndices {
    pub(super) handle: u64,
    pub(super) offset: usize,
}

/// One `drawPatches` or `drawIndexedPatches`.
#[derive(Clone, Copy, Debug)]
pub(super) struct PatchDraw {
    /// Control points of a patch.
    pub(super) points: u32,
    pub(super) first_patch: u32,
    pub(super) patches: u32,
    pub(super) instances: u32,
    pub(super) base_instance: u32,
    /// The buffer of patch numbers, when the draw picks its patches.
    pub(super) patch_list: Option<u64>,
    pub(super) indices: Option<ControlIndices>,
    /// Patch count, instances, first patch and first instance in a buffer instead.
    pub(super) counts: Option<CountsPlace>,
}

/// The factors `setTessellationFactorBuffer:offset:instanceStride:` names.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct FactorBuffer {
    pub(super) handle: u64,
    pub(super) offset: usize,
    pub(super) instance_stride: usize,
}
