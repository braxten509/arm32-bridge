//! `NSDataDeallocatorFree`/`Unmap`/`VM` and `-[NSData initWithBytesNoCopy:length:deallocator:]`.
//!
//! Used by `crate::apple::register` (after the block classes exist). The three symbols are global
//! blocks a game may call itself or hand to `NSData`.
//!
//! Uses `super::storage::game_free`, `crate::apple_system::mach` (blocks), and
//! `crate::loader::symbols` (the game's own `munmap` and `vm_deallocate`).
//!
//! Main parts, in order: constants, `register`, the three block bodies, and the datas whose bytes the
//! game's own allocator or block frees.

use super::storage::game_free;
use super::{take_over, take_over_with};
use crate::apple::core_data::core_foundation::deallocate_with;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::{leak, lookup, Registry};

const BLOCK_IS_GLOBAL: i32 = 1 << 28;
/// `mach_task_self()` as `vm_deallocate` expects it (the task argument is not looked at).
const CURRENT_TASK: u32 = 0;

/// Registers the three deallocator blocks and the `NSData` initializer that takes one.
pub fn register(registry: &mut Registry) {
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

/// A new data over `bytes`, which the game's own `allocator` frees when the data goes.
pub fn make_over_with_allocator(bytes: *const u8, length: usize, allocator: Id) -> Id {
    let object = super::make_over(std::ptr::null(), 0, None);
    if !bytes.is_null() {
        counted::retain(allocator);
        let free = move |bytes: *mut u8| {
            deallocate_with(allocator, bytes);
            counted::release(allocator);
        };
        take_over_with(object, bytes as *mut u8, length, Box::new(free));
    }
    object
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
    let free = move |bytes: *mut u8| {
        call(held, bytes, length);
        block_release(held as *mut BlockHeader);
    };
    take_over_with(this, bytes, length, Box::new(free));
    this
}
