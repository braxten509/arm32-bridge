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

/// What entries that count as the same have in common. Only objects have a hash.
pub(super) fn mark_of(options: usize, item: Id) -> u32 {
    if options & PERSONALITY_MASK == PERSONALITY_OBJECT {
        entry_hash(item)
    } else {
        0
    }
}

/// Whether only the very same pointer counts as the same entry.
pub(super) fn goes_by_pointer(options: usize) -> bool {
    !matches!(options & PERSONALITY_MASK, PERSONALITY_OBJECT | PERSONALITY_TEXT)
}
