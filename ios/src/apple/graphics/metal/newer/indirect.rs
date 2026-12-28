//! Indirect command buffer extras: kernel commands, render command settings, and buffer ranges.
//!
//! Used by `super::register`. Uses `super::super::{indirect_commands, compute_encoder, render_encoder,
//! pipelines, buffers, backend}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, kernel commands, render settings, and running from a buffer.

use std::collections::BTreeMap;

use super::super::backend::{ComputeAction, RenderAction};
use super::super::indirect_commands::{self, change, Kept};
use super::super::pipelines::depth_stencil_state_spec;
use super::super::{
    buffers, compute_encoder, define_metal_class, render_encoder, stage_input, MetalRange, MetalRegion, MetalSize,
};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MTLDepthClipModeClamp` and `MTLTriangleFillModeLines`.
const CLAMP: usize = 1;
const LINES: usize = 1;
/// The bytes of `MTLIndirectCommandBufferExecutionRange`.
const RANGE_BYTES: usize = 8;

/// One recorded kernel dispatch with what it sets first.
#[derive(Clone, Default)]
pub(in crate::apple::graphics::metal) struct KernelCommand {
    pipeline: Kept,
    buffers: BTreeMap<usize, (Kept, usize)>,
    shared_memory: BTreeMap<usize, usize>,
    dispatch: Option<(MetalSize, MetalSize)>,
    stage_in_region: Option<MetalRegion>,
}

pub(super) fn register() {
    let command = define_metal_class("MTLIndirectComputeCommand", "NSObject", &["MTLIndirectComputeCommand"]);
    methods(
        command,
        &[
            ("setComputePipelineState:", set_pipeline as usize),
            ("setKernelBuffer:offset:atIndex:", set_buffer as usize),
            (
                "setKernelBuffer:offset:attributeStride:atIndex:",
                set_buffer_stride as usize,
            ),
            ("setThreadgroupMemoryLength:atIndex:", set_shared as usize),
            (
                "concurrentDispatchThreadgroups:threadsPerThreadgroup:",
                dispatch_groups as usize,
            ),
            (
                "concurrentDispatchThreads:threadsPerThreadgroup:",
                dispatch_threads as usize,
            ),
            ("setBarrier", nothing as usize),
            ("clearBarrier", nothing as usize),
            ("setImageblockWidth:height:", nothing_two as usize),
            ("setStageInRegion:", set_region as usize),
            ("reset", reset as usize),
        ],
    );
    methods(
        runtime::class_named("MTLIndirectCommandBuffer"),
        &[
            ("indirectComputeCommandAtIndex:", command_at as usize),
            ("gpuResourceID", resource_id as usize),
        ],
    );
    methods(
        runtime::class_named("MTLIndirectRenderCommand"),
        &[
            (
                "setVertexBuffer:offset:attributeStride:atIndex:",
                set_vertex_stride as usize,
            ),
            ("setDepthStencilState:", set_depth_stencil as usize),
            ("setCullMode:", set_cull as usize),
            ("setFrontFacingWinding:", set_winding as usize),
            ("setTriangleFillMode:", set_fill as usize),
            ("setDepthClipMode:", set_clip as usize),
            ("setDepthBias:slopeScale:clamp:", set_bias as usize),
            ("setBarrier", nothing as usize),
            ("clearBarrier", nothing as usize),
        ],
    );
    methods(
        runtime::class_named("MTLComputeCommandEncoder"),
        &[
            ("executeCommandsInBuffer:withRange:", run_kernels as usize),
            (
                "executeCommandsInBuffer:indirectBuffer:indirectBufferOffset:",
                run_kernels_from as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("MTLRenderCommandEncoder"),
        &[(
            "executeCommandsInBuffer:indirectBuffer:indirectBufferOffset:",
            run_draws_from as usize,
        )],
    );
}

extern "C" fn nothing(_: Id, _: Sel) {}
extern "C" fn nothing_two(_: Id, _: Sel, _width: usize, _height: usize) {}

extern "C" fn resource_id(this: Id, _: Sel) -> u64 {
    this as u64
}

// ----- Kernel commands -----

extern "C" fn command_at(this: Id, _: Sel, index: usize) -> Id {
    indirect_commands::command_object(this, index, "MTLIndirectComputeCommand")
}

extern "C" fn set_pipeline(this: Id, _: Sel, pipeline: Id) {
    change(this, |command| command.kernel.pipeline = Kept::new(pipeline));
}

extern "C" fn set_buffer(this: Id, _: Sel, buffer: Id, offset: usize, index: usize) {
    change(this, |command| {
        command.kernel.buffers.insert(index, (Kept::new(buffer), offset));
    });
}

extern "C" fn set_buffer_stride(this: Id, _: Sel, buffer: Id, offset: usize, _stride: usize, index: usize) {
    set_buffer(this, 0, buffer, offset, index);
}

extern "C" fn set_shared(this: Id, _: Sel, length: usize, index: usize) {
    change(this, |command| {
        command.kernel.shared_memory.insert(index, length);
    });
}

extern "C" fn dispatch_groups(this: Id, selector: Sel, groups: MetalSize, per_group: MetalSize) {
    let threads = MetalSize {
        width: groups.width.saturating_mul(per_group.width),
        height: groups.height.saturating_mul(per_group.height),
        depth: groups.depth.saturating_mul(per_group.depth),
    };
    dispatch_threads(this, selector, threads, per_group);
}

extern "C" fn dispatch_threads(this: Id, _: Sel, threads: MetalSize, per_group: MetalSize) {
    change(this, |command| command.kernel.dispatch = Some((threads, per_group)));
}

extern "C" fn set_region(this: Id, _: Sel, region: MetalRegion) {
    change(this, |command| command.kernel.stage_in_region = Some(region));
}

extern "C" fn reset(this: Id, _: Sel) {
    change(this, |command| command.kernel = KernelCommand::default());
}

extern "C" fn run_kernels(encoder: Id, _: Sel, list: Id, range: MetalRange) {
    compute_encoder::hold(encoder, list);
    for command in indirect_commands::commands_in(list, range) {
        let kernel = command.kernel;
        let Some((threads, per_group)) = kernel.dispatch else {
            continue;
        };
        if kernel.pipeline.object() != 0 {
            runtime::send(encoder, "setComputePipelineState:", &[kernel.pipeline.object()]);
        }
        for (&index, (buffer, offset)) in &kernel.buffers {
            runtime::send(encoder, "setBuffer:offset:atIndex:", &[buffer.object(), *offset, index]);
        }
        for (&index, &length) in &kernel.shared_memory {
            runtime::send(encoder, "setThreadgroupMemoryLength:atIndex:", &[length, index]);
        }
        if let Some(region) = kernel.stage_in_region {
            let region = stage_input::region_of(region);
            compute_encoder::push_action(encoder, ComputeAction::SetStageInRegion(region));
        }
        compute_encoder::push_action(encoder, ComputeAction::Dispatch { threads, per_group });
    }
}

/// The range a buffer holds for running commands.
fn range_from(buffer: Id, offset: usize) -> Option<MetalRange> {
    let (address, length) = buffers::buffer_memory(buffer)?;
    if offset.checked_add(RANGE_BYTES)? > length {
        return None;
    }
    // SAFETY: the eight bytes lie inside the buffer.
    let [location, count] = unsafe { ((address + offset) as *const [u32; 2]).read_unaligned() };
    Some(MetalRange {
        location: location as usize,
        length: count as usize,
    })
}

extern "C" fn run_kernels_from(encoder: Id, _: Sel, list: Id, buffer: Id, offset: usize) {
    if let Some(range) = range_from(buffer, offset) {
        run_kernels(encoder, 0, list, range);
    }
}

extern "C" fn run_draws_from(encoder: Id, _: Sel, list: Id, buffer: Id, offset: usize) {
    if let Some(range) = range_from(buffer, offset) {
        render_encoder::hold(encoder, buffer);
        runtime::send(
            encoder,
            "executeCommandsInBuffer:withRange:",
            &[list, range.location, range.length],
        );
    }
}

// ----- A render command's own settings -----

fn add(this: Id, action: RenderAction) {
    change(this, |command| command.settings.push(action));
}

extern "C" fn set_vertex_stride(this: Id, _: Sel, buffer: Id, offset: usize, stride: usize, index: usize) {
    runtime::send(this, "setVertexBuffer:offset:atIndex:", &[buffer, offset, index]);
    add(this, RenderAction::SetVertexStride { index, stride });
}

extern "C" fn set_depth_stencil(this: Id, _: Sel, state: Id) {
    if let Some(spec) = depth_stencil_state_spec(state) {
        add(this, RenderAction::SetDepthStencil(spec));
    }
}

extern "C" fn set_cull(this: Id, _: Sel, mode: usize) {
    add(this, RenderAction::SetCullMode(mode));
}

extern "C" fn set_winding(this: Id, _: Sel, winding: usize) {
    add(this, RenderAction::SetFrontFacing(winding));
}

extern "C" fn set_fill(this: Id, _: Sel, mode: usize) {
    add(this, RenderAction::SetFillLines(mode == LINES));
}

extern "C" fn set_clip(this: Id, _: Sel, mode: usize) {
    add(this, RenderAction::SetDepthClamp(mode == CLAMP));
}

extern "C" fn set_bias(this: Id, _: Sel, bias: f32, slope_scale: f32, clamp: f32) {
    add(
        this,
        RenderAction::SetDepthBias {
            bias,
            slope_scale,
            clamp,
        },
    );
}
