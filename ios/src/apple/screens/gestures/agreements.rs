//! What two gesture recognizers say about each other: which may go on together, and which waits for the other.
//!
//! Used by sibling `dispatch` when a recognizer is about to begin, and by `methods` (`register`). Uses
//! `super::state`, `shared::object` and `apple_objects::runtime`.
//!
//! A game answers in two ways: with a recognizer's delegate, or with methods of its own recognizer class.
//!
//! Main parts, in order: the names of the questions, `register`, asking, and the three answers.

use super::state::{delegate_of, with};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const TOGETHER: &str = "gestureRecognizer:shouldRecognizeSimultaneouslyWithGestureRecognizer:";
const NEEDS_FAILURE: &str = "gestureRecognizer:shouldRequireFailureOfGestureRecognizer:";
const NEEDED_TO_FAIL: &str = "gestureRecognizer:shouldBeRequiredToFailByGestureRecognizer:";

pub(super) fn register(base: Class) {
    methods(
        base,
        &[
            ("canPreventGestureRecognizer:", yes as usize),
            ("canBePreventedByGestureRecognizer:", yes as usize),
            ("shouldRequireFailureOfGestureRecognizer:", no as usize),
            ("shouldBeRequiredToFailByGestureRecognizer:", no as usize),
        ],
    );
}

extern "C" fn yes(_: Id, _: Sel, _other: Id) -> bool {
    true
}

extern "C" fn no(_: Id, _: Sel, _other: Id) -> bool {
    false
}

/// What the delegate of `recognizer` says to a question about it and another one.
fn delegate_says(recognizer: Id, question: &str, other: Id) -> bool {
    let delegate = delegate_of(recognizer);
    delegate != 0
        && runtime::responds(delegate, question)
        && runtime::send(delegate, question, &[recognizer, other]) & 0xFF != 0
}

fn says(recognizer: Id, question: &str, other: Id) -> bool {
    runtime::send(recognizer, question, &[other]) & 0xFF != 0
}

/// Whether two recognizers may go on at once: a scroll view's own do, others where a delegate says so.
pub(super) fn simultaneous(first: Id, second: Id) -> bool {
    let scroll_of = |recognizer: Id| with(recognizer, |record| record.scroll).unwrap_or(0);
    let scroll = scroll_of(first);
    scroll != 0 && scroll == scroll_of(second)
        || delegate_says(first, TOGETHER, second)
        || delegate_says(second, TOGETHER, first)
}

/// Whether `other` has to stop once `winner` begins.
pub(super) fn gives_way(other: Id, winner: Id) -> bool {
    says(winner, "canPreventGestureRecognizer:", other) && says(other, "canBePreventedByGestureRecognizer:", winner)
}

/// Which of `rivals` have to fail before `recognizer` begins, by what is said about this pair just now.
pub(super) fn must_wait_for(recognizer: Id, rivals: &[Id]) -> Vec<Id> {
    let waits_for = |&other: &Id| {
        delegate_says(recognizer, NEEDS_FAILURE, other)
            || delegate_says(other, NEEDED_TO_FAIL, recognizer)
            || says(recognizer, "shouldRequireFailureOfGestureRecognizer:", other)
            || says(other, "shouldBeRequiredToFailByGestureRecognizer:", recognizer)
    };
    rivals.iter().copied().filter(waits_for).collect()
}
