//! Apple Blocks runtime (`_Block_copy`, `_Block_release`, and captured-object helpers).
//!
//! Used by `super::{dispatch, queues, test_blocks}`, `crate::apple_system::{groups, timers}`,
//! `crate::apple_objects`, `crate::fw/`, and `crate::iphone_32bit/`. Uses `crate::apple::shared::counted` for
//! retaining and releasing captured Objective-C objects, `crate::apple_system::heap` for guest-heap
//! allocation/freeing, and `crate::loader::symbols` for registration.
//!
//! Main parts, in order: block flag constants, `BlockHeader` and `MALLOC_BLOCK_CLASS`, public
//! block copy/release/invoke functions, `register`, and private reference-count and byref helpers.

use crate::apple::shared::counted;
use crate::apple_system::heap;
use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

pub const BLOCK_HAS_COPY_DISPOSE: i32 = 1 << 25;
pub(super) const BLOCK_IS_GLOBAL: i32 = 1 << 28;

const BLOCK_DEALLOCATING: i32 = 0x0001;
const BLOCK_REFCOUNT_MASK: i32 = 0xfffe;
const BLOCK_REFCOUNT_STEP: i32 = 2;
const BLOCK_BYREF_INITIAL_REFCOUNT: i32 = 4;
const BLOCK_NEEDS_FREE: i32 = 1 << 24;
const BLOCK_FIELD_MASK: i32 = 0xff;
const BLOCK_FIELD_IS_OBJECT: i32 = 3;
const BLOCK_FIELD_IS_BLOCK: i32 = 7;
const BLOCK_FIELD_IS_BYREF: i32 = 8;
const BLOCK_FIELD_IS_WEAK_BYREF: i32 = 24;
const BYREF_MIN_SIZE: usize = 24;

pub static STACK_BLOCK_CLASS: AtomicUsize = AtomicUsize::new(0);
pub static MALLOC_BLOCK_CLASS: AtomicUsize = AtomicUsize::new(0);
pub static GLOBAL_BLOCK_CLASS: AtomicUsize = AtomicUsize::new(0);

/// Objective-C class of global blocks (`__NSGlobalBlock__`), or 0 before registration.
pub fn global_block_class() -> usize {
    GLOBAL_BLOCK_CLASS.load(Ordering::Relaxed)
}

/// Objective-C class of stack blocks (`__NSStackBlock__`), or 0 before registration.
pub fn stack_block_class() -> usize {
    STACK_BLOCK_CLASS.load(Ordering::Relaxed)
}

#[repr(C)]
pub struct BlockHeader {
    pub isa: usize,
    pub flags: i32,
    pub reserved: i32,
    pub invoke: usize,
    pub descriptor: *const [usize; 4],
}

#[repr(C)]
struct Byref {
    isa: usize,
    forwarding: *mut Byref,
    flags: i32,
    size: i32,
    keep: usize,
    destroy: usize,
    layout: usize,
}

/// Registers the four Apple block runtime entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("_Block_copy", block_copy as usize);
    registry.function("_Block_release", block_release_for_game as usize);
    registry.function("_Block_object_assign", block_object_assign as usize);
    registry.function("_Block_object_dispose", block_object_dispose as usize);
}

/// `_Block_copy`: copies a stack block to the heap, retains a heap block, and leaves global blocks alone.
pub extern "C" fn block_copy(block: *mut BlockHeader) -> *mut BlockHeader {
    if block.is_null() {
        return block;
    }
    unsafe {
        let flags = load_flags(std::ptr::addr_of!((*block).flags));
        if flags & BLOCK_IS_GLOBAL != 0 {
            return block;
        }
        if flags & BLOCK_NEEDS_FREE != 0 {
            count_retain(std::ptr::addr_of_mut!((*block).flags));
            return block;
        }
        if (*block).descriptor.is_null() {
            return std::ptr::null_mut();
        }
        let descriptor = &*(*block).descriptor;
        let size = descriptor[1];
        let copy = heap::malloc(size) as *mut BlockHeader;
        if copy.is_null() {
            return std::ptr::null_mut();
        }
        std::ptr::copy_nonoverlapping(block as *const u8, copy as *mut u8, size);
        (*copy).isa = MALLOC_BLOCK_CLASS.load(Ordering::Relaxed);
        (*copy).flags = (flags & !(BLOCK_REFCOUNT_MASK | BLOCK_DEALLOCATING)) | BLOCK_NEEDS_FREE | BLOCK_REFCOUNT_STEP;
        if flags & BLOCK_HAS_COPY_DISPOSE != 0 && descriptor[2] != 0 {
            let helper: extern "C" fn(*mut BlockHeader, *mut BlockHeader) = std::mem::transmute(descriptor[2]);
            helper(copy, block);
        }
        copy
    }
}

/// Adds a reference to a block that was copied to the heap; global and stack blocks are left as they are.
pub fn block_retain(block: *mut BlockHeader) {
    // SAFETY: the caller has a live block.
    unsafe {
        if !block.is_null() {
            let flags = load_flags(std::ptr::addr_of!((*block).flags));
            if flags & BLOCK_IS_GLOBAL == 0 && flags & BLOCK_NEEDS_FREE != 0 {
                count_retain(std::ptr::addr_of_mut!((*block).flags));
            }
        }
    }
}

/// Reports whether `block` is a heap-allocated block that participates in reference counting.
pub fn block_is_heap(block: *const BlockHeader) -> bool {
    if block.is_null() {
        return false;
    }
    let flags = unsafe { load_flags(std::ptr::addr_of!((*block).flags)) };
    flags & BLOCK_IS_GLOBAL == 0 && flags & BLOCK_NEEDS_FREE != 0
}

/// Returns the block's current reference count (1 for global/stack blocks, matching libclosure).
pub fn block_retain_count(block: *const BlockHeader) -> usize {
    if block.is_null() {
        return 0;
    }
    let flags = unsafe { load_flags(std::ptr::addr_of!((*block).flags)) };
    if flags & BLOCK_IS_GLOBAL != 0 || flags & BLOCK_NEEDS_FREE == 0 {
        return 1;
    }
    ((flags & BLOCK_REFCOUNT_MASK) >> 1) as usize
}

/// Adds a reference for a weak one; false once the block's last strong reference is gone or deallocating.
pub fn block_retain_weakly(block: *mut BlockHeader) -> bool {
    if block.is_null() {
        return false;
    }
    // SAFETY: the caller keeps the block's memory from being freed (`counted::load_weak_retained`).
    let word = unsafe {
        let flags = load_flags(std::ptr::addr_of!((*block).flags));
        if flags & BLOCK_IS_GLOBAL != 0 || flags & BLOCK_NEEDS_FREE == 0 {
            return true;
        }
        flags_word(std::ptr::addr_of!((*block).flags))
    };
    let before = word.fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
        if current & BLOCK_DEALLOCATING != 0 {
            return None;
        }
        match current & BLOCK_REFCOUNT_MASK {
            0 => None,
            BLOCK_REFCOUNT_MASK => Some(current),
            _ => Some(current + BLOCK_REFCOUNT_STEP),
        }
    });
    before.is_ok()
}

/// Whether a heap block's last strong reference is gone; global and stack blocks are not deallocating.
pub fn block_is_deallocating(block: *mut BlockHeader) -> bool {
    if block.is_null() {
        return false;
    }
    // SAFETY: the caller holds a live or ending block pointer.
    let flags = unsafe { flags_word(std::ptr::addr_of!((*block).flags)).load(Ordering::Acquire) };
    flags & BLOCK_NEEDS_FREE != 0 && flags & BLOCK_REFCOUNT_MASK == 0
}

/// Gives up one reference to a block, for our own code: what it held ends at the next safe point.
pub extern "C" fn block_release(block: *mut BlockHeader) {
    let _waiting = counted::hold_back();
    block_drop(block);
}

/// `_Block_release`, called by the game: what the block held is over on return.
extern "C" fn block_release_for_game(block: *mut BlockHeader) {
    block_drop(block);
    counted::end_now();
}

/// Disposes and frees a heap block when its last reference drops.
pub fn block_drop(block: *mut BlockHeader) {
    if block.is_null() {
        return;
    }
    unsafe {
        let flags = load_flags(std::ptr::addr_of!((*block).flags));
        if flags & BLOCK_IS_GLOBAL != 0 || flags & BLOCK_NEEDS_FREE == 0 {
            return;
        }
        if !count_release(std::ptr::addr_of_mut!((*block).flags)) {
            return;
        }
        counted::forget_weak_block(block as usize);
        if flags & BLOCK_HAS_COPY_DISPOSE != 0 && !(*block).descriptor.is_null() {
            let dispose_address = (*(*block).descriptor)[3];
            if dispose_address != 0 {
                let dispose: extern "C" fn(*mut BlockHeader) = std::mem::transmute(dispose_address);
                dispose(block);
            }
        }
        // `heap::free` handles both guest near-heap allocations (game `malloc`) and host `libc::malloc`.
        heap::free(block as *mut libc::c_void);
    }
}

/// Invokes a zero-argument Apple block by calling its `invoke` function pointer.
pub unsafe fn call_block(block: usize) {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize) = std::mem::transmute((*header).invoke);
    invoke(block);
}

/// The flags word of a heap block or `__block` variable as an atomic, since counts change across threads.
unsafe fn flags_word<'a>(flags: *const i32) -> &'a AtomicI32 {
    &*(flags as *const AtomicI32)
}

/// Reads a block or byref flags word atomically without adding a fence (`ldr` on ARM64).
#[inline]
unsafe fn load_flags(flags: *const i32) -> i32 {
    flags_word(flags).load(Ordering::Relaxed)
}

/// Adds one reference (libclosure's latching increment); saturated or deallocating blocks stay unchanged.
unsafe fn count_retain(flags: *mut i32) {
    let _ = flags_word(flags).fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
        if current & BLOCK_DEALLOCATING != 0 {
            return None;
        }
        (current & BLOCK_REFCOUNT_MASK != BLOCK_REFCOUNT_MASK).then_some(current + BLOCK_REFCOUNT_STEP)
    });
}

/// Removes one reference and reports whether it was the last; transitions count 2 -> `BLOCK_DEALLOCATING`.
unsafe fn count_release(flags: *mut i32) -> bool {
    let before = flags_word(flags).fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
        if current & BLOCK_DEALLOCATING != 0 {
            return None;
        }
        let count = current & BLOCK_REFCOUNT_MASK;
        if count == BLOCK_REFCOUNT_MASK || count == 0 {
            return None;
        }
        if count == BLOCK_REFCOUNT_STEP {
            Some((current - BLOCK_REFCOUNT_STEP) | BLOCK_DEALLOCATING)
        } else {
            Some(current - BLOCK_REFCOUNT_STEP)
        }
    });
    before.is_ok_and(|current| current & BLOCK_REFCOUNT_MASK == BLOCK_REFCOUNT_STEP)
}

unsafe fn byref_copy(source: *mut Byref) -> *mut Byref {
    if source.is_null() {
        return source;
    }
    let source = (*source).forwarding;
    if source.is_null() {
        return source;
    }
    let source_flags = load_flags(std::ptr::addr_of!((*source).flags));
    if source_flags & BLOCK_NEEDS_FREE != 0 {
        count_retain(std::ptr::addr_of_mut!((*source).flags));
        return source;
    }
    let size = ((*source).size as usize).max(BYREF_MIN_SIZE);
    let copy = heap::malloc(size) as *mut Byref;
    if copy.is_null() {
        return std::ptr::null_mut();
    }
    std::ptr::copy_nonoverlapping(source as *const u8, copy as *mut u8, size);
    (*copy).isa = 0;
    (*copy).flags =
        (source_flags & !(BLOCK_REFCOUNT_MASK | BLOCK_DEALLOCATING)) | BLOCK_NEEDS_FREE | BLOCK_BYREF_INITIAL_REFCOUNT;
    (*copy).forwarding = copy;
    (*source).forwarding = copy;
    if source_flags & BLOCK_HAS_COPY_DISPOSE != 0 && (*source).keep != 0 {
        let keep: extern "C" fn(*mut Byref, *mut Byref) = std::mem::transmute((*source).keep);
        keep(copy, source);
    }
    copy
}

/// Runs a `__block` variable's destroy helper and frees it on its last reference.
unsafe fn byref_release(byref: *mut Byref) {
    if byref.is_null() {
        return;
    }
    let byref = (*byref).forwarding;
    if byref.is_null() {
        return;
    }
    let flags = load_flags(std::ptr::addr_of!((*byref).flags));
    if flags & BLOCK_NEEDS_FREE == 0 || !count_release(std::ptr::addr_of_mut!((*byref).flags)) {
        return;
    }
    if flags & BLOCK_HAS_COPY_DISPOSE != 0 && (*byref).destroy != 0 {
        let destroy: extern "C" fn(*mut Byref) = std::mem::transmute((*byref).destroy);
        destroy(byref);
    }
    heap::free(byref as *mut libc::c_void);
}

extern "C" fn block_object_assign(destination: *mut usize, object: usize, flags: i32) {
    unsafe {
        match flags & BLOCK_FIELD_MASK {
            BLOCK_FIELD_IS_BLOCK => *destination = block_copy(object as *mut BlockHeader) as usize,
            BLOCK_FIELD_IS_BYREF | BLOCK_FIELD_IS_WEAK_BYREF => {
                *destination = byref_copy(object as *mut Byref) as usize
            }
            // A captured object: copying the block retains it (counted objects only).
            BLOCK_FIELD_IS_OBJECT => *destination = counted::retain(object),
            // Also BLOCK_BYREF_CALLER (0x80: 131, 135): a __block variable's own value, assigned as it is.
            _ => *destination = object,
        }
    }
}

extern "C" fn block_object_dispose(object: usize, flags: i32) {
    match flags & BLOCK_FIELD_MASK {
        BLOCK_FIELD_IS_OBJECT => counted::release(object),
        BLOCK_FIELD_IS_BLOCK => block_release(object as *mut BlockHeader),
        BLOCK_FIELD_IS_BYREF | BLOCK_FIELD_IS_WEAK_BYREF => unsafe { byref_release(object as *mut Byref) },
        // BLOCK_BYREF_CALLER: a __block variable's own value, never held.
        _ => {}
    }
    // Game code calls this at the end of a scope too, not only while a block goes.
    counted::end_now();
}
