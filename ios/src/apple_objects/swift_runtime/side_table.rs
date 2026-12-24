//! Swift 5 inline reference-count word layout and the side table it can point to.
//!
//! Used by `super::heap_object`, `super::references`, and `super::boxes` to count strong,
//! unowned, and weak references on native Swift objects.
//!
//! Uses `super` guest-allocator helpers.
//!
//! Main parts, in order: inline bit layout constants, `SideTableEntry`, and the helpers that
//! create, find, and release side tables.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use super::{guest_allocate, guest_deallocate, HeapObject, MINIMUM_ALIGNMENT_MASK};

/// Bit 0 of inline `ref_counts`: set for pure Swift deallocation.
pub(super) const PURE_SWIFT_DEALLOC_BIT: u64 = 1;
/// Shift of the 31-bit inline unowned reference count (bits 1..31).
pub(super) const UNOWNED_SHIFT: u32 = 1;
/// Mask isolating the 31-bit inline unowned reference count.
pub(super) const UNOWNED_MASK: u64 = ((1u64 << 31) - 1) << UNOWNED_SHIFT;
/// One inline unowned reference increment (`1 << 1`).
pub(super) const UNOWNED_ONE: u64 = 1u64 << UNOWNED_SHIFT;
/// Bit 32 of inline `ref_counts`: object is deinitializing.
pub(super) const IS_DEINITING_BIT: u64 = 1u64 << 32;
/// Shift of the 30-bit inline strong extra reference count (bits 33..62).
pub(super) const STRONG_EXTRA_SHIFT: u32 = 33;
/// Maximum inline strong extra count.
pub(super) const STRONG_EXTRA_MAX: u64 = (1u64 << 30) - 1;
/// Mask isolating the inline strong extra reference count.
pub(super) const STRONG_EXTRA_MASK: u64 = STRONG_EXTRA_MAX << STRONG_EXTRA_SHIFT;
/// One inline strong reference increment (`1 << 33`).
pub(super) const STRONG_EXTRA_ONE: u64 = 1u64 << STRONG_EXTRA_SHIFT;
/// Bit 62: side-table indicator when paired with `USE_SLOW_RC_BIT`.
const SIDE_TABLE_MARK_BIT: u64 = 1u64 << 62;
/// Bit 63: slow-path reference count indicator (side table or immortal).
const USE_SLOW_RC_BIT: u64 = 1u64 << 63;
/// Combined bits 62 and 63 indicating the lower bits hold `side_table_pointer >> 3`.
const SIDE_TABLE_FLAGS: u64 = SIDE_TABLE_MARK_BIT | USE_SLOW_RC_BIT;
/// Shift applied to an 8-byte-aligned side-table pointer when stored in `ref_counts`.
const SIDE_TABLE_POINTER_SHIFT: u32 = 3;
/// Inline `ref_counts` value for immortal static objects (bit 63 and bit 0 set).
pub(super) const IMMORTAL_REF_COUNTS: u64 = USE_SLOW_RC_BIT | PURE_SWIFT_DEALLOC_BIT;
/// Initial inline `ref_counts` for a newly allocated object (1 strong, 1 unowned).
pub(super) const INITIAL_REF_COUNTS: u64 = UNOWNED_ONE | PURE_SWIFT_DEALLOC_BIT;
/// Top bit of a side table's strong word: the object has begun deinitializing.
///
/// Kept in the same word as the count, so a weak load can never revive a dying object.
const SIDE_DEINITING: u32 = 1 << 31;

/// Side-table entry allocated when a `HeapObject` gains a weak reference or overflows inline counts.
#[repr(C, align(8))]
pub struct SideTableEntry {
    pub object: AtomicU64,
    strong: AtomicU32,
    pub unowned: AtomicU32,
    pub weak: AtomicU32,
}

impl SideTableEntry {
    /// Adds `count` strong references.
    pub(super) fn retain_strong(&self, count: u32) {
        self.strong.fetch_add(count, Ordering::Relaxed);
    }

    /// Adds one strong reference unless the object is already deinitializing.
    pub(super) fn try_retain_strong(&self) -> bool {
        self.strong
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current & SIDE_DEINITING == 0).then(|| current + 1)
            })
            .is_ok()
    }

    /// Drops `count` strong references; true when the caller must now deinitialize the object.
    pub(super) fn release_strong(&self, count: u32) -> bool {
        let previous = self
            .strong
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                let extra = current & !SIDE_DEINITING;
                if extra >= count {
                    Some(current - count)
                } else {
                    Some(SIDE_DEINITING)
                }
            })
            .unwrap_or(SIDE_DEINITING);
        previous & SIDE_DEINITING == 0 && previous < count
    }

    /// Reports whether the object has begun deinitializing.
    pub(super) fn is_deiniting(&self) -> bool {
        self.strong.load(Ordering::Acquire) & SIDE_DEINITING != 0
    }

    /// Marks the object as deinitializing.
    pub(super) fn begin_deiniting(&self) {
        self.strong.fetch_or(SIDE_DEINITING, Ordering::AcqRel);
    }

    /// Strong references beyond the first.
    pub(super) fn strong_extra(&self) -> u32 {
        self.strong.load(Ordering::Acquire) & !SIDE_DEINITING
    }
}

/// Decodes a `SideTableEntry` pointer from a `ref_counts` word whose side-table bits are set.
#[inline]
pub(super) fn side_table_from_bits(bits: u64) -> *mut SideTableEntry {
    let raw = ((bits & !SIDE_TABLE_FLAGS) << SIDE_TABLE_POINTER_SHIFT) as usize;
    raw as *mut SideTableEntry
}

/// Reports whether `bits` marks an immortal object (bit 63 set, bit 62 clear).
#[inline]
pub(super) fn is_immortal_bits(bits: u64) -> bool {
    bits & USE_SLOW_RC_BIT != 0 && bits & SIDE_TABLE_MARK_BIT == 0
}

/// Reports whether `bits` encodes a side-table pointer (bits 62 and 63 both set).
#[inline]
pub(super) fn has_side_table_bits(bits: u64) -> bool {
    bits & SIDE_TABLE_FLAGS == SIDE_TABLE_FLAGS
}

/// Ensures `object` has a `SideTableEntry`, allocating and CAS-installing one if still inline.
pub(super) fn ensure_side_table(object: *mut HeapObject) -> Option<*mut SideTableEntry> {
    if object.is_null() {
        return None;
    }
    let header = unsafe { &*object };
    loop {
        let bits = header.ref_counts.load(Ordering::Acquire);
        if is_immortal_bits(bits) {
            return None;
        }
        if has_side_table_bits(bits) {
            return Some(side_table_from_bits(bits));
        }
        let mut strong = ((bits & STRONG_EXTRA_MASK) >> STRONG_EXTRA_SHIFT) as u32;
        if bits & IS_DEINITING_BIT != 0 {
            strong |= SIDE_DEINITING;
        }
        // From the game heap: its addresses carry no Android pointer tag.
        let entry =
            guest_allocate(std::mem::size_of::<SideTableEntry>(), MINIMUM_ALIGNMENT_MASK) as *mut SideTableEntry;
        if entry.is_null() {
            return None;
        }
        unsafe {
            std::ptr::write(
                entry,
                SideTableEntry {
                    object: AtomicU64::new(object as usize as u64),
                    strong: AtomicU32::new(strong),
                    unowned: AtomicU32::new(((bits & UNOWNED_MASK) >> UNOWNED_SHIFT) as u32),
                    weak: AtomicU32::new(1),
                },
            );
        }
        let encoded = ((entry as usize as u64) >> SIDE_TABLE_POINTER_SHIFT) | SIDE_TABLE_FLAGS;
        match header
            .ref_counts
            .compare_exchange(bits, encoded, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => return Some(entry),
            Err(_) => guest_deallocate(entry as *mut u8),
        }
    }
}

/// Decrements a side-table entry's weak count and frees the entry once it reaches zero.
pub(super) fn release_side_table_weak(entry: *mut SideTableEntry) {
    if entry.is_null() {
        return;
    }
    let previous = unsafe { (*entry).weak.fetch_sub(1, Ordering::AcqRel) };
    if previous == 1 {
        guest_deallocate(entry as *mut u8);
    }
}
