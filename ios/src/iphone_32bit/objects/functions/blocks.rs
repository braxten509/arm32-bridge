//! 32-bit Apple Blocks runtime: heap promotion, atomic refcounts, and `__block` variables.
//!
//! Used by `objects::functions`, `objects::bridge`, `objects::dispatch`, and `objects::forward`
//! to copy stack blocks to the guest heap, manage thread-safe libclosure refcounts, handle
//! `_Block_object_assign`/`dispose`, and export guest blocks to the host layer.
//! Uses `objects::bridge` block flag constants and `super::{ok, Ctx, Words}`.
//!
//! 32-bit layout: blocks hold `{ isa, flags, reserved, invoke, descriptor }` with descriptor
//! `{ reserved, size, [copy, dispose], [signature] }`; `__block` byref structs hold
//! `{ isa, forwarding, flags, size, [keep, destroy], ... }`.
//!
//! Main parts, in order: libclosure field/layout constants, atomic refcount helpers, public
//! block copy/release/export functions, sibling assign/dispose handlers, and private byref helpers.

use super::super::bridge::{
    set_wrapper_fallback_signature, GuestSide, Special, BLOCK_HAS_COPY_DISPOSE, BLOCK_IS_GLOBAL, BLOCK_NEEDS_FREE,
    BLOCK_REFCOUNT_MASK,
};
use super::{ok, Ctx, Words};
use std::sync::atomic::{AtomicU32, Ordering};

/// `BLOCK_FIELD_IS_OBJECT`: captured Objective-C object pointer.
const FIELD_IS_OBJECT: u32 = 3;
/// `BLOCK_FIELD_IS_BLOCK`: captured nested block pointer.
const FIELD_IS_BLOCK: u32 = 7;
/// `BLOCK_FIELD_IS_BYREF`: captured `__block` forwarding structure.
const FIELD_IS_BYREF: u32 = 8;
/// `BLOCK_FIELD_IS_BYREF | BLOCK_FIELD_IS_WEAK`: a `__weak __block` variable. Apple's runtime copies
/// and releases it exactly like a plain `__block` variable (older compilers emit this flag).
const FIELD_IS_WEAK_BYREF: u32 = FIELD_IS_BYREF | 16;
/// `BLOCK_BYREF_CALLER`: value owned by a `__block` variable's own copy/dispose helper.
const BYREF_CALLER: u32 = 128;
/// Low 5-bit mask selecting the libclosure field kind.
const FIELD_KIND_MASK: u32 = 0x1f;
/// Minimum size in bytes of a 32-bit `Block_layout` header.
const BLOCK_MIN_BYTES: u32 = 20;
/// Minimum size in bytes of a 32-bit `Block_byref` header.
const BYREF_MIN_BYTES: u32 = 16;
/// Refcount step in `flags` (bit 0 is unused by libclosure's refcount field).
const REFCOUNT_STEP: u32 = 2;
/// Initial refcount for a heap-copied `__block` struct (stack frame + copier).
const BYREF_INITIAL_REFCOUNT: u32 = 4;

/// Atomically loads the `flags` word of a heap block or `__block` variable at `address`.
pub fn load_flags(guest: &dyn GuestSide, address: u32) -> u32 {
    flags_word(guest, address).load(Ordering::Acquire)
}

/// Atomically increments a block or `__block` refcount with libclosure saturation semantics.
pub fn count_retain(guest: &dyn GuestSide, address: u32) {
    let _ = flags_word(guest, address).fetch_update(Ordering::AcqRel, Ordering::Acquire, |flags| {
        (flags & BLOCK_REFCOUNT_MASK != BLOCK_REFCOUNT_MASK).then(|| flags + REFCOUNT_STEP)
    });
}

/// Atomically decrements a block or `__block` refcount, returning true when it reaches zero.
///
/// Saturated and already-zero refcounts are left unchanged so callers never double-free.
pub fn count_release(guest: &dyn GuestSide, address: u32) -> bool {
    let before = flags_word(guest, address).fetch_update(Ordering::AcqRel, Ordering::Acquire, |flags| {
        let count = flags & BLOCK_REFCOUNT_MASK;
        (count != BLOCK_REFCOUNT_MASK && count != 0).then(|| flags - REFCOUNT_STEP)
    });
    before.is_ok_and(|flags| flags & BLOCK_REFCOUNT_MASK == REFCOUNT_STEP)
}

/// Implements `_Block_copy`: promotes stack blocks to the heap and retains existing heap blocks.
pub fn block_copy(context: &Ctx, block: u32) -> Result<u32, String> {
    if block == 0 {
        return Ok(0);
    }
    let flags = load_flags(context.g, block + 4);
    if flags & BLOCK_NEEDS_FREE != 0 {
        count_retain(context.g, block + 4);
        return Ok(block);
    }
    let malloc_isa = {
        let bridge = context.lock();
        if flags & BLOCK_IS_GLOBAL != 0 || bridge.special(context.word(block)) == Some(Special::GlobalBlock) {
            return Ok(block);
        }
        bridge.special_isa(Special::MallocBlock)
    };
    let descriptor = context.word(block + 16);
    let size = context.word(descriptor + 4).max(BLOCK_MIN_BYTES);
    let copy = context.g.alloc(size);
    context.g.write(copy, &context.g.read(block, size));
    context.set_word(
        copy + 4,
        (flags & !BLOCK_REFCOUNT_MASK) | BLOCK_NEEDS_FREE | REFCOUNT_STEP,
    );
    if let Some(isa) = malloc_isa {
        context.set_word(copy, isa);
    }
    if flags & BLOCK_HAS_COPY_DISPOSE != 0 {
        context.g.call(context.word(descriptor + 8), &[copy, block])?;
    }
    Ok(copy)
}

/// Implements `_Block_release`: decrements a heap block and disposes/frees it on the last drop.
pub fn block_release(context: &Ctx, block: u32) -> Result<(), String> {
    release_guest_block(context.g, block)
}

/// Releases a guest heap block using only [`GuestSide`] (used by host-side block wrappers).
pub fn release_guest_block(guest: &dyn GuestSide, block: u32) -> Result<(), String> {
    if block == 0 {
        return Ok(());
    }
    let word = |address: u32| u32::from_le_bytes(guest.read(address, 4).try_into().unwrap());
    let flags = load_flags(guest, block + 4);
    if flags & BLOCK_NEEDS_FREE == 0 {
        return Ok(());
    }
    if count_release(guest, block + 4) {
        if flags & BLOCK_HAS_COPY_DISPOSE != 0 {
            let descriptor = word(block + 16);
            guest.call(word(descriptor + 12), &[block])?;
        }
        guest.free(block);
    }
    Ok(())
}

/// Promotes `block` to the heap and returns its host wrapper block with `fallback` signature.
pub fn block_to_host_with_signature(
    context: &Ctx,
    block: u32,
    fallback: &'static std::ffi::CStr,
) -> Result<usize, String> {
    let heap = block_copy(context, block)?;
    let host = context.lock().host_object_for(context.g, heap);
    // The host wrapper retains its own reference to the guest block, so release our temporary one.
    block_release(context, heap)?;
    if let Ok(wrapper) = host {
        set_wrapper_fallback_signature(wrapper, fallback);
    }
    host
}

/// Promotes `block` to the heap and returns its host wrapper block for `void (^)(void)` C APIs.
pub fn block_to_host(context: &Ctx, block: u32) -> Result<usize, String> {
    block_to_host_with_signature(context, block, c"v@?")
}

/// Implements `_Block_object_assign(destination, object, flags)` for block copy helpers.
///
/// Retains captured objects, copies captured blocks, or promotes captured `__block` structs;
/// values tagged `BLOCK_BYREF_CALLER` are stored directly without copying.
pub(super) fn block_object_assign(context: &Ctx, words: Words) -> Result<u64, String> {
    let (destination, object, flags) = (words(0), words(1), words(2));
    let value = match flags & FIELD_KIND_MASK {
        _ if flags & BYREF_CALLER != 0 => object,
        FIELD_IS_OBJECT => context.retain(object)?,
        FIELD_IS_BLOCK => block_copy(context, object)?,
        FIELD_IS_BYREF | FIELD_IS_WEAK_BYREF => byref_copy(context, object)?,
        _ => object,
    };
    context.set_word(destination, value);
    ok(0)
}

/// Implements `_Block_object_dispose(object, flags)` for block dispose helpers.
pub(super) fn block_object_dispose(context: &Ctx, words: Words) -> Result<u64, String> {
    let (object, flags) = (words(0), words(1));
    match flags & FIELD_KIND_MASK {
        _ if flags & BYREF_CALLER != 0 => {}
        FIELD_IS_OBJECT => context.release(object)?,
        FIELD_IS_BLOCK => block_release(context, object)?,
        FIELD_IS_BYREF | FIELD_IS_WEAK_BYREF => byref_release(context, object)?,
        _ => {}
    }
    ok(0)
}

/// Views the `flags` word of a heap block or `__block` struct as an [`AtomicU32`].
///
/// Guest code and host block copy/dispose helpers (which run without the guest lock) update the
/// reference count concurrently from multiple threads.
fn flags_word(guest: &dyn GuestSide, address: u32) -> &AtomicU32 {
    unsafe { &*(guest.host_address(address) as *const AtomicU32) }
}

fn byref_copy(context: &Ctx, byref: u32) -> Result<u32, String> {
    let current = context.word(byref + 4);
    let flags = load_flags(context.g, current + 8);
    if flags & BLOCK_NEEDS_FREE != 0 {
        count_retain(context.g, current + 8);
        return Ok(current);
    }
    let size = context.word(byref + 12).max(BYREF_MIN_BYTES);
    let copy = context.g.alloc(size);
    context.g.write(copy, &context.g.read(byref, size));
    context.set_word(
        copy + 8,
        (flags & !BLOCK_REFCOUNT_MASK) | BLOCK_NEEDS_FREE | BYREF_INITIAL_REFCOUNT,
    );
    context.set_word(copy + 4, copy);
    context.set_word(byref + 4, copy);
    if flags & BLOCK_HAS_COPY_DISPOSE != 0 {
        context.g.call(context.word(byref + 16), &[copy, byref])?;
    }
    Ok(copy)
}

fn byref_release(context: &Ctx, byref: u32) -> Result<(), String> {
    let current = context.word(byref + 4);
    let flags = load_flags(context.g, current + 8);
    if flags & BLOCK_NEEDS_FREE == 0 {
        return Ok(());
    }
    if count_release(context.g, current + 8) {
        if flags & BLOCK_HAS_COPY_DISPOSE != 0 {
            context.g.call(context.word(current + 20), &[current])?;
        }
        context.g.free(current);
    }
    Ok(())
}
