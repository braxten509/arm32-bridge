//! Runs a game's "done" block on another thread, where Apple runs it.
//!
//! A game may hold its main thread until such a block has come, so it must never need that thread.
//! Used by Metal, MetalKit, SpriteKit, AVFoundation, UIKit's pictures and the `described` tables.
//! Uses `crate::apple_system::mach` (queues and blocks), `counted` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `DoneBlock` (a copied block with what it gets), `run`, `tell` and `tell_words`.

use super::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{
    block_copy, block_release, closure_block, dispatch_get_global_queue, send_copied, BlockHeader,
};

const MOST_ARGUMENTS: usize = 3;

/// A copy of a game's block, together with what it is going to be given.
pub struct DoneBlock {
    block: usize,
    arguments: [usize; MOST_ARGUMENTS],
    /// Let go of when the block has run.
    objects: Vec<Id>,
}

impl DoneBlock {
    /// Copies `block` and holds on to the `objects` it gets; `None` without a block.
    pub fn new(block: usize, objects: &[Id]) -> Option<Self> {
        let block = block_copy(block as *mut BlockHeader) as usize;
        if block == 0 {
            return None;
        }
        let mut arguments = [0; MOST_ARGUMENTS];
        for (place, &object) in arguments.iter_mut().zip(objects) {
            *place = object;
        }
        let objects: Vec<Id> = objects.iter().copied().filter(|&object| object != 0).collect();
        for &object in &objects {
            runtime::send(object, "retain", &[]);
        }
        Some(Self {
            block,
            arguments,
            objects,
        })
    }

    /// The same with other objects than it was made with; whoever calls this keeps them alive meanwhile.
    pub fn give(mut self, objects: &[Id]) {
        for (place, &object) in self.arguments.iter_mut().zip(objects) {
            *place = object;
        }
        self.call();
    }

    /// Calls the block here and now, then lets go of everything.
    pub fn call(self) {
        let invoke = unsafe { (*(self.block as *const BlockHeader)).invoke };
        let invoke: extern "C" fn(usize, usize, usize, usize) = unsafe { std::mem::transmute(invoke) };
        let [first, second, third] = self.arguments;
        invoke(self.block, first, second, third);
    }
}

impl Drop for DoneBlock {
    fn drop(&mut self) {
        block_release(self.block as *mut BlockHeader);
        for &object in &self.objects {
            runtime::send(object, "release", &[]);
        }
    }
}

/// Runs `work` on `queue` (0: one of the shared ones), in a pool of its own.
pub fn run(queue: usize, work: impl FnOnce() + Send + 'static) {
    let queue = if queue == 0 {
        dispatch_get_global_queue(0, 0)
    } else {
        queue
    };
    let pooled = move || {
        let mark = counted::pool_mark();
        work();
        counted::pool_drain(mark);
    };
    send_copied(queue, closure_block(Box::new(pooled)));
}

/// Calls `block` with up to three objects on another thread; it lives on until then, and so do they.
pub fn tell(block: usize, objects: &[Id]) {
    if let Some(done) = DoneBlock::new(block, objects) {
        run(0, move || done.call());
    }
}

/// The same with arguments that need not be objects; `made` are new ones only the block gets.
pub fn tell_words(block: usize, arguments: [usize; MOST_ARGUMENTS], made: Vec<Id>) {
    match DoneBlock::new(block, &[]) {
        Some(mut done) => {
            done.arguments = arguments;
            done.objects = made;
            run(0, move || done.call());
        }
        None => made.into_iter().for_each(|object| {
            runtime::send(object, "release", &[]);
        }),
    }
}
