//! Metal 4's command queue, allocator and command buffer, each buffer recording into a Metal one.
//!
//! Used by `super::register`. Uses `super::super::{commands, events, render_encoder, newer}`,
//! `super::encoders`, `shared`, `apple_system::mach` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the device's makers, the queue, committing, and the command buffer.

use super::super::backend::backend;
use super::super::newer::{counters, waiting};
use super::super::{alloc_tracked, commands, define_metal_class, events, render_encoder, MetalRange};
use crate::apple::shared::object::methods;
use crate::apple::shared::{counted, done_blocks, properties};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// `MTL4BufferRange`: an address and a length.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct BufferRange {
    address: u64,
    length: u64,
}

pub(super) fn register() {
    methods(
        runtime::class_named("MTLDevice"),
        &[
            ("newMTL4CommandQueue", new_queue as usize),
            ("newMTL4CommandQueueWithDescriptor:error:", new_queue_described as usize),
            ("newCommandAllocator", new_allocator as usize),
            (
                "newCommandAllocatorWithDescriptor:error:",
                new_allocator_described as usize,
            ),
            ("newCommandBuffer", new_buffer as usize),
        ],
    );
    let queue = define_metal_class("MTL4CommandQueue", "NSObject", &["MTL4CommandQueue"]);
    methods(
        queue,
        &[
            ("commit:count:", commit as usize),
            ("commit:count:options:", commit_with_options as usize),
            ("signalEvent:value:", signal_event as usize),
            ("waitForEvent:value:", wait_for_event as usize),
            ("signalDrawable:", nothing_one as usize),
            ("waitForDrawable:", nothing_one as usize),
            ("addResidencySet:", keep_one as usize),
            ("addResidencySets:count:", keep_many as usize),
            ("removeResidencySet:", nothing_one as usize),
            ("removeResidencySets:count:", nothing_two as usize),
            ("updateTextureMappings:heap:operations:count:", nothing_four as usize),
            (
                "copyTextureMappingsFromTexture:toTexture:operations:count:",
                nothing_four as usize,
            ),
            ("updateBufferMappings:heap:operations:count:", nothing_four as usize),
            (
                "copyBufferMappingsFromBuffer:toBuffer:operations:count:",
                nothing_four as usize,
            ),
            ("label", label_of as usize),
            ("device", device_of as usize),
        ],
    );
    let allocator = define_metal_class("MTL4CommandAllocator", "NSObject", &["MTL4CommandAllocator"]);
    methods(
        allocator,
        &[
            ("reset", nothing as usize),
            ("allocatedSize", allocated_size as usize),
            ("label", label_of as usize),
            ("device", device_of as usize),
        ],
    );
    let buffer = define_metal_class("MTL4CommandBuffer", "NSObject", &["MTL4CommandBuffer"]);
    methods(
        buffer,
        &[
            ("beginCommandBufferWithAllocator:", begin as usize),
            ("beginCommandBufferWithAllocator:options:", begin_with_options as usize),
            ("endCommandBuffer", nothing as usize),
            ("renderCommandEncoderWithDescriptor:", render_encoder_of as usize),
            (
                "renderCommandEncoderWithDescriptor:options:",
                render_encoder_options as usize,
            ),
            ("computeCommandEncoder", super::encoders::compute_encoder as usize),
            (
                "machineLearningCommandEncoder",
                super::encoders::learning_encoder as usize,
            ),
            ("useResidencySet:", keep_one as usize),
            ("useResidencySets:count:", keep_many as usize),
            ("pushDebugGroup:", nothing_one as usize),
            ("popDebugGroup", nothing as usize),
            ("writeTimestampIntoHeap:atIndex:", write_timestamp as usize),
            (
                "resolveCounterHeap:withRange:intoBuffer:waitFence:updateFence:",
                resolve_heap as usize,
            ),
            ("label", label_of as usize),
            ("setLabel:", set_label as usize),
            ("device", device_of as usize),
        ],
    );
    let feedback = define_metal_class("MTL4CommitFeedback", "NSObject", &["MTL4CommitFeedback"]);
    methods(
        feedback,
        &[
            ("error", feedback_error as usize),
            ("GPUStartTime", feedback_start as usize),
            ("GPUEndTime", feedback_end as usize),
        ],
    );
    let options = define_metal_class("MTL4CommitOptions", "NSObject", &[]);
    methods(options, &[("addFeedbackHandler:", add_feedback_handler as usize)]);
}

extern "C" fn nothing(_: Id, _: Sel) {}
extern "C" fn nothing_one(_: Id, _: Sel, _first: usize) {}
extern "C" fn nothing_two(_: Id, _: Sel, _first: usize, _second: usize) {}
extern "C" fn nothing_four(_: Id, _: Sel, _first: usize, _second: usize, _third: usize, _fourth: usize) {}

extern "C" fn label_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "label").unwrap_or(0) as Id
}

extern "C" fn set_label(this: Id, _: Sel, label: Id) {
    properties::property_set_object(this, "label", label);
}

extern "C" fn device_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "device").unwrap_or(0) as Id
}

extern "C" fn keep_one(this: Id, _: Sel, set: Id) {
    properties::property_set_object(this, "residencySet", set);
}

extern "C" fn keep_many(this: Id, _: Sel, list: *const Id, count: usize) {
    if !list.is_null() && count > 0 {
        // SAFETY: the game gives `count` sets.
        keep_one(this, 0, unsafe { *list });
    }
}

extern "C" fn allocated_size(_: Id, _: Sel) -> usize {
    0
}

fn made(class: &str, device: Id, descriptor: Id) -> Id {
    let object = alloc_tracked(class);
    properties::property_set_object(object, "device", device);
    if descriptor != 0 {
        let label = runtime::send(descriptor, "label", &[]);
        properties::property_set_object(object, "label", label);
    }
    object
}

/// A queue of ours that runs what this Metal 4 queue commits, in the order committed.
fn inner_queue(queue: Id) -> Id {
    let known = properties::property_get(queue, "inner").unwrap_or(0) as Id;
    if known != 0 {
        return known;
    }
    let device = device_of(queue, 0);
    let inner = runtime::send(device, "newCommandQueue", &[]);
    properties::property_set_object(queue, "inner", inner);
    counted::release(inner);
    inner
}

extern "C" fn new_queue(this: Id, _: Sel) -> Id {
    made("MTL4CommandQueue", this, 0)
}

extern "C" fn new_queue_described(this: Id, _: Sel, descriptor: Id, _error: *mut Id) -> Id {
    made("MTL4CommandQueue", this, descriptor)
}

extern "C" fn new_allocator(this: Id, _: Sel) -> Id {
    made("MTL4CommandAllocator", this, 0)
}

extern "C" fn new_allocator_described(this: Id, _: Sel, descriptor: Id, _error: *mut Id) -> Id {
    made("MTL4CommandAllocator", this, descriptor)
}

extern "C" fn new_buffer(this: Id, _: Sel) -> Id {
    made("MTL4CommandBuffer", this, 0)
}

// ----- Committing -----

/// The Metal command buffer a Metal 4 one records into.
pub(super) fn inner_of(buffer: Id) -> Id {
    properties::property_get(buffer, "inner").unwrap_or(0) as Id
}

fn inner_buffers(list: *const Id, count: usize) -> Vec<Id> {
    if list.is_null() {
        return Vec::new();
    }
    // SAFETY: the game gives `count` command buffers.
    let buffers = unsafe { std::slice::from_raw_parts(list, count) };
    buffers
        .iter()
        .map(|&buffer| inner_of(buffer))
        .filter(|&inner| inner != 0)
        .collect()
}

fn commit_buffers(queue: Id, buffers: &[Id]) {
    let inner = inner_queue(queue);
    for &buffer in buffers {
        commands::set_queue(buffer, inner);
        runtime::send(buffer, "commit", &[]);
    }
}

extern "C" fn commit(this: Id, _: Sel, list: *const Id, count: usize) {
    commit_buffers(this, &inner_buffers(list, count));
}

extern "C" fn commit_with_options(this: Id, _: Sel, list: *const Id, count: usize, options: Id) {
    let buffers = inner_buffers(list, count);
    let handler = properties::property_get(options, "handler").unwrap_or(0) as usize;
    if let (Some(&first), Some(&last), true) = (buffers.first(), buffers.last(), handler != 0) {
        let block = block_copy(handler as *mut BlockHeader) as usize;
        let feedback = alloc_tracked("MTL4CommitFeedback");
        commands::add_after_run(
            first,
            Box::new(move |started, _| properties::property_set(feedback, "start", started)),
        );
        commands::add_after_run(
            last,
            Box::new(move |_, ended| {
                properties::property_set(feedback, "end", ended);
                done_blocks::tell(block, &[feedback]);
                block_release(block as *mut BlockHeader);
                counted::release(feedback);
            }),
        );
    }
    commit_buffers(this, &buffers);
}

extern "C" fn add_feedback_handler(this: Id, _: Sel, handler: usize) {
    if handler != 0 {
        let block = block_copy(handler as *mut BlockHeader) as usize;
        properties::property_set(this, "handler", block as u64);
    }
}

extern "C" fn feedback_error(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn feedback_start(this: Id, _: Sel) -> f64 {
    properties::property_get(this, "start").unwrap_or(0) as f64 / 1e9
}

extern "C" fn feedback_end(this: Id, _: Sel) -> f64 {
    properties::property_get(this, "end").unwrap_or(0) as f64 / 1e9
}

extern "C" fn signal_event(this: Id, _: Sel, event: Id, value: u64) {
    if event == 0 {
        return;
    }
    counted::retain(event);
    waiting::submit_job(
        inner_queue(this),
        Vec::new(),
        Box::new(move || events::raise(event, value, backend().completion_mark())),
    );
}

extern "C" fn wait_for_event(this: Id, _: Sel, event: Id, value: u64) {
    if event != 0 {
        waiting::submit_job(inner_queue(this), vec![(event, value)], Box::new(|| {}));
    }
}

// ----- Command buffers -----

extern "C" fn begin(this: Id, _: Sel, _allocator: Id) {
    let device = device_of(this, 0);
    let maker = properties::property_get(this, "maker").unwrap_or(0) as Id;
    let maker = if maker == 0 {
        let queue = runtime::send(device, "newCommandQueue", &[]);
        properties::property_set_object(this, "maker", queue);
        counted::release(queue);
        queue
    } else {
        maker
    };
    let inner = runtime::send(maker, "commandBuffer", &[]);
    properties::property_set_object(this, "inner", inner);
}

extern "C" fn begin_with_options(this: Id, selector: Sel, allocator: Id, _options: Id) {
    begin(this, selector, allocator);
}

extern "C" fn render_encoder_of(this: Id, _: Sel, descriptor: Id) -> Id {
    let inner = inner_of(this);
    counters::note_render_samples(inner, descriptor);
    let device = device_of(this, 0);
    render_encoder::make_render_encoder_of("MTL4RenderCommandEncoder", device, inner, descriptor)
}

extern "C" fn render_encoder_options(this: Id, selector: Sel, descriptor: Id, _options: usize) -> Id {
    render_encoder_of(this, selector, descriptor)
}

extern "C" fn write_timestamp(this: Id, _: Sel, heap: Id, index: usize) {
    counters::sample_later(inner_of(this), heap, index as isize, true);
}

extern "C" fn resolve_heap(this: Id, _: Sel, heap: Id, range: MetalRange, target: BufferRange, _wait: Id, _update: Id) {
    let inner = inner_of(this);
    if heap == 0 || inner == 0 {
        return;
    }
    counted::retain(heap);
    commands::add_after_run(
        inner,
        Box::new(move |_, _| {
            let found = super::super::buffers::buffer_at(target.address);
            if let (Some(bytes), Some((buffer, offset))) = (counters::sample_bytes(heap, range), found) {
                if let Some((address, length)) = super::super::buffers::buffer_memory(buffer) {
                    let room = length
                        .saturating_sub(offset)
                        .min(bytes.len())
                        .min(target.length as usize);
                    // SAFETY: `room` bytes from `offset` lie inside the buffer.
                    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (address + offset) as *mut u8, room) };
                    super::super::buffers::sync_buffer_to_gpu(buffer);
                }
            }
            counted::release(heap);
        }),
    );
}
