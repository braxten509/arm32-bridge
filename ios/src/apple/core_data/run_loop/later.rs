//! Work and Objective-C blocks for later: they run on the main run loop, where UIKit calls delegates.
//!
//! Used by every framework that answers a game later. Uses `super::{post, Work}` and
//! `crate::apple_system::mach` for blocks.
//!
//! Main parts, in order: `later`, `call_block_later`, `call_block_later_releasing` and `call_block_on_main_queue`.

use super::{post, Work};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// Runs `work` later on the main run loop where UIKit invokes delegates.
pub fn later(work: impl FnOnce() + Send + 'static) {
    post(Work::Native(Box::new(work)));
}

/// Calls an Objective-C block later on the main run loop with up to three pointer-sized arguments.
///
/// A block taking fewer parameters ignores the rest. Our copied block is released after it runs.
pub fn call_block_later(block: usize, arguments: [usize; 3]) {
    call_block_later_releasing(block, arguments, Vec::new());
}

/// As `call_block_later`, then lets go of `made`: objects created only to be passed to the block.
pub fn call_block_later_releasing(block: usize, arguments: [usize; 3], made: Vec<Id>) {
    let release_made = move || {
        for object in made {
            runtime::send(object, "release", &[]);
        }
    };
    if block == 0 {
        return release_made();
    }
    let block = block_copy(block as *mut _) as usize;
    later(move || {
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, usize, usize, usize) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, arguments[0], arguments[1], arguments[2]);
        block_release(block as *mut _);
        release_made();
    });
}

/// As `call_block_later`, but as work of the main dispatch queue.
///
/// It waits for the main queue block that is running now to return, even when that block turns the run loop
/// meanwhile. Apple answers some calls that way, such as `openURL:options:completionHandler:`.
pub fn call_block_on_main_queue(block: usize, arguments: [usize; 3]) {
    if block == 0 {
        return;
    }
    let block = block_copy(block as *mut _) as usize;
    post(Work::Queue(Box::new(move || {
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, usize, usize, usize) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, arguments[0], arguments[1], arguments[2]);
        block_release(block as *mut _);
    })));
}
