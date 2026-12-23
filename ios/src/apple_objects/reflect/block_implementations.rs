//! `imp_implementationWithBlock`: method implementations that run an Apple block.
//!
//! Used by `reflect::register`. Uses `crate::apple_system::mach` to copy blocks,
//! `crate::loader` to clear the instruction cache, and host `libc` for code pages.
//!
//! Each implementation is a four-instruction stub that moves the receiver into the
//! block's second argument, loads its own block into the first, and jumps to the
//! block's code. Every other register and the stack reach the block untouched.
//!
//! As in Apple's runtime, stubs come in pairs of pages: a page of code, written once
//! and then only run, and behind it a writable page holding each stub's block.
//!
//! Main parts, in order: instruction constants, the free-stub list, `register`, the C
//! entry point, and page building.

use std::sync::Mutex;

use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

use super::super::runtime::Imp;

/// `mov x1, x0`: the receiver becomes the block's first own argument.
const MOVE_RECEIVER: u32 = 0xAA00_03E1;
/// `ldr x0, <address>`: a load relative to this instruction, its offset still empty.
const LOAD_BLOCK: u32 = 0x5800_0000;
/// `ldr x16, [x0, #16]`: the block's code.
const LOAD_INVOKE: u32 = 0xF940_0810;
/// `br x16`.
const JUMP: u32 = 0xD61F_0200;

const STUB_BYTES: usize = 16;
const INSTRUCTION_BYTES: usize = 4;
/// Where the offset sits in a load instruction, counted in instructions.
const LOAD_OFFSET_SHIFT: u32 = 5;
/// Where a stub's block is kept, counted from the stub's place in the data page.
const SLOT_OFFSET: usize = 8;

/// Stubs of the newest page pair that no block has yet.
struct FreeStubs {
    next: usize,
    end: usize,
    page_bytes: usize,
}

static FREE_STUBS: Mutex<FreeStubs> = Mutex::new(FreeStubs {
    next: 0,
    end: 0,
    page_bytes: 0,
});

pub(super) fn register(registry: &mut Registry) {
    registry.function("imp_implementationWithBlock", implementation_with_block as usize);
}

/// Copies `block`, a `^(id self, ...)`, and returns code that calls it when run as
/// a method `(id self, SEL _cmd, ...)`; 0 for a nil block or when memory is out.
extern "C" fn implementation_with_block(block: *mut BlockHeader) -> Imp {
    if block.is_null() {
        return 0;
    }
    // Copied before the lock: a block's copy helper may run the game's own code.
    let block = block_copy(block);
    let mut free = FREE_STUBS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if free.next == free.end && !add_page_pair(&mut free) {
        // Released after the lock: a block's dispose helper may run the game's own code.
        drop(free);
        block_release(block);
        crate::log!("imp_implementationWithBlock: no memory for another page of stubs");
        return 0;
    }
    let stub = free.next;
    free.next += STUB_BYTES;
    unsafe { *((stub + free.page_bytes + SLOT_OFFSET) as *mut usize) = block as usize };
    stub
}

/// Maps a new pair of pages and fills the first with stubs.
fn add_page_pair(free: &mut FreeStubs) -> bool {
    let page_bytes = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
    let pages = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            page_bytes * 2,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    if pages == libc::MAP_FAILED {
        return false;
    }
    let start = pages as usize;
    // The load is the stub's second instruction, so its slot is this far ahead of it.
    let distance = page_bytes + SLOT_OFFSET - INSTRUCTION_BYTES;
    let load = LOAD_BLOCK | (((distance / INSTRUCTION_BYTES) as u32) << LOAD_OFFSET_SHIFT);
    for stub in (start..start + page_bytes).step_by(STUB_BYTES) {
        unsafe { *(stub as *mut [u32; 4]) = [MOVE_RECEIVER, load, LOAD_INVOKE, JUMP] };
    }
    if unsafe { libc::mprotect(pages, page_bytes, libc::PROT_READ | libc::PROT_EXEC) } != 0 {
        unsafe { libc::munmap(pages, page_bytes * 2) };
        return false;
    }
    crate::loader::load::clear_cache(start, start + page_bytes);
    *free = FreeStubs {
        next: start,
        end: start + page_bytes,
        page_bytes,
    };
    true
}
