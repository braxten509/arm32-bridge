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

type Repeated = Box<dyn Fn() + Send>;

#[repr(C)]
struct RepeatingBlock {
    header: BlockHeader,
    work: *mut Repeated,
}

/// A heap block that runs `work` each time it is called, as a menu action's handler may be; the caller releases it.
pub(crate) fn repeating_block(work: Repeated) -> usize {
    static DESCRIPTOR: OnceLock<[usize; 4]> = OnceLock::new();
    let size = std::mem::size_of::<RepeatingBlock>();
    let descriptor = DESCRIPTOR.get_or_init(|| [0, size, keep as usize, free_repeating as usize]);
    let block = RepeatingBlock {
        header: BlockHeader {
            isa: MALLOC_BLOCK_CLASS.load(Ordering::Relaxed),
            flags: HEAP_BLOCK_FLAGS | BLOCK_HAS_COPY_DISPOSE,
            reserved: 0,
            invoke: run_repeating as usize,
            descriptor,
        },
        work: Box::into_raw(Box::new(work)),
    };
    // SAFETY: the new memory is as large as the block written into it.
    unsafe {
        let memory = libc::malloc(size) as *mut RepeatingBlock;
        assert!(!memory.is_null(), "out of memory for a block");
        memory.write(block);
        memory as usize
    }
}

extern "C" fn run_repeating(block: *mut RepeatingBlock) {
    // SAFETY: the block holds its work until it is freed.
    unsafe { (*(*block).work)() };
}

extern "C" fn free_repeating(block: *mut RepeatingBlock) {
    // SAFETY: the work was boxed by `repeating_block`, and a block is freed once.
    drop(unsafe { Box::from_raw((*block).work) });
}

type Converting = Box<dyn Fn(usize) -> usize + Send>;

#[repr(C)]
struct ConvertingBlock {
    header: BlockHeader,
    work: *mut Converting,
}

/// A heap block that answers each call with what `work` makes of its argument; the caller releases it.
pub(crate) fn converting_block(work: Converting) -> usize {
    static DESCRIPTOR: OnceLock<[usize; 4]> = OnceLock::new();
    let size = std::mem::size_of::<ConvertingBlock>();
    let descriptor = DESCRIPTOR.get_or_init(|| [0, size, keep as usize, free_converting as usize]);
    let block = ConvertingBlock {
        header: BlockHeader {
            isa: MALLOC_BLOCK_CLASS.load(Ordering::Relaxed),
            flags: HEAP_BLOCK_FLAGS | BLOCK_HAS_COPY_DISPOSE,
            reserved: 0,
            invoke: run_converting as usize,
            descriptor,
        },
        work: Box::into_raw(Box::new(work)),
    };
    // SAFETY: the new memory is as large as the block written into it.
    unsafe {
        let memory = libc::malloc(size) as *mut ConvertingBlock;
        assert!(!memory.is_null(), "out of memory for a block");
        memory.write(block);
        memory as usize
    }
}

extern "C" fn run_converting(block: *mut ConvertingBlock, argument: usize) -> usize {
    // SAFETY: the block holds its work until it is freed.
    unsafe { (*(*block).work)(argument) }
}

extern "C" fn free_converting(block: *mut ConvertingBlock) {
    // SAFETY: the work was boxed by `converting_block`, and a block is freed once.
    drop(unsafe { Box::from_raw((*block).work) });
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
