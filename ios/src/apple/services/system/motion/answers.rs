//! A game's motion handlers, called on their queue, and the records handed to them.
//!
//! Used by `super::phone`. Uses `apple_system::mach`'s blocks, `shared::done_blocks` and `services::extras`.
//!
//! Main parts, in order: a handler, running off the main thread, and filling records.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::apple::services::extras;
use crate::apple::shared::properties::{property_set, property_set_new};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, closure_block, BlockHeader};

/// The game's copied block and the `NSOperationQueue` it is to be called on.
struct Held {
    block: usize,
    queue: Id,
    /// The game stopped what it was for: it is not called any more.
    stopped: AtomicBool,
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.block != 0 {
            block_release(self.block as *mut BlockHeader);
        }
        if self.queue != 0 {
            counted::release(self.queue);
        }
    }
}

/// A handler that may be called again and again, until the last holder lets go of it.
#[derive(Clone)]
pub(super) struct Handler(Arc<Held>);

impl Handler {
    /// A handler for `queue`; with 0 it is called on the thread that tells it.
    pub(super) fn new(block: usize, queue: Id) -> Self {
        let block = if block == 0 {
            0
        } else {
            block_copy(block as *mut BlockHeader) as usize
        };
        if queue != 0 {
            counted::retain(queue);
        }
        let stopped = AtomicBool::new(false);
        Self(Arc::new(Held { block, queue, stopped }))
    }

    /// Ends this handler: a call already waiting on its queue is not made.
    pub(super) fn cancel(&self) {
        self.0.stopped.store(true, Ordering::Release);
    }

    pub(super) fn is_cancelled(&self) -> bool {
        self.0.stopped.load(Ordering::Acquire)
    }

    /// Calls the block with these arguments; `owned` objects are let go afterwards.
    pub(super) fn tell(&self, arguments: [usize; 3], owned: &[Id]) {
        let owned = owned.to_vec();
        let held = self.0.clone();
        let queue = held.queue;
        let call = move || {
            if held.block != 0 && !held.stopped.load(Ordering::Acquire) {
                let pool = counted::pool_push();
                let invoke = unsafe { (*(held.block as *const BlockHeader)).invoke };
                let invoke: extern "C" fn(usize, usize, usize, usize) = unsafe { std::mem::transmute(invoke) };
                let [first, second, third] = arguments;
                invoke(held.block, first, second, third);
                counted::pool_pop(pool);
            }
            owned.into_iter().for_each(counted::release);
        };
        if queue == 0 {
            call();
            return;
        }
        let block = closure_block(Box::new(call));
        runtime::send(queue, "addOperationWithBlock:", &[block]);
        block_release(block as *mut BlockHeader);
    }
}

/// Runs `work` off the main thread, as Apple calls the pedometer's handlers.
pub(super) fn elsewhere(work: impl FnOnce() + Send + 'static) {
    done_blocks::run(0, work);
}

/// A new record of a class, owned by the caller.
pub(super) fn record(class: &str) -> Id {
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    runtime::send(made, "init", &[])
}

/// Keeps the date of these seconds since 2001 in a record.
pub(super) fn date(record: Id, key: &'static str, seconds: f64) {
    property_set_new(record, key, extras::date(seconds));
}

/// Keeps a number just made.
pub(super) fn number_of(record: Id, key: &'static str, number: Id) {
    property_set_new(record, key, number);
}

pub(super) fn flag(record: Id, key: &'static str, on: bool) {
    property_set(record, key, u64::from(on));
}

pub(super) fn flag_number(record: Id, key: &'static str, value: u64) {
    property_set(record, key, value);
}

/// `CMLogItem`'s time: seconds since the phone started.
pub(super) fn time(record: Id, seconds: f64) {
    property_set(record, "timestamp", seconds.to_bits());
}

/// Stamps a record with the time it is now, as its start says it.
pub(super) fn stamp(record: Id) {
    let process = runtime::send(runtime::class_named("NSProcessInfo"), "processInfo", &[]);
    let selector = runtime::sel("systemUptime");
    if let Some(up) = runtime::imp_for(process, selector) {
        // SAFETY: `systemUptime` takes nothing and gives seconds.
        let up: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(up) };
        time(record, up(process, selector));
    }
}
