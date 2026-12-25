//! The rest of Apple's `OSAtomic` calls: counting, bits, swaps and the two lock-free lists.
//!
//! Used by `super::register`. Uses `crate::loader::symbols`.
//!
//! Every call here is a full barrier, so the `Barrier` names are the plain ones. The two lists
//! (`OSAtomicEnqueue`, `OSAtomicFifoEnqueue`) are only ever touched through these calls, so one
//! lock keeps them whole.
//!
//! Main parts, in order: `register`, counting, bits, and the lists.

use std::sync::atomic::{AtomicI32, AtomicI64, AtomicU32, AtomicU8, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard};

use crate::loader::symbols::Registry;

pub(super) fn register(registry: &mut Registry) {
    let functions: [(&str, usize); 20] = [
        ("OSAtomicIncrement32", increment_32 as usize),
        ("OSAtomicDecrement32", decrement_32 as usize),
        ("OSAtomicIncrement64", increment_64 as usize),
        ("OSAtomicDecrement64", decrement_64 as usize),
        ("OSAtomicOr32", or_new as usize),
        ("OSAtomicOr32Orig", or_old as usize),
        ("OSAtomicAnd32", and_new as usize),
        ("OSAtomicAnd32Orig", and_old as usize),
        ("OSAtomicXor32", xor_new as usize),
        ("OSAtomicXor32Orig", xor_old as usize),
        ("OSAtomicTestAndSet", set_bit as usize),
        ("OSAtomicTestAndClear", clear_bit as usize),
        ("OSAtomicCompareAndSwapInt", swap_if_same_32 as usize),
        ("OSAtomicCompareAndSwapLong", swap_if_same_64 as usize),
        ("OSAtomicEnqueue", put_on_top as usize),
        ("OSAtomicDequeue", take_from_top as usize),
        ("OSAtomicFifoEnqueue", put_at_end as usize),
        ("OSAtomicFifoDequeue", take_from_start as usize),
        ("OSAtomicAdd32", add_32 as usize),
        ("OSAtomicAdd64", add_64 as usize),
    ];
    for (name, function) in functions {
        registry.function(name, function);
        registry.function(&format!("{name}Barrier"), function);
    }
}

// ----- Counting: each answers the new value -----

unsafe extern "C" fn add_32(amount: i32, value: *const AtomicI32) -> i32 {
    (*value).fetch_add(amount, SeqCst).wrapping_add(amount)
}

unsafe extern "C" fn add_64(amount: i64, value: *const AtomicI64) -> i64 {
    (*value).fetch_add(amount, SeqCst).wrapping_add(amount)
}

unsafe extern "C" fn increment_32(value: *const AtomicI32) -> i32 {
    add_32(1, value)
}

unsafe extern "C" fn decrement_32(value: *const AtomicI32) -> i32 {
    add_32(-1, value)
}

unsafe extern "C" fn increment_64(value: *const AtomicI64) -> i64 {
    add_64(1, value)
}

unsafe extern "C" fn decrement_64(value: *const AtomicI64) -> i64 {
    add_64(-1, value)
}

unsafe extern "C" fn swap_if_same_32(old: i32, new: i32, value: *const AtomicI32) -> bool {
    (*value).compare_exchange(old, new, SeqCst, SeqCst).is_ok()
}

unsafe extern "C" fn swap_if_same_64(old: i64, new: i64, value: *const AtomicI64) -> bool {
    (*value).compare_exchange(old, new, SeqCst, SeqCst).is_ok()
}

// ----- Bits: the plain names answer the new value, `Orig` the old one -----

unsafe extern "C" fn or_old(mask: u32, value: *const AtomicU32) -> u32 {
    (*value).fetch_or(mask, SeqCst)
}

unsafe extern "C" fn or_new(mask: u32, value: *const AtomicU32) -> u32 {
    or_old(mask, value) | mask
}

unsafe extern "C" fn and_old(mask: u32, value: *const AtomicU32) -> u32 {
    (*value).fetch_and(mask, SeqCst)
}

unsafe extern "C" fn and_new(mask: u32, value: *const AtomicU32) -> u32 {
    and_old(mask, value) & mask
}

unsafe extern "C" fn xor_old(mask: u32, value: *const AtomicU32) -> u32 {
    (*value).fetch_xor(mask, SeqCst)
}

unsafe extern "C" fn xor_new(mask: u32, value: *const AtomicU32) -> u32 {
    xor_old(mask, value) ^ mask
}

/// Apple numbers a byte's bits from its highest down: bit 0 is `0x80` of the first byte.
unsafe fn bit_at<'bits>(number: u32, start: *const AtomicU8) -> (&'bits AtomicU8, u8) {
    (&*start.add(number as usize / 8), 0x80 >> (number % 8))
}

/// Answers whether the bit was set before.
unsafe extern "C" fn set_bit(number: u32, start: *const AtomicU8) -> bool {
    let (byte, bit) = bit_at(number, start);
    byte.fetch_or(bit, SeqCst) & bit != 0
}

unsafe extern "C" fn clear_bit(number: u32, start: *const AtomicU8) -> bool {
    let (byte, bit) = bit_at(number, start);
    byte.fetch_and(!bit, SeqCst) & bit != 0
}

// ----- Lists. An item's link is `offset` bytes into it -----

/// Both of Apple's list heads begin with the first item; the second place is the last item of a
/// first-in, first-out list.
#[repr(C)]
struct List {
    first: *mut u8,
    last: *mut u8,
}

fn lists() -> MutexGuard<'static, ()> {
    static LISTS: Mutex<()> = Mutex::new(());
    LISTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

unsafe fn link_of(item: *mut u8, offset: usize) -> *mut *mut u8 {
    item.add(offset).cast()
}

unsafe extern "C" fn put_on_top(list: *mut List, item: *mut u8, offset: usize) {
    let _lists = lists();
    link_of(item, offset).write_unaligned((*list).first);
    (*list).first = item;
}

unsafe extern "C" fn take_from_top(list: *mut List, offset: usize) -> *mut u8 {
    let _lists = lists();
    let item = (*list).first;
    if !item.is_null() {
        (*list).first = link_of(item, offset).read_unaligned();
    }
    item
}

unsafe extern "C" fn put_at_end(list: *mut List, item: *mut u8, offset: usize) {
    let _lists = lists();
    link_of(item, offset).write_unaligned(std::ptr::null_mut());
    if (*list).first.is_null() {
        (*list).first = item;
    } else {
        link_of((*list).last, offset).write_unaligned(item);
    }
    (*list).last = item;
}

unsafe extern "C" fn take_from_start(list: *mut List, offset: usize) -> *mut u8 {
    let _lists = lists();
    let item = (*list).first;
    if item.is_null() {
        return item;
    }
    (*list).first = link_of(item, offset).read_unaligned();
    if (*list).first.is_null() {
        (*list).last = std::ptr::null_mut();
    }
    item
}
