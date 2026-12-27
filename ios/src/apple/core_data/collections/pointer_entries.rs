//! How one entry of a pointer collection is held (strongly, weakly or not at all) and compared.
//!
//! Used by `super::{pointer_array, pointer_tables}`. Uses `super::{hash_order, keys_equal}`, `apple::shared::counted`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `NSPointerFunctions` option constants, `Entry` and `HeldItem`, and comparing by options.

use super::hash_order::entry_hash;
use super::keys_equal;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

pub(super) const OPTION_STRONG_MEMORY: usize = 0;
const OPTION_ZEROING_WEAK_MEMORY: usize = 1;
pub(super) const OPTION_WEAK_MEMORY: usize = 5;
/// How entries are compared (`NSPointerFunctionsOptions`, the byte above the memory kind).
const PERSONALITY_MASK: usize = 0xFF00;
const PERSONALITY_OBJECT: usize = 0;
/// The entries are C strings.
const PERSONALITY_TEXT: usize = 3 << 8;
const OPTION_COPY_IN: usize = 1 << 16;
const MEMORY_MASK: usize = 0xFF;

#[derive(Clone, Copy, PartialEq, Eq)]
enum StorageMode {
    Strong,
    Weak,
    Unretained,
}

/// Pinned heap slot so zeroing weak references stay registered at a stable address.
pub(super) struct Entry {
    pub(super) slot: Box<Id>,
    mode: StorageMode,
    /// The hash of an object others are compared with; 0 for anything else.
    pub(super) mark: u32,
}

impl Entry {
    pub(super) fn new(options: usize, item: Id) -> Self {
        let mode = mode_for(options);
        let mut slot = Box::new(0usize);
        match mode {
            StorageMode::Strong => {
                let stored = if options & OPTION_COPY_IN != 0 && item != 0 && runtime::responds(item, "copy") {
                    runtime::send(item, "copy", &[])
                } else {
                    if item != 0 {
                        counted::keep(item);
                    }
                    item
                };
                *slot = stored;
            }
            StorageMode::Weak => {
                counted::store_weak(slot.as_mut() as *mut Id, item);
            }
            StorageMode::Unretained => {
                *slot = item;
            }
        }
        Self { slot, mode, mark: 0 }
    }

    /// Tells this entry from every other one, wherever it is moved to.
    pub(super) fn place(&self) -> usize {
        &raw const *self.slot as usize
    }

    /// An entry that is looked for by its value.
    pub(super) fn key(options: usize, item: Id) -> Self {
        let mut entry = Self::new(options, item);
        entry.mark = mark_of(options, item);
        entry
    }

    pub(super) fn load(&self) -> Option<HeldItem> {
        match self.mode {
            StorageMode::Weak => {
                let value = counted::load_weak_retained(self.slot.as_ref() as *const Id);
                (value != 0).then_some(HeldItem { value, retained: true })
            }
            StorageMode::Strong => {
                let value = *self.slot;
                (value != 0).then_some(HeldItem { value, retained: false })
            }
            // Plain numbers and addresses, of which 0 is one.
            StorageMode::Unretained => Some(HeldItem {
                value: *self.slot,
                retained: false,
            }),
        }
    }

    /// The pointer held now: 0 for NULL or a weak object that has gone.
    pub(super) fn read(&self) -> Id {
        self.load().map_or(0, HeldItem::into_return)
    }

    pub(super) fn is_alive(&self) -> bool {
        self.load().is_some()
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        match self.mode {
            StorageMode::Weak => {
                counted::store_weak(self.slot.as_mut() as *mut Id, 0);
            }
            StorageMode::Strong => {
                let value = *self.slot;
                *self.slot = 0;
                if value != 0 {
                    counted::release(value);
                }
            }
            StorageMode::Unretained => {}
        }
    }
}

/// Temporary reference keeping a loaded weak object alive across equality checks or return.
pub(super) struct HeldItem {
    pub(super) value: Id,
    retained: bool,
}

impl HeldItem {
    pub(super) fn into_return(mut self) -> Id {
        let value = self.value;
        if self.retained {
            self.retained = false;
            counted::autorelease(value)
        } else {
            value
        }
    }
}

impl Drop for HeldItem {
    fn drop(&mut self) {
        if self.retained && self.value != 0 {
            counted::release(self.value);
        }
    }
}

fn mode_for(options: usize) -> StorageMode {
    match options & MEMORY_MASK {
        OPTION_STRONG_MEMORY => StorageMode::Strong,
        OPTION_WEAK_MEMORY | OPTION_ZEROING_WEAK_MEMORY => StorageMode::Weak,
        _ => StorageMode::Unretained,
    }
}

/// Whether the entries are objects, and not bare pointers or numbers.
pub(super) fn holds_objects(options: usize) -> bool {
    mode_for(options) != StorageMode::Unretained
}

/// Whether NULL can be an entry like any other, as the number 0.
pub(super) fn takes_nothing(options: usize) -> bool {
    goes_by_pointer(options) && mode_for(options) == StorageMode::Unretained
}

/// Whether two entries count as the same. Only objects are asked with `-isEqual:`: plain
/// addresses, numbers and object pointers are the same only when their values are.
pub(super) fn same_by_options(options: usize, left: Id, right: Id) -> bool {
    match options & PERSONALITY_MASK {
        PERSONALITY_OBJECT => keys_equal(left, right),
        PERSONALITY_TEXT => {
            left == right
                || left != 0
                    && right != 0
                    && unsafe { libc::strcmp(left as *const libc::c_char, right as *const libc::c_char) } == 0
        }
        _ => left == right,
    }
}

/// What entries that count as the same have in common.
pub(super) fn mark_of(options: usize, item: Id) -> u32 {
    match options & PERSONALITY_MASK {
        PERSONALITY_OBJECT => entry_hash(item),
        PERSONALITY_TEXT => {
            if item == 0 {
                return 0;
            }
            let bytes = unsafe { std::ffi::CStr::from_ptr(item as *const libc::c_char) }.to_bytes();
            let mut hash: u32 = 2_166_136_261;
            for &byte in bytes {
                hash ^= byte as u32;
                hash = hash.wrapping_mul(16_777_619);
            }
            hash
        }
        _ => ((item as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) as u32,
    }
}

/// Whether only the very same pointer counts as the same entry.
pub(super) fn goes_by_pointer(options: usize) -> bool {
    !matches!(options & PERSONALITY_MASK, PERSONALITY_OBJECT | PERSONALITY_TEXT)
}

const BUCKET_EMPTY: u32 = u32::MAX;
const BUCKET_THRESHOLD: usize = 8;
const BUCKET_SPREAD: u32 = 0x9E37_79B1;

/// Open-addressing hash bucket index backing `NSHashTable` and `NSMapTable`.
#[derive(Default)]
pub(super) struct BucketIndex {
    buckets: Vec<u32>,
    version: u64,
}

impl BucketIndex {
    pub(super) fn version(&self) -> u64 {
        self.version
    }

    pub(super) fn is_bucketed(&self) -> bool {
        !self.buckets.is_empty()
    }

    pub(super) fn home(&self, mark: u32) -> usize {
        mark.wrapping_mul(BUCKET_SPREAD) as usize >> (u32::BITS - self.buckets.len().trailing_zeros())
    }

    pub(super) fn after(&self, bucket: usize) -> usize {
        (bucket + 1) & self.buckets.len().wrapping_sub(1)
    }

    pub(super) fn slot(&self, bucket: usize) -> Option<usize> {
        let value = *self.buckets.get(bucket)?;
        (value != BUCKET_EMPTY).then_some(value as usize)
    }

    pub(super) fn bump(&mut self) {
        self.version = self.version.wrapping_add(1);
    }

    pub(super) fn clear(&mut self) {
        self.bump();
        self.buckets.clear();
    }

    pub(super) fn rebuild(&mut self, count: usize, mark_at: impl Fn(usize) -> u32) {
        self.bump();
        if count <= BUCKET_THRESHOLD {
            self.buckets.clear();
            return;
        }
        let capacity = (count * 2).next_power_of_two() * 2;
        self.buckets.clear();
        self.buckets.resize(capacity, BUCKET_EMPTY);
        for place in 0..count {
            self.insert_slot(place, mark_at(place));
        }
    }

    pub(super) fn on_push(&mut self, count_after: usize, new_mark: u32, mark_at: impl Fn(usize) -> u32) {
        self.bump();
        if self.buckets.is_empty() {
            if count_after > BUCKET_THRESHOLD {
                self.rebuild(count_after, mark_at);
            }
            return;
        }
        if count_after * 2 > self.buckets.len() {
            self.rebuild(count_after, mark_at);
        } else {
            self.insert_slot(count_after - 1, new_mark);
        }
    }

    pub(super) fn on_swap_remove(
        &mut self,
        place: usize,
        last_before: usize,
        removed_mark: u32,
        moved_mark: u32,
        mark_at: impl Fn(usize) -> u32,
    ) {
        self.bump();
        if self.buckets.is_empty() {
            return;
        }
        let mut free = self.find_bucket(place, removed_mark);
        self.buckets[free] = BUCKET_EMPTY;
        let mask = self.buckets.len() - 1;
        let mut next = self.after(free);
        while self.buckets[next] != BUCKET_EMPTY {
            let entry_place = self.buckets[next] as usize;
            let entry_mark = if entry_place == last_before {
                moved_mark
            } else {
                mark_at(entry_place)
            };
            let home = self.home(entry_mark);
            if (next.wrapping_sub(home) & mask) >= (next.wrapping_sub(free) & mask) {
                self.buckets[free] = std::mem::replace(&mut self.buckets[next], BUCKET_EMPTY);
                free = next;
            }
            next = self.after(next);
        }
        if place != last_before {
            let bucket = self.find_bucket(last_before, moved_mark);
            self.buckets[bucket] = place as u32;
        }
    }

    fn insert_slot(&mut self, place: usize, mark: u32) {
        let mut bucket = self.home(mark);
        while self.buckets[bucket] != BUCKET_EMPTY {
            bucket = self.after(bucket);
        }
        self.buckets[bucket] = place as u32;
    }

    fn find_bucket(&self, place: usize, mark: u32) -> usize {
        let mut bucket = self.home(mark);
        while self.buckets[bucket] != place as u32 {
            bucket = self.after(bucket);
        }
        bucket
    }
}
