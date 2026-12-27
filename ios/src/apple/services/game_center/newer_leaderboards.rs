//! The score calls of iOS 14 and later, answering as an iPhone nobody is signed in on.
//!
//! These calls replaced the older ones of `super::player`; games made for newer iPhones wait for their
//! answers just the same, so every one gives back an error soon instead of staying silent.
//!
//! Used by `super::register`. Uses the answer helpers of `super`, the class builders and properties of
//! `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the leaderboard calls, and the values of `GKLeaderboardScore`.

use super::{answer_later, not_signed_in_error, nothing_then_error};
use crate::apple::core_data::string::Range;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Adds the newer calls to the classes `super::player` made, and the classes that came with them.
pub(super) fn register() {
    let leaderboard = runtime::class_named("GKLeaderboard");
    class_methods(
        leaderboard,
        &[
            ("loadLeaderboardsWithIDs:completionHandler:", load_named as usize),
            (
                "submitScore:context:player:leaderboardIDs:completionHandler:",
                submit_to_many as usize,
            ),
        ],
    );
    methods(
        leaderboard,
        &[
            ("submitScore:context:player:completionHandler:", submit as usize),
            (
                "loadEntriesForPlayerScope:timeScope:range:completionHandler:",
                load_entries as usize,
            ),
            (
                "loadEntriesForPlayers:timeScope:completionHandler:",
                load_entries_of_players as usize,
            ),
            (
                "loadPreviousOccurrenceWithCompletionHandler:",
                nothing_then_error as usize,
            ),
            ("loadImageWithCompletionHandler:", nothing_then_error as usize),
            ("baseLeaderboardID", identifier as usize),
            ("startDate", stubs::return_nil as usize),
            ("nextStartDate", stubs::return_nil as usize),
        ],
    );
    methods(
        runtime::class_named("GKAchievement"),
        &[(
            "selectChallengeablePlayers:withCompletionHandler:",
            load_for_players as usize,
        )],
    );
    class_methods(
        runtime::class_named("GKScore"),
        &[(
            "reportLeaderboardScores:withEligibleChallenges:withCompletionHandler:",
            super::class_two_lists_error_only as usize,
        )],
    );
    // Nobody is ever given an entry offline, but games name the class and its fields.
    let entry = define_class("GKLeaderboardEntry", "NSObject", 8);
    methods(
        entry,
        &[
            ("player", player as usize),
            ("rank", entry_rank as usize),
            ("score", entry_score as usize),
            ("formattedScore", entry_formatted_score as usize),
            ("context", context as usize),
            ("date", entry_date as usize),
        ],
    );
    let score = define_class("GKLeaderboardScore", "NSObject", 8);
    methods(
        score,
        &[
            ("player", player as usize),
            ("setPlayer:", set_player as usize),
            ("value", value as usize),
            ("setValue:", set_value as usize),
            ("context", context as usize),
            ("setContext:", set_context as usize),
            ("leaderboardID", leaderboard_name as usize),
            ("setLeaderboardID:", set_leaderboard_name as usize),
        ],
    );
}

extern "C" fn identifier(this: Id, _: Sel) -> Id {
    runtime::send(this, "identifier", &[])
}

extern "C" fn load_named(_: Class, _: Sel, _names: Id, handler: usize) {
    answer_later(handler, [0, not_signed_in_error()]);
}

extern "C" fn load_for_players(_this: Id, _: Sel, _players: Id, handler: usize) {
    answer_later(handler, [0, not_signed_in_error()]);
}

extern "C" fn submit_to_many(
    _: Class,
    _: Sel,
    _score: isize,
    _context: usize,
    _player: Id,
    _names: Id,
    handler: usize,
) {
    answer_later(handler, [not_signed_in_error()]);
}

extern "C" fn submit(_this: Id, _: Sel, _score: isize, _context: usize, _player: Id, handler: usize) {
    answer_later(handler, [not_signed_in_error()]);
}

/// Tells the player's own entry, everybody's, how many there are, and what went wrong.
extern "C" fn load_entries(_this: Id, _: Sel, _players: isize, _time: isize, _range: Range, handler: usize) {
    answer_later(handler, [0, 0, 0, not_signed_in_error()]);
}

extern "C" fn load_entries_of_players(_this: Id, _: Sel, _players: Id, _time: isize, handler: usize) {
    answer_later(handler, [0, 0, not_signed_in_error()]);
}

define_property!(player, set_player, "player", id, 0);
define_property!(value, set_value, "value", isize, 0);
define_property!(context, set_context, "context", isize, 0);
define_property!(leaderboard_name, set_leaderboard_name, "leaderboardID", copy, 0);
define_property!(entry_rank, _set_entry_rank, "rank", isize, 0);
define_property!(entry_score, _set_entry_score, "score", isize, 0);
define_property!(
    entry_formatted_score,
    _set_entry_formatted_score,
    "formattedScore",
    copy,
    0
);
define_property!(entry_date, _set_entry_date, "date", copy, 0);
