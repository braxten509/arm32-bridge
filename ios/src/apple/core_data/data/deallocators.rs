//! `NSDataDeallocatorFree`/`Unmap`/`VM` and `-[NSData initWithBytesNoCopy:length:deallocator:]`.
//!
//! Used by `crate::apple::register` (after the block classes exist). The three symbols are global
//! blocks a game may call itself or hand to `NSData`.
//!
//! Uses `super::storage::game_free`, `crate::apple_system::mach` (blocks), and
//! `crate::loader::symbols` (the game's own `munmap` and `vm_deallocate`).
//!
//! Main parts, in order: block layout and the table of pending blocks, `register`, the three
//! block bodies, and the `NSData` initializer with its free hook.

use std::collections::HashMap;
use std::sync::Mutex;

use super::storage::game_free;
use super::take_over;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::{leak, lookup, Registry};

const BLOCK_IS_GLOBAL: i32 = 1 << 28;
/// `mach_task_self()` as `vm_deallocate` expects it (the task argument is not looked at).
const CURRENT_TASK: u32 = 0;

/// The blocks to call when buffers handed to `NSData` die: address -> `(block, length)` each.
static PENDING: Mutex<Option<HashMap<usize, Vec<(usize, usize)>>>> = Mutex::new(None);

/// Registers the three deallocator blocks and the `NSData` initializer that takes one.
pub(crate) fn register(registry: &mut Registry) {
    // Read from the table in hand: `lookup` would take the lock registration already holds.
    let isa = registry.get("_NSConcreteGlobalBlock").map_or(0, |(address, _)| address);
    let descriptor = leak([0usize, std::mem::size_of::<BlockHeader>(), 0, 0]) as *const [usize; 4];
    for (name, invoke) in [
        ("NSDataDeallocatorFree", free_bytes as usize),
        ("NSDataDeallocatorUnmap", unmap_bytes as usize),
        ("NSDataDeallocatorVM", deallocate_pages as usize),
    ] {
        let block = leak(BlockHeader {
            isa,
            flags: BLOCK_IS_GLOBAL,
            reserved: 0,
            invoke,
            descriptor,
        });
        registry.data(name, leak(block));
    }
    methods(
        runtime::class_named("NSData"),
        &[(
            "initWithBytesNoCopy:length:deallocator:",
            init_with_deallocator as usize,
        )],
    );
}

extern "C" fn free_bytes(_block: usize, bytes: *mut u8, _length: usize) {
    if !bytes.is_null() {
        game_free()(bytes);
    }
}

extern "C" fn unmap_bytes(_block: usize, bytes: usize, length: usize) {
    if let Some((address, _)) = lookup("_munmap") {
        let unmap: extern "C" fn(usize, usize) -> i32 = unsafe { std::mem::transmute(address) };
        unmap(bytes, length);
    }
}

extern "C" fn deallocate_pages(_block: usize, bytes: usize, length: usize) {
    if let Some((address, _)) = lookup("_vm_deallocate") {
        let deallocate: extern "C" fn(u32, usize, usize) -> i32 = unsafe { std::mem::transmute(address) };
        deallocate(CURRENT_TASK, bytes, length);
    }
}

/// Runs and drops the block waiting for the buffer at `bytes`.
fn run_deallocator(bytes: *mut u8) {
    let entry = {
        let mut pending = PENDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(table) = pending.as_mut() else { return };
        let Some(waiting) = table.get_mut(&(bytes as usize)) else {
            return;
        };
        let entry = waiting.pop();
        if waiting.is_empty() {
            table.remove(&(bytes as usize));
        }
        entry
    };
    if let Some((block, length)) = entry {
        call(block, bytes, length);
        block_release(block as *mut BlockHeader);
    }
}

fn call(block: usize, bytes: *mut u8, length: usize) {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, *mut u8, usize) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, bytes, length);
}

/// A nil deallocator leaves the buffer to the caller, as on Apple.
extern "C" fn init_with_deallocator(this: Id, _: Sel, bytes: *mut u8, length: usize, block: usize) -> Id {
    if block == 0 {
        take_over(this, bytes, length, None);
        return this;
    }
    if bytes.is_null() {
        call(block, bytes, length);
        return runtime::send(this, "init", &[]);
    }
    let held = block_copy(block as *mut BlockHeader) as usize;
    PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(bytes as usize)
        .or_default()
        .push((held, length));
    take_over(this, bytes, length, Some(run_deallocator));
    this
}
