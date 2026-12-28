//! What an iPhone settles before a Game Kit call returns, signed in or not.
//!
//! It raises for a score that can't be sent, and answers at once a save without data and friends asked for
//! without the app saying why.
//!
//! Used by `super::register`, and by `super::local`, which answers the same calls when signed in. Uses
//! `super`'s answer helpers, `core_data`, `shared::{object, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the checks, the answer at once, and the signed-out calls.

use super::{answer_later, not_signed_in_error};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const INVALID_ARGUMENT: &str = "GKInvalidArgumentException";
/// `GKErrorFriendListDescriptionMissing`.
const DESCRIPTION_MISSING: isize = 100;
/// The `Info.plist` entry in which an app says why it wants the player's friends.
const FRIENDS_DESCRIPTION: &str = "NSGKFriendListUsageDescription";

pub(super) fn register() {
    let score = runtime::class_named("GKScore");
    class_methods(
        score,
        &[
            ("reportScores:withCompletionHandler:", report_scores as usize),
            (
                "reportScores:withEligibleChallenges:withCompletionHandler:",
                report_with_challenges as usize,
            ),
        ],
    );
    methods(score, &[("reportScoreWithCompletionHandler:", report_one as usize)]);
    methods(
        runtime::class_named("GKLocalPlayer"),
        &[
            ("saveGameData:withName:completionHandler:", save_game as usize),
            ("loadFriends:", load_friends as usize),
        ],
    );
}

/// Raises, as an iPhone does, for the first score without a board or without a value, and says so.
pub(super) fn refuses(scores: &[Id]) -> bool {
    let reason = scores.iter().find_map(|&score| {
        let board = runtime::send(score, "leaderboardIdentifier", &[]);
        if board == 0 || string::get(board).is_empty() {
            Some("A GKScore must specify a leaderboard.")
        } else if property_get(score, "value").is_none() {
            Some("A GKScore must contain an initialized value.")
        } else {
            None
        }
    });
    if let Some(reason) = reason {
        collections::raise_named(INVALID_ARGUMENT, reason.into());
    }
    reason.is_some()
}

/// Whether there is nothing to save.
pub(super) fn holds_nothing(data: Id) -> bool {
    data == 0 || runtime::send(data, "length", &[]) == 0
}

/// The error of an app that asks for friends without saying why, if this one is such.
pub(super) fn description_missing() -> Option<Id> {
    let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let key = string::hand_out(FRIENDS_DESCRIPTION);
    let said = runtime::send(bundle, "objectForInfoDictionaryKey:", &[key]);
    (said == 0).then(|| {
        extras::error_autoreleased(
            "GKErrorDomain",
            DESCRIPTION_MISSING,
            "The app's Info.plist does not say why it wants the list of friends.",
        )
    })
}

/// Calls a block of two objects before the call that was handed it returns.
pub(super) fn answer_now(handler: usize, first: Id, second: Id) {
    if handler == 0 {
        return;
    }
    let header = handler as *const BlockHeader;
    // SAFETY: a block's function takes the block first, then what it declares.
    let invoke: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(handler, first, second);
}

fn refuse_reports(scores: Id, handler: usize) {
    let scores = if scores == 0 {
        Vec::new()
    } else {
        collections::array_items(scores)
    };
    if !refuses(&scores) {
        answer_later(handler, [super::offline_error(), 0, 0]);
    }
}

extern "C" fn report_scores(_: Class, _: Sel, scores: Id, handler: usize) {
    refuse_reports(scores, handler);
}

extern "C" fn report_with_challenges(_: Class, _: Sel, scores: Id, _challenges: Id, handler: usize) {
    refuse_reports(scores, handler);
}

extern "C" fn report_one(this: Id, _: Sel, handler: usize) {
    if !refuses(&[this]) {
        answer_later(handler, [super::offline_error(), 0, 0]);
    }
}

extern "C" fn save_game(_: Id, _: Sel, data: Id, _name: Id, handler: usize) {
    if holds_nothing(data) {
        let error = extras::error_autoreleased(
            "GKErrorDomain",
            super::local::INVALID_PARAMETER,
            "The requested operation could not be completed because of an invalid parameter.",
        );
        answer_now(handler, 0, error);
    } else {
        answer_later(handler, [0, not_signed_in_error()]);
    }
}

extern "C" fn load_friends(_: Id, _: Sel, handler: usize) {
    match description_missing() {
        Some(error) => answer_now(handler, 0, error),
        None => answer_later(handler, [0, not_signed_in_error()]),
    }
}
