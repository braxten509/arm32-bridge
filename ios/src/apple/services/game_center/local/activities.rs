//! Game activities and challenges as far as they go with one player on one phone.
//!
//! Used by `super::start`. Uses `super::{bundled, achievements, leaderboards}`, the signed-out
//! activity calls of `super::super::activities`, and `shared::{object, properties}`.
//!
//! The activities a game brings are listed, and ending one reports what it collected, as Apple's does.
//! Nobody else is there to challenge: the lists of challenges are empty.
//!
//! Main parts, in order: `install`, ending an activity, the activities brought, and the empty lists.

use std::sync::OnceLock;

use super::bundled::{definitions, Activity};
use super::{achievements, items, leaderboards, list, made, text, words};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::super::answer_later;

/// `GKGameActivityStateEnded`.
const ENDED: isize = 3;

pub(super) fn install() {
    methods(runtime::class_named("GKGameActivity"), &[("end", end as usize)]);
    let definition = runtime::class_named("GKGameActivityDefinition");
    class_methods(
        definition,
        &[
            ("loadGameActivityDefinitionsWithCompletionHandler:", load_all as usize),
            (
                "loadGameActivityDefinitionsWithIDs:completionHandler:",
                load_named as usize,
            ),
        ],
    );
    methods(
        definition,
        &[
            ("loadAchievementDescriptionsWithCompletionHandler:", empty as usize),
            ("loadLeaderboardsWithCompletionHandler:", empty as usize),
        ],
    );
    class_methods(
        runtime::class_named("GKChallengeDefinition"),
        &[("loadChallengeDefinitionsWithCompletionHandler:", empty_class as usize)],
    );
    methods(
        runtime::class_named("GKChallengeDefinition"),
        &[("hasActiveChallengesWithCompletionHandler:", nothing as usize)],
    );
    class_methods(
        runtime::class_named("GKChallenge"),
        &[("loadReceivedChallengesWithCompletionHandler:", empty_class as usize)],
    );
    methods(
        runtime::class_named("GKAchievement"),
        &[
            (
                "selectChallengeablePlayers:withCompletionHandler:",
                empty_after as usize,
            ),
            (
                "selectChallengeablePlayerIDs:withCompletionHandler:",
                empty_after as usize,
            ),
        ],
    );
}

fn everything(set: Id) -> Vec<Id> {
    items(runtime::send(set, "allObjects", &[]))
}

/// Ends the activity and reports its achievements and scores.
extern "C" fn end(this: Id, selector: Sel) {
    let ended = runtime::send(this, "state", &[]) as isize == ENDED;
    super::super::activities::activity_end(this, selector);
    if ended {
        return;
    }
    let collected = everything(runtime::send(this, "achievements", &[]));
    if !collected.is_empty() {
        achievements::report(&collected);
    }
    for score in everything(runtime::send(this, "leaderboardScores", &[])) {
        let board = words(runtime::send(score, "leaderboardID", &[]));
        let value = runtime::send(score, "value", &[]) as i64;
        let context = runtime::send(score, "context", &[]) as u64;
        leaderboards::submit(&[board], value, context, false);
    }
}

fn definition_of(activity: &Activity) -> Id {
    let definition = made("GKGameActivityDefinition");
    property_set_object(definition, "identifier", text(&activity.identifier));
    property_set_object(definition, "title", text(&activity.title));
    property_set_object(definition, "details", text(&activity.details));
    for (key, players) in [
        ("minPlayers", activity.fewest_players),
        ("maxPlayers", activity.most_players),
    ] {
        if players > 0 {
            let number = runtime::send(
                runtime::class_named("NSNumber"),
                "numberWithInteger:",
                &[players as usize],
            );
            property_set_object(definition, key, number);
        }
    }
    // Kept for good: `brought` hands the same one out again.
    counted::keep(definition);
    definition
}

/// The activities the game brings, each made once.
fn brought() -> Vec<Id> {
    static BROUGHT: OnceLock<Vec<Id>> = OnceLock::new();
    BROUGHT
        .get_or_init(|| definitions().activities.iter().map(definition_of).collect())
        .clone()
}

extern "C" fn load_all(_: Class, _: Sel, handler: usize) {
    match super::too_early() {
        Some(error) => answer_later(handler, [0, error]),
        None => answer_later(handler, [list(&brought()), 0]),
    }
}

extern "C" fn load_named(_: Class, _: Sel, names: Id, handler: usize) {
    if let Some(error) = super::too_early() {
        return answer_later(handler, [0, error]);
    }
    let asked: Vec<String> = items(names).into_iter().map(words).collect();
    let mut found = brought();
    if names != 0 {
        found.retain(|&definition| {
            let identifier = property_get(definition, "identifier").unwrap_or(0) as Id;
            asked.contains(&words(identifier))
        });
    }
    answer_later(handler, [list(&found), 0]);
}

fn answer_empty(handler: usize) {
    answer_later(handler, [list(&[]), 0]);
}

extern "C" fn empty(_: Id, _: Sel, handler: usize) {
    answer_empty(handler);
}

extern "C" fn empty_class(_: Class, _: Sel, handler: usize) {
    answer_empty(handler);
}

extern "C" fn empty_after(_: Id, _: Sel, _players: Id, handler: usize) {
    answer_empty(handler);
}

/// `(BOOL, NSError *)`: no, and no error.
extern "C" fn nothing(_: Id, _: Sel, handler: usize) {
    answer_later(handler, [0, 0]);
}
