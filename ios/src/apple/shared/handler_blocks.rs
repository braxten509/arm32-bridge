//! Copied Objective-C handler blocks held by framework objects, keyed by `(owner, key)`.
//!
//! Used by `crate::apple::services::{game_controller, haptics}` for block properties that host
//! code calls later. Uses `crate::apple_system::mach` for `_Block_copy` and `_Block_release`,
//! and never runs game code while its table is locked.
//!
//! Main parts, in order: the block table, `set`, `get`, `copy_for_call`, `take`, and `release`.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

type Table = Option<HashMap<(Id, &'static str), usize>>;

static BLOCKS: Mutex<Table> = Mutex::new(None);

/// Stores a copy of `block` for `(owner, key)`, or clears it when `block` is `0`.
///
/// The block it replaces is released after the table is unlocked.
pub fn set(owner: Id, key: &'static str, block: usize) {
    let copied = block_copy(block as *mut BlockHeader) as usize;
    let previous = {
        let mut table = table();
        let map = table.get_or_insert_with(HashMap::new);
        if copied == 0 {
            map.remove(&(owner, key))
        } else {
            map.insert((owner, key), copied)
        }
    };
    release(previous.unwrap_or(0));
}

/// Returns the stored block pointer for `(owner, key)`, or `0` if unset (for property getters).
pub fn get(owner: Id, key: &'static str) -> usize {
    table()
        .as_ref()
        .and_then(|map| map.get(&(owner, key)).copied())
        .unwrap_or(0)
}

/// Returns a new reference to the stored block (`0` if unset) to call and then `release`.
///
/// The reference is taken under the table lock, so a `set` on another thread cannot free the
/// block first. Every stored block is already a heap or global block, so this runs no game code.
pub fn copy_for_call(owner: Id, key: &'static str) -> usize {
    let table = table();
    let stored = table
        .as_ref()
        .and_then(|map| map.get(&(owner, key)).copied())
        .unwrap_or(0);
    block_copy(stored as *mut BlockHeader) as usize
}

/// Removes the stored block and hands its reference to the caller, for one-shot handlers.
pub fn take(owner: Id, key: &'static str) -> usize {
    table().as_mut().and_then(|map| map.remove(&(owner, key))).unwrap_or(0)
}

/// Gives up a reference returned by `copy_for_call` or `take`.
pub fn release(block: usize) {
    block_release(block as *mut BlockHeader);
}

fn table() -> MutexGuard<'static, Table> {
    BLOCKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
