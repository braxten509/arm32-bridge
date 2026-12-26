//! Metal's "scheduled", "completed" and "presented" blocks, called in order on one thread of their own.
//!
//! On an iPhone they all come on one serial queue, never on the thread that commits, and
//! `waitUntilCompleted` returns only once those of its command buffer have run. A game may hold any
//! of its own threads until they come.
//!
//! Used by `super::{commands, metal_layer}`. Uses `crate::apple::shared::done_blocks`, `counted` and
//! `crate::apple_system::mach` (queues and blocks).
//!
//! Main parts, in order: `call_later`, `wait`, and the queue.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_release, dispatch_queue_create, BlockHeader};

type Waiting = Option<HashMap<Id, usize>>;

/// How many calls each command buffer or drawable still has coming.
static WAITING: Mutex<Waiting> = Mutex::new(None);
static CALLED: Condvar = Condvar::new();

thread_local! {
    static CALLING: Cell<bool> = const { Cell::new(false) };
}

/// Calls the copied `blocks` with `owner`, after all earlier ones, and then lets go of `objects`.
pub(super) fn call_later(owner: Id, blocks: Vec<usize>, objects: Vec<Id>) {
    if blocks.is_empty() {
        objects.into_iter().for_each(counted::release);
        return;
    }
    counted::retain(owner);
    *waiting().get_or_insert_with(HashMap::new).entry(owner).or_insert(0) += 1;
    done_blocks::run(queue(), move || {
        CALLING.set(true);
        for block in blocks {
            let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
            let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute(invoke) };
            invoke(block, owner);
            block_release(block as *mut BlockHeader);
        }
        CALLING.set(false);
        objects.into_iter().for_each(counted::release);
        called(owner);
        counted::release(owner);
    });
}

/// Returns once every block of `owner` has run. Such a block itself never waits: it would hang.
pub(super) fn wait(owner: Id) {
    if CALLING.get() {
        return;
    }
    let mut waiting = waiting();
    while waiting.as_ref().is_some_and(|all| all.contains_key(&owner)) {
        waiting = CALLED.wait(waiting).unwrap_or_else(PoisonError::into_inner);
    }
}

fn called(owner: Id) {
    let mut waiting = waiting();
    let Some(all) = waiting.as_mut() else { return };
    if let Some(left) = all.get_mut(&owner) {
        *left -= 1;
        if *left == 0 {
            all.remove(&owner);
        }
    }
    drop(waiting);
    CALLED.notify_all();
}

fn waiting() -> MutexGuard<'static, Waiting> {
    WAITING.lock().unwrap_or_else(PoisonError::into_inner)
}

fn queue() -> usize {
    static QUEUE: OnceLock<usize> = OnceLock::new();
    *QUEUE.get_or_init(|| dispatch_queue_create(c"com.Metal.CompletionQueueDispatch".as_ptr() as usize, 0))
}
