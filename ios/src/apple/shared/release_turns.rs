//! Lets go of what an ending object held one after another, not one inside another.
//!
//! A list that alone holds a list that alone holds a list, and so on, would otherwise end them all
//! inside each other until the thread's stack runs out. Used by `super::counted`, for `release` and
//! for the clean-up of an ending object. The order stays that of the calls inside each other: what
//! the first thing held ends before the second thing is let go of.
//!
//! Main parts, in order: what a thread notes and has waiting, `note`, and `in_turn`.

use std::cell::{Cell, RefCell};

use crate::apple_objects::runtime::Id;

thread_local! {
    /// The releases the clean-up running on this thread has made so far; none while none runs.
    static NOTED: RefCell<Option<Vec<Id>>> = const { RefCell::new(None) };
    /// Releases waiting their turn, the next one last.
    static WAITING: RefCell<Vec<Id>> = const { RefCell::new(Vec::new()) };
    /// Whether a call further out on this thread is working through `WAITING`.
    static TAKING_TURNS: Cell<bool> = const { Cell::new(false) };
}

/// Puts a release off while a clean-up runs on this thread. False: make it now.
pub(super) fn note(object: Id) -> bool {
    NOTED
        .try_with(|noted| noted.borrow_mut().as_mut().map(|list| list.push(object)).is_some())
        .unwrap_or(false)
}

/// What was noted around one clean-up; lines it up to wait when the clean-up is over.
struct Noting {
    outer: Option<Vec<Id>>,
}

impl Drop for Noting {
    fn drop(&mut self) {
        if let Ok(Some(made)) = NOTED.try_with(|noted| noted.replace(self.outer.take())) {
            let _ = WAITING.try_with(|waiting| waiting.borrow_mut().extend(made.into_iter().rev()));
        }
    }
}

/// Held by the call that works through the waiting releases.
struct Turns;

impl Drop for Turns {
    fn drop(&mut self) {
        let _ = TAKING_TURNS.try_with(|taking| taking.set(false));
    }
}

/// Runs a clean-up, then makes the releases it asked for with `release`, in the order it asked.
pub(super) fn in_turn(clean_up: impl FnOnce(), release: fn(Id)) {
    let Ok(outer) = NOTED.try_with(|noted| noted.replace(Some(Vec::new()))) else {
        // The thread is going away and keeps nothing any more.
        return clean_up();
    };
    let noting = Noting { outer };
    clean_up();
    drop(noting);
    if TAKING_TURNS.try_with(|taking| taking.replace(true)).unwrap_or(true) {
        return;
    }
    let _turns = Turns;
    while let Some(object) = WAITING.try_with(|waiting| waiting.borrow_mut().pop()).ok().flatten() {
        release(object);
    }
}
