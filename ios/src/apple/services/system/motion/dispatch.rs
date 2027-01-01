//! Queued `NSOperationQueue` block delivery for CoreMotion push handlers.
//!
//! Used by `super::mod` during main-thread sensor flushes to dispatch copied handler blocks onto
//! their target `NSOperationQueue` while checking channel generations and releasing delivery
//! resources immediately on completion or cancellation.
//!
//! Uses `super::{begin_in_flight, finish_in_flight, is_channel_generation_live, SensorChannel}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: `PendingDelivery` and block layout types, static block descriptor,
//! `dispatch_delivery`, and private block copy/dispose/invoke trampolines.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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
    handler: AtomicUsize,
    sample: AtomicUsize,
    in_flight_active: AtomicBool,
}

#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
    copy: extern "C" fn(*mut BlockHeader, *const BlockHeader),
    dispose: extern "C" fn(*mut BlockHeader),
}

/// Opened each time a queued delivery lets go of what it held, so a test can wait for that.
#[cfg(feature = "own_tests")]
pub(super) static DELIVERY_RELEASED: crate::apple::shared::test_gate::Gate =
    crate::apple::shared::test_gate::Gate::new();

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
                isa: crate::apple_system::mach::stack_block_class(),
                flags: BLOCK_HAS_COPY_DISPOSE,
                reserved: 0,
                invoke: run_queued_motion as usize,
                descriptor: &QUEUED_MOTION_DESCRIPTOR as *const BlockDescriptor as *const [usize; 4],
            },
            manager_id: delivery.manager_id,
            kind: delivery.kind,
            generation: delivery.generation,
            handler: AtomicUsize::new(delivery.handler),
            sample: AtomicUsize::new(delivery.sample),
            in_flight_active: AtomicBool::new(false),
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

fn release_delivery_resources(delivery: &QueuedMotionDelivery) {
    let handler = delivery.handler.swap(0, Ordering::AcqRel);
    let sample = delivery.sample.swap(0, Ordering::AcqRel);
    let was_in_flight = delivery.in_flight_active.swap(false, Ordering::AcqRel);
    if handler != 0 {
        block_release(handler as *mut BlockHeader);
    }
    if sample != 0 {
        counted::release(sample);
    }
    if was_in_flight {
        finish_in_flight(delivery.manager_id, delivery.kind, delivery.generation);
    }
    #[cfg(feature = "own_tests")]
    DELIVERY_RELEASED.open();
}

extern "C" fn copy_queued_motion(destination: *mut BlockHeader, source: *const BlockHeader) {
    unsafe {
        let source = &*(source as *const QueuedMotionDelivery);
        let destination = &*(destination as *const QueuedMotionDelivery);
        let handler = source.handler.load(Ordering::Acquire);
        let sample = source.sample.load(Ordering::Acquire);
        destination
            .handler
            .store(block_copy(handler as *mut BlockHeader) as usize, Ordering::Release);
        destination.sample.store(counted::retain(sample), Ordering::Release);
        destination.in_flight_active.store(true, Ordering::Release);
        begin_in_flight(destination.manager_id, destination.kind, destination.generation);
    }
}

extern "C" fn dispose_queued_motion(block: *mut BlockHeader) {
    let delivery = unsafe { &*(block as *const QueuedMotionDelivery) };
    release_delivery_resources(delivery);
}

extern "C" fn run_queued_motion(block: usize) {
    let delivery = unsafe { &*(block as *const QueuedMotionDelivery) };
    let handler = delivery.handler.swap(0, Ordering::AcqRel);
    let sample = delivery.sample.swap(0, Ordering::AcqRel);
    let was_in_flight = delivery.in_flight_active.swap(false, Ordering::AcqRel);
    if handler != 0
        && sample != 0
        && is_channel_generation_live(delivery.manager_id, delivery.kind, delivery.generation)
    {
        let pool = counted::pool_push();
        invoke_motion_handler(handler, sample);
        counted::pool_pop(pool);
    }
    if handler != 0 {
        block_release(handler as *mut BlockHeader);
    }
    if sample != 0 {
        counted::release(sample);
    }
    if was_in_flight {
        finish_in_flight(delivery.manager_id, delivery.kind, delivery.generation);
    }
    #[cfg(feature = "own_tests")]
    DELIVERY_RELEASED.open();
}
