//! Leaderboards and scores of the signed-in player, in the calls of iOS 4 to those of today.
//!
//! Used by `super::start`, and by `super::activities` (`submit`) when an activity ends. Uses
//! `super::{store, bundled, scores, entries}`, `shared::{object, properties}` and
//! `super::super::answer_later`.
//!
//! A score is kept at once, on this phone only. Every board takes scores, whether or not the game
//! describes it, and there is only this phone's player on it.
//!
//! Main parts, in order: `install`, `submit`, the scores a game sends, the boards it asks for, their
//! scores, the sets of boards, and the default board.

use super::bundled::{definitions, name_of, Board};
use super::entries::{self, entry_of, score_of, shown_now};
use super::{failure, items, list, made, store, text, too_early, words};
use crate::apple::core_data::string::Range;
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::super::{answer_later, answered_at_once};

pub(super) const IDENTIFIER: &str = "identifier";
/// For a board of an earlier round: when that round began.
pub(super) const ROUND: &str = "occurrence";
const TITLE: &str = "title";
/// The most entries Apple hands out at once.
const MOST_ENTRIES: usize = 100;

pub(super) fn install() {
    let board = runtime::class_named("GKLeaderboard");
    class_methods(
        board,
        &[
            ("loadLeaderboardsWithCompletionHandler:", load_all as usize),
            ("loadLeaderboardsWithIDs:completionHandler:", load_named as usize),
            ("loadCategoriesWithCompletionHandler:", load_categories as usize),
            (
                "setDefaultLeaderboard:withCompletionHandler:",
                set_default_class as usize,
            ),
            (
                "submitScore:context:player:leaderboardIDs:completionHandler:",
                submit_to_many as usize,
            ),
        ],
    );
    methods(
        board,
        &[
            (TITLE, title as usize),
            ("isLoading", crate::apple::shared::stubs::return_false as usize),
            ("localPlayerScore", local_score as usize),
            ("scores", all_scores as usize),
            ("maxRange", most_range as usize),
            ("loadScoresWithCompletionHandler:", load_scores as usize),
            ("submitScore:context:player:completionHandler:", submit_one as usize),
            (
                "loadEntriesForPlayerScope:timeScope:range:completionHandler:",
                load_entries as usize,
            ),
            (
                "loadEntriesForPlayers:timeScope:completionHandler:",
                load_entries_of as usize,
            ),
            ("loadPreviousOccurrenceWithCompletionHandler:", previous as usize),
            ("loadImageWithCompletionHandler:", load_image as usize),
            ("type", entries::kind as usize),
            ("startDate", entries::start_date as usize),
            ("nextStartDate", entries::next_start_date as usize),
            ("duration", entries::duration as usize),
        ],
    );
    install_scores();
    let set = runtime::class_named("GKLeaderboardSet");
    class_methods(
        set,
        &[("loadLeaderboardSetsWithCompletionHandler:", load_sets as usize)],
    );
    methods(
        set,
        &[
            (TITLE, title as usize),
            ("loadLeaderboardsWithCompletionHandler:", load_set as usize),
            ("loadLeaderboardsWithHandler:", load_set as usize),
            ("loadImageWithCompletionHandler:", load_image as usize),
        ],
    );
    methods(
        runtime::class_named("GKLocalPlayer"),
        &[
            (
                "loadDefaultLeaderboardIdentifierWithCompletionHandler:",
                load_default as usize,
            ),
            (
                "loadDefaultLeaderboardCategoryIDWithCompletionHandler:",
                load_default as usize,
            ),
            (
                "setDefaultLeaderboardIdentifier:completionHandler:",
                set_default as usize,
            ),
            (
                "setDefaultLeaderboardCategoryID:completionHandler:",
                set_default as usize,
            ),
        ],
    );
}

fn install_scores() {
    let score = runtime::class_named("GKScore");
    class_methods(
        score,
        &[
            ("reportScores:withCompletionHandler:", report_scores as usize),
            (
                "reportScores:withEligibleChallenges:withCompletionHandler:",
                report_with_challenges as usize,
            ),
            (
                "reportLeaderboardScores:withEligibleChallenges:withCompletionHandler:",
                report_newer as usize,
            ),
        ],
    );
    methods(
        score,
        &[
            ("reportScoreWithCompletionHandler:", report_one as usize),
            ("player", local_player as usize),
            ("playerID", player_id as usize),
        ],
    );
}

fn local_player_object() -> Id {
    runtime::send(runtime::class_named("GKLocalPlayer"), "localPlayer", &[])
}

extern "C" fn local_player(_: Id, _: Sel) -> Id {
    local_player_object()
}

extern "C" fn player_id(_: Id, _: Sel) -> Id {
    runtime::send(local_player_object(), "playerID", &[])
}

// ----- Scores sent -----

/// Keeps one score on each of the boards named, and gives the error to answer with: 0 for none.
pub(super) fn submit(boards: &[String], value: i64, context: u64, becomes_default: bool) -> Id {
    if let Some(error) = too_early() {
        return error;
    }
    if boards.is_empty() || boards.iter().any(String::is_empty) {
        return failure(super::INVALID_PARAMETER);
    }
    let score = store::Score {
        value,
        context,
        date: extras::now_since_2001(),
    };
    let written = store::change(|record| {
        for board in boards {
            record.submit(board, score);
        }
        if becomes_default {
            record.default_board = boards.first().cloned();
        }
    });
    written.map_or_else(|_| failure(super::COMMUNICATIONS_FAILURE), |()| 0)
}

/// Takes the game's `GKScore` or `GKLeaderboardScore` objects in.
fn report(scores: &[Id], named: &str) -> Id {
    let mut error = 0;
    for &score in scores {
        let board = words(runtime::send(score, named, &[]));
        // Only a score the game gave a value can be sent.
        if property_get(score, "value").is_none() {
            return failure(super::SCORE_NOT_SET);
        }
        let value = runtime::send(score, "value", &[]) as i64;
        let context = runtime::send(score, "context", &[]) as u64;
        let becomes_default = runtime::responds(score, "shouldSetDefaultLeaderboard")
            && runtime::send(score, "shouldSetDefaultLeaderboard", &[]) & 0xFF != 0;
        let failed = submit(&[board], value, context, becomes_default);
        if failed != 0 {
            error = failed;
        }
    }
    error
}

/// Takes `GKScore` objects in and answers, unless one of them makes the call raise.
fn report_older(scores: &[Id], handler: usize) {
    if !answered_at_once::refuses(scores) {
        answer_later(handler, [report(scores, "leaderboardIdentifier")]);
    }
}

extern "C" fn report_scores(_: Class, _: Sel, scores: Id, handler: usize) {
    report_older(&items(scores), handler);
}

extern "C" fn report_with_challenges(_: Class, _: Sel, scores: Id, _challenges: Id, handler: usize) {
    report_older(&items(scores), handler);
}

extern "C" fn report_newer(_: Class, _: Sel, scores: Id, _challenges: Id, handler: usize) {
    answer_later(handler, [report(&items(scores), "leaderboardID")]);
}

extern "C" fn report_one(this: Id, _: Sel, handler: usize) {
    report_older(&[this], handler);
}

fn submit_for(player: Id, boards: &[String], value: isize, context: usize, handler: usize) {
    let error = if player != 0 && player != local_player_object() {
        failure(super::INVALID_PLAYER)
    } else {
        submit(boards, value as i64, context as u64, false)
    };
    answer_later(handler, [error]);
}

extern "C" fn submit_to_many(_: Class, _: Sel, value: isize, context: usize, player: Id, names: Id, handler: usize) {
    let boards: Vec<String> = items(names).into_iter().map(words).collect();
    submit_for(player, &boards, value, context, handler);
}

extern "C" fn submit_one(this: Id, _: Sel, value: isize, context: usize, player: Id, handler: usize) {
    let board = words(runtime::send(this, IDENTIFIER, &[]));
    submit_for(player, &[board], value, context, handler);
}

// ----- Boards asked for -----

/// What the game brings and what it has sent scores to.
pub(super) fn all_identifiers() -> Vec<String> {
    let mut all: Vec<String> = definitions()
        .boards
        .iter()
        .map(|known| known.identifier.clone())
        .collect();
    let used: Vec<String> = store::look(|record| record.boards.iter().map(|(name, _)| name.clone()).collect());
    for name in used {
        if !all.contains(&name) {
            all.push(name);
        }
    }
    all
}

pub(super) fn described(identifier: &str) -> Option<&'static Board> {
    definitions().board(identifier)
}

pub(super) fn title_of(identifier: &str) -> String {
    described(identifier).map_or_else(|| name_of(identifier), |known| known.title.clone())
}

fn board_named(identifier: &str) -> Id {
    let board = made("GKLeaderboard");
    property_set_object(board, IDENTIFIER, text(identifier));
    property_set_object(board, TITLE, text(&title_of(identifier)));
    board
}

fn boards_named(identifiers: &[String]) -> Id {
    let boards: Vec<Id> = identifiers.iter().map(|identifier| board_named(identifier)).collect();
    list(&boards)
}

fn answer_boards(identifiers: impl FnOnce() -> Vec<String>, handler: usize) {
    match too_early() {
        Some(error) => answer_later(handler, [0, error]),
        None => answer_later(handler, [boards_named(&identifiers()), 0]),
    }
}

extern "C" fn load_all(_: Class, _: Sel, handler: usize) {
    answer_boards(all_identifiers, handler);
}

extern "C" fn load_named(_: Class, _: Sel, names: Id, handler: usize) {
    let asked: Vec<String> = items(names).into_iter().map(words).collect();
    answer_boards(|| if names == 0 { all_identifiers() } else { asked }, handler);
}

extern "C" fn load_categories(_: Class, _: Sel, handler: usize) {
    if let Some(error) = too_early() {
        return answer_later(handler, [0, 0, error]);
    }
    let all = all_identifiers();
    let names: Vec<Id> = all.iter().map(|identifier| text(identifier)).collect();
    let titles: Vec<Id> = all.iter().map(|identifier| text(&title_of(identifier))).collect();
    answer_later(handler, [list(&names), list(&titles), 0]);
}

extern "C" fn title(this: Id, _: Sel) -> Id {
    property_get(this, TITLE).unwrap_or(0) as Id
}

// ----- Their scores -----

extern "C" fn local_score(this: Id, _: Sel) -> Id {
    property_get(this, "localPlayerScore").unwrap_or(0) as Id
}

extern "C" fn all_scores(this: Id, _: Sel) -> Id {
    property_get(this, "scores").unwrap_or(0) as Id
}

extern "C" fn most_range(this: Id, _: Sel) -> usize {
    property_get(this, "maxRange").unwrap_or(0) as usize
}

extern "C" fn load_scores(this: Id, _: Sel, handler: usize) {
    if let Some(error) = too_early() {
        return answer_later(handler, [0, error]);
    }
    let identifier = words(runtime::send(this, IDENTIFIER, &[]));
    let scope = runtime::send(this, "timeScope", &[]) as isize;
    // A board made for some players shows only those.
    let asked = property_get(this, "playerIdentifiers").unwrap_or(0) as Id;
    let local = words(runtime::send(local_player_object(), "playerID", &[]));
    let among = asked == 0 || items(asked).into_iter().any(|one| words(one) == local);
    let found = shown_now(this, &identifier, scope).filter(|_| among);
    let first = property_get(this, "rangeLocation").unwrap_or(1) <= 1;
    let own = found.map_or(0, |score| score_of(&identifier, score));
    let shown = if own != 0 && first { list(&[own]) } else { 0 };
    property_set_object(this, TITLE, text(&title_of(&identifier)));
    property_set_object(this, "localPlayerScore", own);
    property_set_object(this, "scores", shown);
    property_set(this, "maxRange", u64::from(own != 0));
    answer_later(handler, [shown, 0]);
}

/// Tells the player's own entry, those in the range, how many there are, and what went wrong.
extern "C" fn load_entries(this: Id, _: Sel, _players: isize, scope: isize, range: Range, handler: usize) {
    let wrong_range = range.location == 0 || range.length == 0 || range.length > MOST_ENTRIES;
    let error = too_early().or_else(|| wrong_range.then(|| failure(super::INVALID_PARAMETER)));
    if let Some(error) = error {
        return answer_later(handler, [0, 0, 0, error]);
    }
    let identifier = words(runtime::send(this, IDENTIFIER, &[]));
    let own = shown_now(this, &identifier, scope).map_or(0, |score| entry_of(&identifier, score));
    let shown: Vec<Id> = (own != 0 && range.location == 1).then_some(own).into_iter().collect();
    // The count is a number, not an object, so this answer can't go through `answer_later`.
    entries::answer_entries(handler, own, list(&shown), usize::from(own != 0));
}

extern "C" fn load_entries_of(this: Id, _: Sel, players: Id, scope: isize, handler: usize) {
    if let Some(error) = too_early() {
        return answer_later(handler, [0, 0, error]);
    }
    let identifier = words(runtime::send(this, IDENTIFIER, &[]));
    let own = shown_now(this, &identifier, scope).map_or(0, |score| entry_of(&identifier, score));
    let among = items(players).contains(&local_player_object());
    let shown: Vec<Id> = (own != 0 && among).then_some(own).into_iter().collect();
    answer_later(handler, [own, list(&shown), 0]);
}

extern "C" fn previous(this: Id, _: Sel, handler: usize) {
    if let Some(error) = too_early() {
        return answer_later(handler, [0, error]);
    }
    let identifier = words(runtime::send(this, IDENTIFIER, &[]));
    let earlier = entries::round_before(this, &identifier).map_or(0, |start| {
        let board = board_named(&identifier);
        property_set(board, ROUND, start.to_bits());
        board
    });
    answer_later(handler, [earlier, 0]);
}

extern "C" fn load_image(this: Id, _: Sel, handler: usize) {
    let identifier = words(runtime::send(this, IDENTIFIER, &[]));
    let brought = described(&identifier)
        .and_then(|known| known.image.as_ref())
        .map(|path| {
            let path = text(&path.to_string_lossy());
            runtime::send(runtime::class_named("UIImage"), "imageWithContentsOfFile:", &[path])
        });
    answer_later(handler, [brought.unwrap_or(0), 0]);
}

// ----- Sets of boards -----

extern "C" fn load_sets(_: Class, _: Sel, handler: usize) {
    if let Some(error) = too_early() {
        return answer_later(handler, [0, error]);
    }
    let sets: Vec<Id> = definitions()
        .sets
        .iter()
        .map(|known| {
            let set = made("GKLeaderboardSet");
            property_set_object(set, IDENTIFIER, text(&known.identifier));
            property_set_object(set, TITLE, text(&known.title));
            set
        })
        .collect();
    answer_later(handler, [list(&sets), 0]);
}

pub(super) fn set_members(identifier: &str) -> Vec<String> {
    let known = definitions().sets.iter().find(|known| known.identifier == identifier);
    known.map_or_else(Vec::new, |known| known.boards.clone())
}

extern "C" fn load_set(this: Id, _: Sel, handler: usize) {
    let identifier = words(runtime::send(this, IDENTIFIER, &[]));
    answer_boards(|| set_members(&identifier), handler);
}

// ----- The default board -----

extern "C" fn load_default(_: Id, _: Sel, handler: usize) {
    if let Some(error) = too_early() {
        return answer_later(handler, [0, error]);
    }
    let board = store::look(|record| record.default_board.clone());
    answer_later(handler, [board.map_or(0, |board| text(&board)), 0]);
}

fn keep_default(board: Id) -> Id {
    if let Some(error) = too_early() {
        return error;
    }
    let board = words(board);
    let written = store::change(|record| record.default_board = (!board.is_empty()).then_some(board));
    written.map_or_else(|_| failure(super::COMMUNICATIONS_FAILURE), |()| 0)
}

extern "C" fn set_default(_: Id, _: Sel, board: Id, handler: usize) {
    answer_later(handler, [keep_default(board)]);
}

extern "C" fn set_default_class(_: Class, _: Sel, board: Id, handler: usize) {
    answer_later(handler, [keep_default(board)]);
}
