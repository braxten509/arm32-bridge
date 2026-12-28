//! Achievements of the signed-in player: reporting, loading, resetting, and what describes them.
//!
//! Used by `super::start`, and by `super::activities` (`report`) when an activity ends. Uses
//! `super::{store, bundled, banner}`, `shared::{object, properties}` and `super::super::answer_later`.
//!
//! How far an achievement is never goes down. A report that completes one shows the banner if the game
//! asked for it. Descriptions come from what the game brings, else from the identifiers it reported.
//!
//! Main parts, in order: `install`, `report`, the class's calls, the achievement's values, and the
//! descriptions with their pictures.

use super::bundled::{definitions, name_of};
use super::{banner, failure, items, list, made, store, text, too_early, words};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::super::answer_later;
use super::super::kept_values::UNNAMED;

const IDENTIFIER: &str = "identifier";
const PERCENT: &str = "percentComplete";
const BANNER: &str = "showsCompletionBanner";
const REPORTED: &str = "lastReportedDate";

pub(super) fn install() {
    let achievement = runtime::class_named("GKAchievement");
    class_methods(
        achievement,
        &[
            ("loadAchievementsWithCompletionHandler:", load as usize),
            ("resetAchievementsWithCompletionHandler:", reset as usize),
            ("reportAchievements:withCompletionHandler:", report_list as usize),
            (
                "reportAchievements:withEligibleChallenges:withCompletionHandler:",
                report_with_challenges as usize,
            ),
        ],
    );
    methods(
        achievement,
        &[
            ("reportAchievementWithCompletionHandler:", report_one as usize),
            ("player", local_player as usize),
            ("playerID", player_id as usize),
        ],
    );
    let description = runtime::class_named("GKAchievementDescription");
    class_methods(
        description,
        &[(
            "loadAchievementDescriptionsWithCompletionHandler:",
            descriptions as usize,
        )],
    );
    methods(description, &[("loadImageWithCompletionHandler:", load_image as usize)]);
}

fn percent_of(achievement: Id) -> f64 {
    property_get(achievement, PERCENT).map_or(0.0, f64::from_bits)
}

/// Whether the game never said which achievement this is.
fn unnamed(identifier: &str) -> bool {
    identifier.is_empty() || identifier == UNNAMED
}

/// Takes the game's achievements in, and gives the error to answer with: 0 for none.
pub(super) fn report(achievements: &[Id]) -> Id {
    if let Some(error) = too_early() {
        return error;
    }
    // Asked before the record is locked: a game's subclass may answer.
    let reports: Vec<(Id, String, f64, bool)> = achievements
        .iter()
        .map(|&one| {
            let identifier = words(runtime::send(one, IDENTIFIER, &[]));
            let banner = runtime::send(one, BANNER, &[]) & 0xFF != 0;
            (one, identifier, percent_of(one), banner)
        })
        .collect();
    let now = extras::now_since_2001();
    let written = store::change(|record| {
        let mut completed = Vec::new();
        for (_, identifier, percent, banner) in &reports {
            if !unnamed(identifier) && record.report(identifier, *percent, now) && *banner {
                completed.push(identifier.clone());
            }
        }
        completed
    });
    let Ok(completed): std::io::Result<Vec<String>> = written else {
        return failure(super::COMMUNICATIONS_FAILURE);
    };
    let mut incomplete = false;
    for (one, identifier, _, _) in &reports {
        if unnamed(identifier) {
            incomplete = true;
        } else {
            property_set_object(*one, REPORTED, super::date(now));
        }
    }
    for identifier in completed {
        let known = definitions().achievement(&identifier);
        let title = known.map_or_else(|| name_of(&identifier), |known| known.title.clone());
        let detail = known.map_or_else(String::new, |known| known.after.clone());
        banner::show(&title, &detail);
    }
    if incomplete {
        failure(super::INVALID_PARAMETER)
    } else {
        0
    }
}

extern "C" fn report_list(_: Class, _: Sel, achievements: Id, handler: usize) {
    answer_later(handler, [report(&items(achievements))]);
}

extern "C" fn report_with_challenges(_: Class, _: Sel, achievements: Id, _challenges: Id, handler: usize) {
    answer_later(handler, [report(&items(achievements))]);
}

extern "C" fn report_one(this: Id, _: Sel, handler: usize) {
    answer_later(handler, [report(&[this])]);
}

extern "C" fn load(_: Class, _: Sel, handler: usize) {
    if let Some(error) = too_early() {
        return answer_later(handler, [0, error]);
    }
    let known = store::look(|record| record.achievements.clone());
    let achievements: Vec<Id> = known
        .into_iter()
        .map(|progress| {
            let one = made("GKAchievement");
            property_set_object(one, IDENTIFIER, text(&progress.identifier));
            property_set(one, PERCENT, progress.percent.to_bits());
            property_set_object(one, REPORTED, super::date(progress.date));
            one
        })
        .collect();
    answer_later(handler, [list(&achievements), 0]);
}

extern "C" fn reset(_: Class, _: Sel, handler: usize) {
    if let Some(error) = too_early() {
        return answer_later(handler, [error]);
    }
    let written = store::change(|record| record.achievements.clear());
    answer_later(
        handler,
        [written.map_or_else(|_| failure(super::COMMUNICATIONS_FAILURE), |()| 0)],
    );
}

extern "C" fn local_player(_: Id, _: Sel) -> Id {
    runtime::send(runtime::class_named("GKLocalPlayer"), "localPlayer", &[])
}

extern "C" fn player_id(this: Id, selector: Sel) -> Id {
    runtime::send(local_player(this, selector), "playerID", &[])
}

// ----- Descriptions -----

/// Everything the game brings, then what it reported that nothing describes.
pub(super) fn all_identifiers() -> Vec<String> {
    let mut all: Vec<String> = definitions()
        .achievements
        .iter()
        .map(|known| known.identifier.clone())
        .collect();
    let reported = store::look(|record| record.achievements.clone());
    for progress in reported {
        if !all.contains(&progress.identifier) {
            all.push(progress.identifier);
        }
    }
    all
}

extern "C" fn descriptions(_: Class, _: Sel, handler: usize) {
    if let Some(error) = too_early() {
        return answer_later(handler, [0, error]);
    }
    let all: Vec<Id> = all_identifiers()
        .into_iter()
        .map(|identifier| {
            let one = made("GKAchievementDescription");
            let known = definitions().achievement(&identifier);
            let title = known.map_or_else(|| name_of(&identifier), |known| known.title.clone());
            property_set_object(one, IDENTIFIER, text(&identifier));
            property_set_object(one, "title", text(&title));
            let before = known.map_or("", |known| known.before.as_str());
            let after = known.map_or("", |known| known.after.as_str());
            property_set_object(one, "unachievedDescription", text(before));
            property_set_object(one, "achievedDescription", text(after));
            property_set(one, "maximumPoints", known.map_or(0, |known| known.points) as u64);
            property_set(one, "hidden", u64::from(known.is_some_and(|known| known.hidden)));
            property_set(
                one,
                "replayable",
                u64::from(known.is_some_and(|known| known.replayable)),
            );
            one
        })
        .collect();
    answer_later(handler, [list(&all), 0]);
}

/// The picture the game brings for this achievement, else the medal that stands for any.
pub(super) fn picture_of(identifier: &str) -> Id {
    let brought = definitions()
        .achievement(identifier)
        .and_then(|known| known.image.as_ref())
        .map(|path| {
            let path = text(&path.to_string_lossy());
            runtime::send(runtime::class_named("UIImage"), "imageWithContentsOfFile:", &[path])
        });
    brought.filter(|&image| image != 0).unwrap_or_else(|| {
        let description = runtime::class_named("GKAchievementDescription") as usize;
        runtime::send(description, "placeholderCompletedAchievementImage", &[])
    })
}

extern "C" fn load_image(this: Id, _: Sel, handler: usize) {
    let identifier = words(runtime::send(this, IDENTIFIER, &[]));
    answer_later(handler, [picture_of(&identifier), 0]);
}
