//! `NSFileCoordinator`: takes turns with other apps on a file. No other app shares files here.
//!
//! Used by `super::register`. Uses `crate::apple::shared::object` and `crate::apple_system::mach`.
//!
//! As every turn is free, each block runs at once, with the links it was asked about.
//!
//! Main parts, in order: `register`, and the methods with one link and with two.

use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

pub(super) fn register() {
    methods(
        runtime::class_named("NSFileCoordinator"),
        &[
            (
                "coordinateReadingItemAtURL:options:error:byAccessor:",
                with_one as usize,
            ),
            (
                "coordinateWritingItemAtURL:options:error:byAccessor:",
                with_one as usize,
            ),
            (
                "coordinateReadingItemAtURL:options:writingItemAtURL:options:error:byAccessor:",
                with_two as usize,
            ),
            (
                "coordinateWritingItemAtURL:options:writingItemAtURL:options:error:byAccessor:",
                with_two as usize,
            ),
        ],
    );
}

extern "C" fn with_one(_: Id, _: Sel, link: Id, _options: usize, _error: *mut Id, block: usize) {
    run(block, link, 0);
}

#[allow(clippy::too_many_arguments)]
extern "C" fn with_two(
    _: Id,
    _: Sel,
    first: Id,
    _first_options: usize,
    second: Id,
    _second_options: usize,
    _error: *mut Id,
    block: usize,
) {
    run(block, first, second);
}

fn run(block: usize, first: Id, second: Id) {
    if block == 0 {
        return;
    }
    // SAFETY: the caller hands over a block that takes one or two links; one more argument does no harm.
    let invoke: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    invoke(block, first, second);
}
