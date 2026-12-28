//! Matches with others, which this phone's Game Center can't make: every request ends.
//!
//! Used by `super::start`. Uses `super::super::answer_later` and `shared::object`. The matchmaker
//! screens are closed as cancelled by `super::super::screens`.
//!
//! Finding players ends with a communication error, as with no network; matches and their counts are
//! none.
//!
//! Main parts, in order: `install`, the errors, and the empty answers.

use super::{failure, list};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::super::answer_later;

pub(super) fn install() {
    methods(
        runtime::class_named("GKMatchmaker"),
        &[
            ("findMatchForRequest:withCompletionHandler:", none_after as usize),
            (
                "findPlayersForHostedMatchRequest:withCompletionHandler:",
                none_after as usize,
            ),
            (
                "findPlayersForHostedRequest:withCompletionHandler:",
                none_after as usize,
            ),
            ("matchForInvite:completionHandler:", none_after as usize),
            (
                "addPlayersToMatch:matchRequest:completionHandler:",
                error_after_two as usize,
            ),
            ("queryActivityWithCompletionHandler:", none as usize),
            ("queryPlayerGroupActivity:withCompletionHandler:", none_after as usize),
        ],
    );
    let turns = runtime::class_named("GKTurnBasedMatch");
    class_methods(
        turns,
        &[
            ("loadMatchesWithCompletionHandler:", no_matches as usize),
            ("findMatchForRequest:withCompletionHandler:", class_none_after as usize),
            ("loadMatchWithID:withCompletionHandler:", class_none_after as usize),
        ],
    );
}

fn unreachable_error() -> Id {
    failure(super::COMMUNICATIONS_FAILURE)
}

fn answer_nothing(handler: usize) {
    match super::too_early() {
        Some(error) => answer_later(handler, [0, error]),
        None => answer_later(handler, [0, unreachable_error()]),
    }
}

extern "C" fn none(_: Id, _: Sel, handler: usize) {
    answer_nothing(handler);
}

extern "C" fn none_after(_: Id, _: Sel, _first: Id, handler: usize) {
    answer_nothing(handler);
}

extern "C" fn class_none_after(_: Class, _: Sel, _first: Id, handler: usize) {
    answer_nothing(handler);
}

extern "C" fn error_after_two(_: Id, _: Sel, _first: Id, _second: Id, handler: usize) {
    answer_later(handler, [super::too_early().unwrap_or_else(unreachable_error)]);
}

extern "C" fn no_matches(_: Class, _: Sel, handler: usize) {
    match super::too_early() {
        Some(error) => answer_later(handler, [0, error]),
        None => answer_later(handler, [list(&[]), 0]),
    }
}
