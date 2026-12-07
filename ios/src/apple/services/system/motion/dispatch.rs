//! Queued `NSOperationQueue` block delivery for CoreMotion push handlers.
//!
//! Used by `super::mod` during main-thread sensor flushes to dispatch copied handler blocks onto
//! their target `NSOperationQueue` while checking channel generations and bounding in-flight work.
//!
//! Uses `super::{begin_in_flight, finish_in_flight, is_channel_generation_live, SensorChannel}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: `PendingDelivery` and block layout types, static block descriptor,
//! `dispatch_delivery`, and private block copy/dispose/invoke trampolines.

use super::{begin_in_flight, finish_in_flight, is_channel_generation_live, SensorChannel};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader, BLOCK_HAS_COPY_DISPOSE};

pub(super) struct PendingDelivery {
    pub(super) manager_id: Id,
    pub(super) kind: SensorChannel,
    pub(super) generation: u64,
    pub(super) queue: Id,
    pub(super) handler: usize,
    pub(super) sample: Id,
}

#[repr(C)]
struct QueuedMotionDelivery {
    header: BlockHeader,
    manager_id: Id,
    kind: SensorChannel,
    generation: u64,
    handler: usize,
    sample: Id,
    tracks_in_flight: bool,
}

#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
    copy: extern "C" fn(*mut BlockHeader, *const BlockHeader),
    dispose: extern "C" fn(*mut BlockHeader),
}

static QUEUED_MOTION_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: std::mem::size_of::<QueuedMotionDelivery>(),
    copy: copy_queued_motion,
    dispose: dispose_queued_motion,
};

/// Enqueues `delivery` on its target `NSOperationQueue` (or runs it inline when `queue == 0`).
pub(super) fn dispatch_delivery(delivery: PendingDelivery) {
    if delivery.queue == 0 {
        if is_channel_generation_live(delivery.manager_id, delivery.kind, delivery.generation) {
            invoke_motion_handler(delivery.handler, delivery.sample);
        }
    } else {
        let mut block = QueuedMotionDelivery {
            header: BlockHeader {
                isa: 0,
                flags: BLOCK_HAS_COPY_DISPOSE,
                reserved: 0,
                invoke: run_queued_motion as usize,
                descriptor: &QUEUED_MOTION_DESCRIPTOR as *const BlockDescriptor as *const [usize; 4],
            },
            manager_id: delivery.manager_id,
            kind: delivery.kind,
            generation: delivery.generation,
            handler: delivery.handler,
            sample: delivery.sample,
            tracks_in_flight: true,
        };
        runtime::send(
            delivery.queue,
            "addOperationWithBlock:",
            &[&mut block as *mut QueuedMotionDelivery as usize],
        );
    }
    block_release(delivery.handler as *mut BlockHeader);
    counted::release(delivery.sample);
    if delivery.queue != 0 {
        counted::release(delivery.queue);
    }
}

fn invoke_motion_handler(handler: usize, sample: Id) {
    if handler == 0 {
        return;
    }
    let invoke = unsafe { (*(handler as *const BlockHeader)).invoke };
    let callback: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
    callback(handler, sample, 0);
}

extern "C" fn copy_queued_motion(destination: *mut BlockHeader, source: *const BlockHeader) {
    unsafe {
        let source = &*(source as *const QueuedMotionDelivery);
        let destination = &mut *(destination as *mut QueuedMotionDelivery);
        destination.handler = block_copy(source.handler as *mut BlockHeader) as usize;
        destination.sample = counted::retain(source.sample);
        if destination.tracks_in_flight {
            begin_in_flight(destination.manager_id, destination.kind);
        }
    }
}

extern "C" fn dispose_queued_motion(block: *mut BlockHeader) {
    unsafe {
        let delivery = &*(block as *const QueuedMotionDelivery);
        block_release(delivery.handler as *mut BlockHeader);
        counted::release(delivery.sample);
        if delivery.tracks_in_flight {
            finish_in_flight(delivery.manager_id, delivery.kind);
        }
    }
}

extern "C" fn run_queued_motion(block: usize) {
    let delivery = unsafe { &*(block as *const QueuedMotionDelivery) };
    if !is_channel_generation_live(delivery.manager_id, delivery.kind, delivery.generation) {
        return;
    }
    let pool = counted::pool_push();
    invoke_motion_handler(delivery.handler, delivery.sample);
    counted::pool_pop(pool);
}
