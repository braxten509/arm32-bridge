//! Cross-thread `CATransaction` commit-hook registry for deferred layer presentation.
//!
//! Used by `super::small_classes` and `crate::apple::graphics::metal::layer_frames` so a
//! `presentsWithTransaction` drawable records the submitting thread's open transaction token
//! and publishes its frame when that transaction commits, even if GPU execution ran on another thread.
//!
//! Uses only the Rust standard library.
//!
//! Main parts, in order: token allocator and open-transaction table, `open_transaction`,
//! `on_transaction_commit_id`, and `fire_transaction_hooks`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

type CommitAction = Box<dyn FnOnce() + Send>;

static NEXT_TRANSACTION_ID: AtomicU64 = AtomicU64::new(1);
static OPEN_TRANSACTIONS: OnceLock<Mutex<HashMap<u64, Vec<CommitAction>>>> = OnceLock::new();

fn open_transactions() -> &'static Mutex<HashMap<u64, Vec<CommitAction>>> {
    OPEN_TRANSACTIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Allocates and registers a new open-transaction token.
pub(super) fn register_open_transaction() -> u64 {
    let id = NEXT_TRANSACTION_ID.fetch_add(1, Ordering::Relaxed);
    open_transactions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id, Vec::new());
    id
}

/// Queues `action` on the open transaction identified by `id`, returning `true` if deferred.
///
/// If that transaction has already committed, `action` runs immediately and `false` is returned.
pub fn on_transaction_commit_id(id: u64, action: CommitAction) -> bool {
    let immediate = {
        let mut guard = open_transactions()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(list) = guard.get_mut(&id) {
            list.push(action);
            None
        } else {
            Some(action)
        }
    };
    if let Some(action) = immediate {
        action();
        false
    } else {
        true
    }
}

/// Runs and removes any deferred commit hooks queued for `id`.
pub(super) fn fire_transaction_hooks(id: u64) {
    if id == 0 {
        return;
    }
    let queued = open_transactions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&id);
    if let Some(actions) = queued {
        for action in actions {
            action();
        }
    }
}
