//! The blocks of our own that the game is handed to answer with.
//!
//! Used by `super::invitations` and `super::admission`. Uses `crate::apple_system::mach`'s blocks.
//!
//! A block holds only the number of the connection it answers for, so one that is never called keeps nothing
//! else alive, and one called late or twice finds nothing to answer. It is an ordinary counted block: whoever
//! keeps it copies it, and it goes with the last release.
//!
//! Main parts, in order: the block, making one and reading its number.

use crate::apple_system::mach::{block_copy, BlockHeader};

#[repr(C)]
struct Handler {
    header: BlockHeader,
    number: u64,
}

static DESCRIPTOR: [usize; 4] = [0, std::mem::size_of::<Handler>(), 0, 0];

/// A new block that runs `invoke`, holding one reference, which the caller gives up with `block_release`.
pub(super) fn make(invoke: usize, number: u64) -> usize {
    let mut block = Handler {
        header: BlockHeader {
            isa: crate::apple_system::mach::stack_block_class(),
            flags: 0,
            reserved: 0,
            invoke,
            descriptor: &DESCRIPTOR,
        },
        number,
    };
    // Copying a block that is not on the heap yet gives its counted copy.
    block_copy(std::ptr::addr_of_mut!(block).cast()) as usize
}

/// The number a block of ours was made with.
///
/// # Safety
/// `block` is one `make` gave, or a copy of it, still alive.
pub(super) unsafe fn number_of(block: usize) -> u64 {
    (*(block as *const Handler)).number
}
