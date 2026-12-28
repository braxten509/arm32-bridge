//! Metal's "scheduled", "completed" and "presented" blocks, called in order on one thread of their own.
//!
//! On an iPhone they all come on one serial queue, never on the thread that commits, and
//! `waitUntilCompleted` returns only once those of its command buffer have run. A game may hold any
//! of its own threads until they come.
//!
//! Scheduled blocks go to that queue at once. Completed and presented ones go to a second queue
//! first, which waits for the chip and then hands them on, so that a slow chip never keeps a
//! scheduled block waiting behind them.
//!
//! Used by `super::{commands, metal_layer}`. Uses `crate::apple::shared::done_blocks`, `counted` and
//! `crate::apple_system::mach` (queues and blocks).
//!
//! Main parts, in order: `When`, `call_later`, `wait` and `wait_scheduled`, and the queues.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

use super::backend::backend;
use super::events;
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_release, dispatch_queue_create, BlockHeader};

/// What a block is told about.
#[derive(Clone, Copy)]
pub(super) enum When {
    /// The work is on its way to the chip.
    Scheduled,
    /// The chip has reached this mark.
    Completed(u64),
}

/// By owner and whether the calls wait for the chip.
type Waiting = Option<HashMap<(Id, bool), usize>>;

/// How many calls each command buffer or drawable still has coming.
static WAITING: Mutex<Waiting> = Mutex::new(None);
static CALLED: Condvar = Condvar::new();

thread_local! {
    static CALLING: Cell<bool> = const { Cell::new(false) };
}

/// Calls the copied `blocks` with `owner`, after all earlier ones of their kind, and then lets go of
/// `objects`.
pub(super) fn call_later(owner: Id, blocks: Vec<usize>, objects: Vec<Id>, when: When) {
    if blocks.is_empty() {
        objects.into_iter().for_each(counted::release);
        return;
    }
    counted::retain(owner);
    let key = (owner, matches!(when, When::Completed(_)));
    *waiting().get_or_insert_with(HashMap::new).entry(key).or_insert(0) += 1;
    let call = move || call(key, blocks, objects);
    match when {
        When::Scheduled => done_blocks::run(queue(), call),
        When::Completed(mark) => done_blocks::run(chip_queue(), move || {
            backend().wait_mark(mark);
            done_blocks::run(queue(), call);
        }),
    }
}

/// Runs on the queue of the game's blocks.
fn call(key: (Id, bool), blocks: Vec<usize>, objects: Vec<Id>) {
    let owner = key.0;
    // The blocks see the values the chip's work raised.
    events::settle();
    CALLING.set(true);
    for block in blocks {
        let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute(invoke) };
        invoke(block, owner);
        block_release(block as *mut BlockHeader);
    }
    CALLING.set(false);
    objects.into_iter().for_each(counted::release);
    called(key);
    counted::release(owner);
}

/// Returns once every block of `owner` has run. Such a block itself never waits: it would hang.
pub(super) fn wait(owner: Id) {
    wait_while(|all| all.contains_key(&(owner, false)) || all.contains_key(&(owner, true)));
}

/// Returns once the scheduled blocks of `owner` have run.
pub(super) fn wait_scheduled(owner: Id) {
    wait_while(|all| all.contains_key(&(owner, false)));
}

fn wait_while(coming: impl Fn(&HashMap<(Id, bool), usize>) -> bool) {
    if CALLING.get() {
        return;
    }
    let mut waiting = waiting();
    while waiting.as_ref().is_some_and(&coming) {
        waiting = CALLED.wait(waiting).unwrap_or_else(PoisonError::into_inner);
    }
}

fn called(key: (Id, bool)) {
    let mut waiting = waiting();
    let Some(all) = waiting.as_mut() else { return };
    if let Some(left) = all.get_mut(&key) {
        *left -= 1;
        if *left == 0 {
            all.remove(&key);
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

/// Where completed blocks wait for the chip, in the order they were asked for.
fn chip_queue() -> usize {
    static QUEUE: OnceLock<usize> = OnceLock::new();
    *QUEUE.get_or_init(|| dispatch_queue_create(c"com.apple.Metal.CompletionWaits".as_ptr() as usize, 0))
}
