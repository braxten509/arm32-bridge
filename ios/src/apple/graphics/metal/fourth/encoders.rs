//! Metal 4 render, unified compute/blit, and machine-learning encoders built on Metal's encoders.
//!
//! Used by `super::{queue, register}`. Uses `super::{arguments, queue}`, `super::super::{backend,
//! render_encoder, compute_encoder, newer}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, shared calls, the render encoder's draws, the compute encoder,
//! and the machine learning encoder.

use std::collections::BTreeMap;
use std::mem::transmute;

use super::super::backend::{ComputeAction, RenderAction};
use super::super::buffers::buffer_info;
use super::super::draws_from_buffers::CountsPlace;
use super::super::newer::counters;
use super::super::pipelines::compute_pipeline_handle;
use super::super::{compute_encoder as compute, define_metal_class, render_encoder, MetalRange, MetalSize};
use super::arguments::{autoreleased, bind, place_of};
use super::queue::inner_of;
use crate::apple::shared::object::methods;
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties;
use crate::apple_objects::runtime::{self, Id, Sel};

mod acceleration;
use acceleration::{accel_build, accel_copy, accel_refit, accel_refit_options, accel_write_size};
mod tiles;
use tiles::{
    dispatch_tile, draw_mesh_unsupported, render_execute_indirect, set_color_attachment_map, set_depth_bounds,
    set_imageblock, set_object_shared, set_render_pipeline, set_render_shared, tile_height, tile_width,
};

static SHARED_MEMORY: PerObject<BTreeMap<usize, usize>> = PerObject::new();
static OBJECT_MEMORY: PerObject<BTreeMap<usize, usize>> = PerObject::new();

/// `MTLRenderStageVertex` and `MTLRenderStageFragment`.
const VERTEX_STAGE: usize = 1;
const FRAGMENT_STAGE: usize = 2;
const VERTEX_CALLS: [&str; 3] = [
    "setVertexBuffer:offset:atIndex:",
    "setVertexTexture:atIndex:",
    "setVertexSamplerState:atIndex:",
];
const FRAGMENT_CALLS: [&str; 3] = [
    "setFragmentBuffer:offset:atIndex:",
    "setFragmentTexture:atIndex:",
    "setFragmentSamplerState:atIndex:",
];
const COMPUTE_CALLS: [&str; 3] = [
    "setBuffer:offset:atIndex:",
    "setTexture:atIndex:",
    "setSamplerState:atIndex:",
];
const COMPUTE_KIND: u64 = 1;
const BLIT_KIND: u64 = 2;

/// Copies and fills, which a Metal 4 compute encoder takes like a Metal blit encoder.
const BLIT_CALLS: [&str; 14] = [
    "copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:",
    "copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
    "copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:options:",
    "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:",
    "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:options:",
    "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
    "copyFromTexture:toTexture:",
    "generateMipmapsForTexture:",
    "fillBuffer:range:value:",
    "optimizeContentsForGPUAccess:",
    "optimizeContentsForGPUAccess:slice:level:",
    "optimizeContentsForCPUAccess:",
    "optimizeContentsForCPUAccess:slice:level:",
    "copyIndirectCommandBuffer:sourceRange:destination:destinationIndex:",
];

pub(super) fn register() {
    let render = define_metal_class("MTL4RenderCommandEncoder", "MTLRenderCommandEncoder", &[]);
    methods(
        render,
        &[
            ("setRenderPipelineState:", set_render_pipeline as usize),
            ("setArgumentTable:atStages:", set_stage_table as usize),
            ("drawPrimitives:vertexStart:vertexCount:", draw as usize),
            (
                "drawPrimitives:vertexStart:vertexCount:instanceCount:",
                draw_instanced as usize,
            ),
            (
                "drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:",
                draw_based as usize,
            ),
            ("drawPrimitives:indirectBuffer:", draw_indirect as usize),
            (
                "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferLength:",
                draw_indexed as usize,
            ),
            (
                "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferLength:instanceCount:",
                draw_indexed_instanced as usize,
            ),
            (
                "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferLength:instanceCount:baseVertex:baseInstance:",
                draw_indexed_based as usize,
            ),
            (
                "drawIndexedPrimitives:indexType:indexBuffer:indexBufferLength:indirectBuffer:",
                draw_indexed_indirect as usize,
            ),
            ("setColorAttachmentMap:", set_color_attachment_map as usize),
            ("writeTimestampWithGranularity:afterStage:intoHeap:atIndex:", render_timestamp as usize),
            ("dispatchThreadsPerTile:", dispatch_tile as usize),
            (
                "drawMeshThreadgroups:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
                draw_mesh_unsupported as usize,
            ),
            (
                "drawMeshThreadgroupsWithIndirectBuffer:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
                draw_mesh_unsupported as usize,
            ),
            (
                "drawMeshThreads:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
                draw_mesh_unsupported as usize,
            ),
            ("executeCommandsInBuffer:indirectBuffer:", render_execute_indirect as usize),
            ("setDepthTestMinBound:maxBound:", set_depth_bounds as usize),
            ("setObjectThreadgroupMemoryLength:atIndex:", set_object_shared as usize),
            ("setThreadgroupMemoryLength:offset:atIndex:", set_render_shared as usize),
            ("setVertexAmplificationCount:viewMappings:", nothing_two as usize),
            ("tileWidth", tile_width as usize),
            ("tileHeight", tile_height as usize),
        ],
    );
    let kernel = define_metal_class("MTL4ComputeCommandEncoder", "NSObject", &["MTL4ComputeCommandEncoder"]);
    methods(
        kernel,
        &[
            ("setArgumentTable:", set_table as usize),
            ("setComputePipelineState:", set_pipeline as usize),
            ("setThreadgroupMemoryLength:atIndex:", set_shared as usize),
            ("setImageblockWidth:height:", set_imageblock as usize),
            ("stages", compute_stages as usize),
            ("dispatchThreads:threadsPerThreadgroup:", dispatch_threads as usize),
            ("dispatchThreadgroups:threadsPerThreadgroup:", dispatch_groups as usize),
            (
                "dispatchThreadgroupsWithIndirectBuffer:threadsPerThreadgroup:",
                dispatch_indirect as usize,
            ),
            ("dispatchThreadsWithIndirectBuffer:", dispatch_threads_indirect as usize),
            ("executeCommandsInBuffer:withRange:", run_commands as usize),
            ("executeCommandsInBuffer:indirectBuffer:", run_commands_indirect as usize),
            ("optimizeIndirectCommandBuffer:withRange:", nothing_three as usize),
            ("resetCommandsInBuffer:withRange:", forward as usize),
            (
                "copyFromTexture:sourceSlice:sourceLevel:toTexture:destinationSlice:destinationLevel:sliceCount:levelCount:",
                forward as usize,
            ),
            (
                "copyFromTensor:sourceOrigin:sourceDimensions:toTensor:destinationOrigin:destinationDimensions:",
                nothing_six as usize,
            ),
            (
                "copyFromTensor:sourceOrigin:sourceDimensions:sourcePlane:toTensor:destinationOrigin:destinationDimensions:destinationPlane:",
                nothing_eight as usize,
            ),
            ("buildAccelerationStructure:descriptor:scratchBuffer:", accel_build as usize),
            (
                "refitAccelerationStructure:descriptor:destination:scratchBuffer:",
                accel_refit as usize,
            ),
            (
                "refitAccelerationStructure:descriptor:destination:scratchBuffer:options:",
                accel_refit_options as usize,
            ),
            (
                "copyAccelerationStructure:toAccelerationStructure:",
                accel_copy as usize,
            ),
            (
                "copyAndCompactAccelerationStructure:toAccelerationStructure:",
                accel_copy as usize,
            ),
            (
                "writeCompactedAccelerationStructureSize:toBuffer:",
                accel_write_size as usize,
            ),
            (
                "writeTimestampWithGranularity:intoHeap:atIndex:",
                kernel_timestamp as usize,
            ),
            ("endEncoding", end_encoding as usize),
        ],
    );
    let blits: Vec<(&str, usize)> = BLIT_CALLS.iter().map(|&call| (call, forward as usize)).collect();
    methods(kernel, &blits);
    let learning = define_metal_class(
        "MTL4MachineLearningCommandEncoder",
        "NSObject",
        &["MTL4MachineLearningCommandEncoder"],
    );
    methods(
        learning,
        &[
            ("setPipelineState:", nothing_one as usize),
            ("setArgumentTable:", nothing_one as usize),
            ("dispatchNetworkWithIntermediatesHeap:", nothing_one as usize),
        ],
    );
    for (class, barrier_fn, fence_fn) in [
        (render, render_barrier as usize, render_fence as usize),
        (kernel, compute_barrier as usize, compute_fence as usize),
        (learning, nothing_three as usize, nothing_two as usize),
    ] {
        methods(
            class,
            &[
                ("commandBuffer", command_buffer_of as usize),
                (
                    "barrierAfterEncoderStages:beforeEncoderStages:visibilityOptions:",
                    barrier_fn,
                ),
                ("barrierAfterQueueStages:beforeStages:visibilityOptions:", barrier_fn),
                ("barrierAfterStages:beforeQueueStages:visibilityOptions:", barrier_fn),
                ("updateFence:afterEncoderStages:", fence_fn),
                ("waitForFence:beforeEncoderStages:", fence_fn),
            ],
        );
    }
    runtime::on_object_finished(|dead| {
        SHARED_MEMORY.forget(dead);
        OBJECT_MEMORY.forget(dead);
    });
    for class in [kernel, learning] {
        methods(
            class,
            &[
                ("insertDebugSignpost:", nothing_one as usize),
                ("pushDebugGroup:", nothing_one as usize),
                ("popDebugGroup", nothing as usize),
                ("label", label_of as usize),
                ("setLabel:", set_label as usize),
            ],
        );
    }
    methods(learning, &[("endEncoding", nothing as usize)]);
}

extern "C" fn nothing(_: Id, _: Sel) {}
extern "C" fn nothing_one(_: Id, _: Sel, _first: usize) {}
extern "C" fn nothing_two(_: Id, _: Sel, _first: usize, _second: usize) {}
extern "C" fn nothing_three(_: Id, _: Sel, _first: usize, _second: usize, _third: usize) {}
extern "C" fn nothing_six(
    _: Id,
    _: Sel,
    _first: usize,
    _second: usize,
    _third: usize,
    _fourth: usize,
    _fifth: usize,
    _sixth: usize,
) {
}
#[allow(clippy::too_many_arguments)]
extern "C" fn nothing_eight(
    _: Id,
    _: Sel,
    _first: usize,
    _second: usize,
    _third: usize,
    _fourth: usize,
    _fifth: usize,
    _sixth: usize,
    _seventh: usize,
    _eighth: usize,
) {
}
extern "C" fn render_barrier(this: Id, _: Sel, _first: usize, _second: usize, _third: usize) {
    render_encoder::push_action(this, RenderAction::MemoryBarrier);
}

extern "C" fn render_fence(this: Id, _: Sel, _fence: Id, _stages: usize) {
    render_encoder::push_action(this, RenderAction::MemoryBarrier);
}

extern "C" fn compute_barrier(this: Id, _: Sel, _first: usize, _second: usize, _third: usize) {
    order_compute_work(this);
}

extern "C" fn compute_fence(this: Id, _: Sel, _fence: Id, _stages: usize) {
    order_compute_work(this);
}

fn order_compute_work(this: Id) {
    let current = kept(this, "inner");
    if current != 0 && properties::property_get(this, "innerKind") == Some(COMPUTE_KIND) {
        compute::push_action(current, ComputeAction::MemoryBarrier);
    } else if current != 0 {
        end_encoding(this, 0);
    }
}

extern "C" fn compute_stages(_: Id, _: Sel) -> usize {
    // MTLStages: dispatch (1 << 1) | blit (1 << 2)
    6
}

extern "C" fn dispatch_threads_indirect(this: Id, _: Sel, counts: u64) {
    let encoder = ready_to_dispatch(this);
    let Some((buffer, offset)) = place_of(counts) else {
        return;
    };
    let Some((handle, _)) = buffer_info(buffer) else {
        return;
    };
    compute::note_sync_buffer(encoder, buffer);
    compute::push_action(
        encoder,
        ComputeAction::DispatchThreadsFromBuffer {
            counts: CountsPlace { handle, offset },
        },
    );
}

extern "C" fn run_commands_indirect(this: Id, _: Sel, list: Id, counts: u64) {
    let encoder = ready_to_dispatch(this);
    if let Some((buffer, offset)) = place_of(counts) {
        runtime::send(
            encoder,
            "executeCommandsInBuffer:indirectBuffer:indirectBufferOffset:",
            &[list, buffer, offset],
        );
    }
}

extern "C" fn command_buffer_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "buffer").unwrap_or(0) as Id
}

extern "C" fn label_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "label").unwrap_or(0) as Id
}

extern "C" fn set_label(this: Id, _: Sel, label: Id) {
    properties::property_set_object(this, "label", label);
}

fn kept(this: Id, key: &'static str) -> Id {
    properties::property_get(this, key).unwrap_or(0) as Id
}

// ----- Render -----

extern "C" fn set_stage_table(this: Id, _: Sel, table: Id, stages: usize) {
    if stages & VERTEX_STAGE != 0 {
        properties::property_set_object(this, "vertexTable", table);
    }
    if stages & FRAGMENT_STAGE != 0 {
        properties::property_set_object(this, "fragmentTable", table);
    }
}

/// Binds what the tables hold now, which is what a draw sees.
fn bind_stages(this: Id) {
    bind(kept(this, "vertexTable"), this, VERTEX_CALLS);
    bind(kept(this, "fragmentTable"), this, FRAGMENT_CALLS);
}

fn draw_counted(this: Id, primitive_type: usize, start: usize, count: usize, instances: usize, first: usize) {
    bind_stages(this);
    render_encoder::push_action(
        this,
        RenderAction::DrawPrimitives {
            primitive_type,
            vertex_start: start,
            vertex_count: count,
            instance_count: instances,
            base_instance: first,
        },
    );
}

extern "C" fn draw(this: Id, _: Sel, primitive_type: usize, start: usize, count: usize) {
    draw_counted(this, primitive_type, start, count, 1, 0);
}

extern "C" fn draw_instanced(this: Id, _: Sel, primitive_type: usize, start: usize, count: usize, instances: usize) {
    draw_counted(this, primitive_type, start, count, instances, 0);
}

extern "C" fn draw_based(
    this: Id,
    _: Sel,
    primitive_type: usize,
    start: usize,
    count: usize,
    instances: usize,
    first: usize,
) {
    draw_counted(this, primitive_type, start, count, instances, first);
}

extern "C" fn draw_indirect(this: Id, _: Sel, primitive_type: usize, counts: u64) {
    bind_stages(this);
    if let Some((buffer, offset)) = place_of(counts) {
        runtime::send(
            this,
            "drawPrimitives:indirectBuffer:indirectBufferOffset:",
            &[primitive_type, buffer, offset],
        );
    }
}

fn draw_listed(this: Id, primitive_type: usize, count: usize, kind: usize, indices: u64, rest: [usize; 3]) {
    bind_stages(this);
    let Some((buffer, offset)) = place_of(indices) else {
        return;
    };
    let call = "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:";
    runtime::send(
        this,
        call,
        &[primitive_type, count, kind, buffer, offset, rest[0], rest[1], rest[2]],
    );
}

extern "C" fn draw_indexed(
    this: Id,
    _: Sel,
    primitive_type: usize,
    count: usize,
    kind: usize,
    indices: u64,
    _length: usize,
) {
    draw_listed(this, primitive_type, count, kind, indices, [1, 0, 0]);
}

extern "C" fn draw_indexed_instanced(
    this: Id,
    _: Sel,
    primitive_type: usize,
    count: usize,
    kind: usize,
    indices: u64,
    _length: usize,
    instances: usize,
) {
    draw_listed(this, primitive_type, count, kind, indices, [instances, 0, 0]);
}

extern "C" fn draw_indexed_based(
    this: Id,
    _: Sel,
    primitive_type: usize,
    count: usize,
    kind: usize,
    indices: u64,
    _length: usize,
    instances: usize,
    base_vertex: usize,
    base_instance: usize,
) {
    draw_listed(
        this,
        primitive_type,
        count,
        kind,
        indices,
        [instances, base_vertex, base_instance],
    );
}

extern "C" fn draw_indexed_indirect(
    this: Id,
    _: Sel,
    primitive_type: usize,
    kind: usize,
    indices: u64,
    _length: usize,
    counts: u64,
) {
    bind_stages(this);
    let (Some((list, start)), Some((buffer, offset))) = (place_of(indices), place_of(counts)) else {
        return;
    };
    let call = "drawIndexedPrimitives:indexType:indexBuffer:indexBufferOffset:indirectBuffer:indirectBufferOffset:";
    runtime::send(this, call, &[primitive_type, kind, list, start, buffer, offset]);
}

extern "C" fn render_timestamp(this: Id, _: Sel, _granularity: usize, _stage: usize, heap: Id, index: usize) {
    let buffer = render_encoder::command_buffer_of(this);
    counters::sample_later(buffer, heap, index as isize, true);
}

// ----- Compute and copies -----

pub(super) extern "C" fn compute_encoder(this: Id, _: Sel) -> Id {
    let encoder = autoreleased("MTL4ComputeCommandEncoder");
    properties::property_set_object(encoder, "buffer", this);
    properties::property_set_object(encoder, "commands", inner_of(this));
    encoder
}

/// The Metal encoder of a kind, ending one of the other kind first.
fn inner_encoder(this: Id, kind: u64) -> Id {
    let current = kept(this, "inner");
    if current != 0 && properties::property_get(this, "innerKind") == Some(kind) {
        return current;
    }
    if current != 0 {
        runtime::send(current, "endEncoding", &[]);
    }
    let maker = if kind == COMPUTE_KIND {
        "computeCommandEncoder"
    } else {
        "blitCommandEncoder"
    };
    let encoder = runtime::send(kept(this, "commands"), maker, &[]);
    properties::property_set_object(this, "inner", encoder);
    properties::property_set(this, "innerKind", kind);
    if kind == COMPUTE_KIND {
        let pipeline = kept(this, "pipeline");
        if pipeline != 0 {
            runtime::send(encoder, "setComputePipelineState:", &[pipeline]);
        }
        if let Some(slots) = SHARED_MEMORY.read(this, Clone::clone) {
            for (index, length) in slots {
                runtime::send(encoder, "setThreadgroupMemoryLength:atIndex:", &[length, index]);
            }
        }
    }
    encoder
}

extern "C" fn set_table(this: Id, _: Sel, table: Id) {
    properties::property_set_object(this, "table", table);
}

extern "C" fn set_pipeline(this: Id, _: Sel, pipeline: Id) {
    properties::property_set_object(this, "pipeline", pipeline);
    let encoder = inner_encoder(this, COMPUTE_KIND);
    runtime::send(encoder, "setComputePipelineState:", &[pipeline]);
}

extern "C" fn set_shared(this: Id, _: Sel, length: usize, index: usize) {
    SHARED_MEMORY.with(this, |slots| {
        slots.insert(index, length);
    });
    let encoder = inner_encoder(this, COMPUTE_KIND);
    runtime::send(encoder, "setThreadgroupMemoryLength:atIndex:", &[length, index]);
}

fn ready_to_dispatch(this: Id) -> Id {
    let encoder = inner_encoder(this, COMPUTE_KIND);
    bind(kept(this, "table"), encoder, COMPUTE_CALLS);
    encoder
}

extern "C" fn dispatch_threads(this: Id, _: Sel, threads: MetalSize, per_group: MetalSize) {
    let encoder = ready_to_dispatch(this);
    compute::push_action(encoder, ComputeAction::Dispatch { threads, per_group });
}

extern "C" fn dispatch_groups(this: Id, selector: Sel, groups: MetalSize, per_group: MetalSize) {
    let threads = MetalSize {
        width: groups.width.saturating_mul(per_group.width),
        height: groups.height.saturating_mul(per_group.height),
        depth: groups.depth.saturating_mul(per_group.depth),
    };
    dispatch_threads(this, selector, threads, per_group);
}

extern "C" fn dispatch_indirect(this: Id, _: Sel, counts: u64, per_group: MetalSize) {
    let encoder = ready_to_dispatch(this);
    let Some((buffer, offset)) = place_of(counts) else {
        return;
    };
    let name = "dispatchThreadgroupsWithIndirectBuffer:indirectBufferOffset:threadsPerThreadgroup:";
    let selector = runtime::sel(name);
    if let Some(found) = runtime::imp_for(encoder, selector) {
        // SAFETY: the method takes a buffer, an offset and a size.
        let call: extern "C" fn(Id, Sel, Id, usize, MetalSize) = unsafe { transmute(found) };
        call(encoder, selector, buffer, offset, per_group);
    }
}

extern "C" fn run_commands(this: Id, _: Sel, list: Id, range: MetalRange) {
    let encoder = ready_to_dispatch(this);
    runtime::send(
        encoder,
        "executeCommandsInBuffer:withRange:",
        &[list, range.location, range.length],
    );
}

extern "C" fn kernel_timestamp(this: Id, _: Sel, _granularity: usize, heap: Id, index: usize) {
    counters::sample_later(kept(this, "commands"), heap, index as isize, true);
}

/// Hands a copy or fill to the blit encoder. Sizes, origins and ranges arrive as words, which is
/// how they are passed, so the words go on unchanged.
#[allow(clippy::too_many_arguments)]
extern "C" fn forward(
    this: Id,
    selector: Sel,
    one: usize,
    two: usize,
    three: usize,
    four: usize,
    five: usize,
    six: usize,
    seven: usize,
    eight: usize,
    nine: usize,
    ten: usize,
) {
    let encoder = inner_encoder(this, BLIT_KIND);
    if let Some(found) = runtime::imp_for(encoder, selector) {
        type Words = extern "C" fn(Id, Sel, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize);
        // SAFETY: every argument of these calls is a whole number or a pointer, passed in order.
        let call: Words = unsafe { transmute(found) };
        call(
            encoder, selector, one, two, three, four, five, six, seven, eight, nine, ten,
        );
    }
}

extern "C" fn end_encoding(this: Id, _: Sel) {
    let current = kept(this, "inner");
    if current != 0 {
        runtime::send(current, "endEncoding", &[]);
        properties::property_set_object(this, "inner", 0);
    }
}

// ----- Machine learning -----

/// Networks need Core ML's model packages, which cannot be run here, so no pipeline reaches this.
pub(super) extern "C" fn learning_encoder(this: Id, _: Sel) -> Id {
    let encoder = autoreleased("MTL4MachineLearningCommandEncoder");
    properties::property_set_object(encoder, "buffer", this);
    encoder
}
