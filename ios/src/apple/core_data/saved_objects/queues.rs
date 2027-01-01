//! Running a context's work on the queue it belongs to.
//!
//! Used by `super::{containers, contexts}`. Uses `apple_system::mach` for blocks, the symbol table for the queue
//! functions, and `super::state`.
//!
//! Main parts, in order: `new_queue`, `later`, `now` (and wait), and which context's work is running.

use std::cell::RefCell;

use super::state::state;
use crate::apple::core_data::run_loop;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach;
use crate::apple_system::threads::lasting::Lasting;
use crate::loader::symbols;

/// The contexts whose work each thread is doing, the innermost last.
static WORKING: Lasting<RefCell<Vec<Id>>> = Lasting::new();

type Work = Box<dyn FnOnce() + Send>;

fn address(name: &str) -> usize {
    symbols::with(|table| table.get(name).map_or(0, |(address, _)| address))
}

/// A queue of its own, which does one thing after the other.
pub(super) fn new_queue() -> usize {
    let make = address("_dispatch_queue_create");
    if make == 0 {
        return 0;
    }
    // SAFETY: `dispatch_queue_create` takes a name and attributes, both of which may be nothing.
    let make: extern "C" fn(usize, usize) -> usize = unsafe { std::mem::transmute(make) };
    make(0, 0)
}

/// The queue of a context; the main one if it has none of its own.
fn queue_of(context: Id) -> usize {
    match state().context(context).queue {
        0 => address("_dispatch_main_q"),
        queue => queue,
    }
}

fn as_context(context: Id, work: Work) -> Work {
    Box::new(move || {
        WORKING.with(|list| list.borrow_mut().push(context));
        let _working = Working;
        work();
    })
}

/// Work that is under way; it ends when this goes, also when an exception ends it.
struct Working;

impl Drop for Working {
    fn drop(&mut self) {
        WORKING.with(|list| list.borrow_mut().pop());
    }
}

/// Does `work` for a context as soon as its queue gets to it.
pub(super) fn later(context: Id, work: Work) {
    let queue = queue_of(context);
    mach::send_copied(queue, mach::closure_block(as_context(context, work)));
}

/// Does `work` for a context and waits until it is done.
pub(super) fn now(context: Id, work: Work) {
    let is_here = WORKING.with(|list| list.borrow().contains(&context));
    let own_queue = state().context(context).queue != 0;
    let wait = address("_dispatch_sync");
    if is_here || (!own_queue && run_loop::is_main_thread()) || wait == 0 {
        return as_context(context, work)();
    }
    // SAFETY: `dispatch_sync` takes a queue and a block.
    let wait: extern "C" fn(usize, usize) = unsafe { std::mem::transmute(wait) };
    let block = mach::closure_block(as_context(context, work));
    wait(queue_of(context), block);
    mach::block_release(block as *mut mach::BlockHeader);
}

/// The context whose block this thread is running; 0 for none.
pub(super) fn working_on() -> Id {
    WORKING.with(|list| list.borrow().last().copied().unwrap_or(0))
}

/// Runs a game's block that takes nothing.
pub(super) fn run_block(block: usize) {
    // SAFETY: the game gave a block without arguments.
    unsafe { mach::call_block(block) };
}
