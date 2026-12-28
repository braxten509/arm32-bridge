//! The score a board has to show, as the objects and values games read it from.
//!
//! Used by `super::{leaderboards, pages}`. Uses `super::{store, scores, bundled}`, `shared::properties`
//! and the run loop.
//!
//! Main parts, in order: a board's rounds, the score shown now, `GKScore` and `GKLeaderboardEntry`
//! objects, their getters, the board's dates, and the answer with a count in it.

use super::leaderboards::{described, IDENTIFIER, ROUND};
use super::{made, scores, store, text, words};
use crate::apple::core_data::run_loop::later::later;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// `GKLeaderboardType`.
const CLASSIC: isize = 0;
const RECURRING: isize = 1;

/// When the round this board object stands for began; none for a board that does not recur.
fn round_of(board: Id, identifier: &str) -> Option<f64> {
    let recurrence = described(identifier)?.recurrence?;
    let kept = property_get(board, ROUND).map(f64::from_bits);
    Some(kept.unwrap_or_else(|| scores::round(recurrence, extras::now_since_2001(), 0)))
}

/// When the round before this board object's began, if there was one.
pub(super) fn round_before(board: Id, identifier: &str) -> Option<f64> {
    let recurrence = described(identifier)?.recurrence?;
    let start = round_of(board, identifier)? - recurrence.every;
    (start >= recurrence.start).then_some(start)
}

/// The player's score a board object shows for a time scope.
pub(super) fn shown_now(board: Id, identifier: &str, scope: isize) -> Option<store::Score> {
    let round = round_of(board, identifier);
    // The scopes are of the last day and week; an earlier round is looked at as a whole.
    let scope = if property_get(board, ROUND).is_some() {
        scores::ALL_TIME
    } else {
        scope
    };
    let now = extras::now_since_2001();
    let known = described(identifier);
    store::look(|record| scores::shown(record.scores(identifier), known, scope, now, round))
}

fn local_player() -> Id {
    runtime::send(runtime::class_named("GKLocalPlayer"), "localPlayer", &[])
}

pub(super) fn score_of(identifier: &str, score: store::Score) -> Id {
    let object = made("GKScore");
    let written = scores::formatted(described(identifier), score.value);
    property_set_object(object, IDENTIFIER, text(identifier));
    property_set_object(object, "formattedValue", text(&written));
    property_set(object, "value", score.value as u64);
    property_set(object, "context", score.context);
    property_set_object(object, "date", super::date(score.date));
    property_set(object, "rank", 1);
    object
}

pub(super) fn entry_of(identifier: &str, score: store::Score) -> Id {
    let object = made("GKLeaderboardEntry");
    let written = scores::formatted(described(identifier), score.value);
    property_set(object, "player", local_player() as u64);
    property_set(object, "rank", 1);
    property_set(object, "score", score.value as u64);
    property_set(object, "context", score.context);
    property_set_object(object, "formattedScore", text(&written));
    property_set_object(object, "date", super::date(score.date));
    object
}

pub(super) extern "C" fn kind(this: Id, _: Sel) -> isize {
    let identifier = words(runtime::send(this, IDENTIFIER, &[]));
    if described(&identifier).is_some_and(|board| board.recurrence.is_some()) {
        RECURRING
    } else {
        CLASSIC
    }
}

fn dated(board: Id, rounds_later: f64) -> Id {
    let identifier = words(runtime::send(board, IDENTIFIER, &[]));
    let every = described(&identifier).and_then(|known| known.recurrence);
    match (round_of(board, &identifier), every) {
        (Some(start), Some(recurrence)) => super::date(start + rounds_later * recurrence.every),
        _ => 0,
    }
}

pub(super) extern "C" fn start_date(this: Id, _: Sel) -> Id {
    dated(this, 0.0)
}

pub(super) extern "C" fn next_start_date(this: Id, _: Sel) -> Id {
    dated(this, 1.0)
}

pub(super) extern "C" fn duration(this: Id, _: Sel) -> f64 {
    let identifier = words(runtime::send(this, IDENTIFIER, &[]));
    let recurrence = described(&identifier).and_then(|known| known.recurrence);
    recurrence.map_or(0.0, |recurrence| recurrence.duration)
}

/// Calls a block of `(entry, entries, totalPlayerCount, error)` later on the main thread.
pub(super) fn answer_entries(block: usize, own: Id, entries: Id, total: usize) {
    if block == 0 {
        return;
    }
    let block = block_copy(block as *mut _) as usize;
    for object in [own, entries].into_iter().filter(|&object| object != 0) {
        counted::keep(object);
    }
    later(move || {
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, Id, usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, own, entries, total, 0);
        for object in [own, entries].into_iter().filter(|&object| object != 0) {
            counted::release(object);
        }
        block_release(block as *mut _);
    });
}
