//! Blocks of our own that a game calls with an answer, which goes to a Rust closure.
//!
//! Used by `services::item_providers`, which asks a game's code for data and gets it later, on any thread.
//! Uses `crate::apple_system::mach` for the shape of a block.
//!
//! Main parts, in order: the block's memory, `answer_block`, and what runs and frees it.

use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};

use crate::apple_system::mach::{BlockHeader, BLOCK_HAS_COPY_DISPOSE, HEAP_BLOCK_FLAGS, MALLOC_BLOCK_CLASS};

const MOST_ARGUMENTS: usize = 3;

type Work = Box<dyn FnOnce([usize; MOST_ARGUMENTS]) + Send>;

#[repr(C)]
struct AnswerBlock {
    header: BlockHeader,
    /// Taken by the first call; later calls do nothing.
    work: *mut Mutex<Option<Work>>,
}

/// A heap block that gives its first call's arguments to `work`; the caller releases it.
pub(crate) fn answer_block(work: Work) -> usize {
    /// Its reserved word, the block's size, and the helpers that copy and free what it holds.
    static DESCRIPTOR: OnceLock<[usize; 4]> = OnceLock::new();
    let size = std::mem::size_of::<AnswerBlock>();
    let descriptor = DESCRIPTOR.get_or_init(|| [0, size, keep as usize, free as usize]);
    let block = AnswerBlock {
        header: BlockHeader {
            isa: MALLOC_BLOCK_CLASS.load(Ordering::Relaxed),
            flags: HEAP_BLOCK_FLAGS | BLOCK_HAS_COPY_DISPOSE,
            reserved: 0,
            invoke: run as usize,
            descriptor,
        },
        work: Box::into_raw(Box::new(Mutex::new(Some(work)))),
    };
    unsafe {
        let memory = libc::malloc(std::mem::size_of::<AnswerBlock>()) as *mut AnswerBlock;
        assert!(!memory.is_null(), "out of memory for a block");
        memory.write(block);
        memory as usize
    }
}

extern "C" fn run(block: *mut AnswerBlock, first: usize, second: usize, third: usize) {
    let work = unsafe { &*(*block).work };
    let work = work.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    if let Some(work) = work {
        work([first, second, third]);
    }
}

/// A heap block is never copied, only counted.
extern "C" fn keep(_copy: *mut AnswerBlock, _block: *mut AnswerBlock) {}

extern "C" fn free(block: *mut AnswerBlock) {
    drop(unsafe { Box::from_raw((*block).work) });
}
