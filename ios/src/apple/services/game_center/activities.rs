//! Modern GameKit access point, game activities, challenge definitions, and model classes.
//!
//! Used by `super::register`. Provides `GKAccessPoint`, `GKGameActivityDefinition`,
//! `GKGameActivity`, `GKChallengeDefinition`, `GKMatchedPlayers`, `GKBasePlayer`,
//! `GKCloudPlayer`, `GKGameSession`, `GKTurnBasedExchange`, and `GKTurnBasedExchangeReply`.
//!
//! Uses `super::{answer_later, not_signed_in_error}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, described, object, properties}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants and `Described` tables, `register`, `GKGameActivityDefinition`
//! range logic, and `GKGameActivity` lifecycle and progress methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use super::{answer_later, not_signed_in_error};
use crate::apple::core_data::string::{self, Range};
use crate::apple::core_data::{collections, run_loop};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{NoPlace, Shared, Tell, Whole};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Weak, Whole as WholeKind};
use crate::apple::shared::described::Told::{self, Failure, Whole as Says};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DOMAIN: &str = "GKErrorDomain";
/// `GKErrorNotAuthenticated`.
const NOT_SIGNED_IN: isize = 6;
const WHY: &str = "The requested operation could not be completed because local player has not been authenticated.";
const REFUSED: Told = Failure(DOMAIN, NOT_SIGNED_IN, WHY);
const NIL: Told = Says(0);
const NO: isize = 0;

/// `GKGameActivityState` values.
const ACTIVITY_INITIALIZED: isize = 0;
const ACTIVITY_STARTED: isize = 1;
const ACTIVITY_PAUSED: isize = 2;
const ACTIVITY_ENDED: isize = 3;

static NEXT_ACTIVITY_ID: AtomicU64 = AtomicU64::new(1);
static ACHIEVEMENT_PROGRESS: Mutex<Option<HashMap<Id, HashMap<String, f64>>>> = Mutex::new(None);
static LEADERBOARD_SCORES: Mutex<Option<HashMap<Id, HashMap<String, (isize, usize)>>>> = Mutex::new(None);

const ACCESS_AND_MODELS: &[Described] = &[
    Described {
        name: "GKAccessPoint",
        properties: &[
            ("delegate", Weak),
            ("active", Flag(false)),
            ("focused", Flag(false)),
            ("showHighlights", Flag(true)),
            // `GKAccessPointLocationTopTrailing`.
            ("location", WholeKind(1)),
            ("parentWindow", Weak),
        ],
        of_class: &[("shared", Shared)],
        of_object: &[
            ("isVisible", Whole(NO)),
            ("isPresentingGameCenter", Whole(NO)),
            ("frameInScreenCoordinates", NoPlace),
            ("triggerAccessPointWithHandler:", Tell(0, &[])),
            ("triggerAccessPointWithState:handler:", Tell(1, &[])),
            ("triggerAccessPointWithAchievementID:handler:", Tell(1, &[])),
            ("triggerAccessPointWithLeaderboardSetID:handler:", Tell(1, &[])),
            (
                "triggerAccessPointWithLeaderboardID:playerScope:timeScope:handler:",
                Tell(3, &[]),
            ),
            ("triggerAccessPointWithPlayer:handler:", Tell(1, &[])),
            ("triggerAccessPointForChallengesWithHandler:", Tell(0, &[])),
            ("triggerAccessPointForFriendingWithHandler:", Tell(0, &[])),
            ("triggerAccessPointForPlayTogetherWithHandler:", Tell(0, &[])),
            ("triggerAccessPointForArcadeWithHandler:", Tell(0, &[])),
        ],
        ..BARE
    },
    Described {
        name: "GKGameActivityDefinition",
        properties: &[
            ("identifier", Copied),
            ("groupIdentifier", Copied),
            ("title", Copied),
            ("details", Copied),
            ("defaultProperties", Copied),
            ("fallbackURL", Copied),
            ("supportsPartyCode", Flag(false)),
            ("maxPlayers", Strong),
            ("minPlayers", Strong),
            ("supportsUnlimitedPlayers", Flag(false)),
            ("playStyle", WholeKind(0)),
            ("releaseState", WholeKind(0)),
        ],
        of_class: &[(
            "loadGameActivityDefinitionsWithCompletionHandler:",
            Tell(0, &[NIL, REFUSED]),
        )],
        of_object: &[
            (
                "loadAchievementDescriptionsWithCompletionHandler:",
                Tell(0, &[NIL, REFUSED]),
            ),
            ("loadLeaderboardsWithCompletionHandler:", Tell(0, &[NIL, REFUSED])),
            ("loadImageWithCompletionHandler:", Tell(0, &[NIL, REFUSED])),
        ],
        ..BARE
    },
    Described {
        name: "GKGameActivity",
        properties: &[
            ("identifier", Copied),
            ("activityDefinition", Strong),
            ("properties", Copied),
            ("state", WholeKind(ACTIVITY_INITIALIZED)),
            ("creationDate", Copied),
            ("startDate", Copied),
            ("lastResumeDate", Copied),
            ("endDate", Copied),
            ("duration", Real(0.0)),
            ("partyCode", Copied),
            ("partyURL", Copied),
        ],
        of_class: &[(
            "checkPendingGameActivityExistenceWithCompletionHandler:",
            Tell(0, &[Says(0)]),
        )],
        of_object: &[
            ("findMatchWithCompletionHandler:", Tell(0, &[NIL, REFUSED])),
            (
                "findPlayersForHostedMatchWithCompletionHandler:",
                Tell(0, &[NIL, REFUSED]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "GKChallengeDefinition",
        properties: &[
            ("identifier", Copied),
            ("groupIdentifier", Copied),
            ("title", Copied),
            ("details", Copied),
            ("repeatable", Flag(false)),
            ("durationOptions", Copied),
            ("leaderboard", Strong),
            ("releaseState", WholeKind(0)),
        ],
        of_class: &[(
            "loadChallengeDefinitionsWithCompletionHandler:",
            Tell(0, &[NIL, REFUSED]),
        )],
        of_object: &[
            (
                "hasActiveChallengesWithCompletionHandler:",
                Tell(0, &[Says(0), REFUSED]),
            ),
            ("loadImageWithCompletionHandler:", Tell(0, &[NIL, REFUSED])),
        ],
        ..BARE
    },
    Described {
        name: "GKMatchedPlayers",
        properties: &[
            ("properties", Copied),
            ("players", Copied),
            ("playerProperties", Copied),
        ],
        ..BARE
    },
    Described {
        name: "GKBasePlayer",
        properties: &[("playerID", Copied), ("displayName", Copied)],
        ..BARE
    },
    Described {
        name: "GKCloudPlayer",
        parent: "GKBasePlayer",
        of_class: &[(
            "getCurrentSignedInPlayerForContainer:completionHandler:",
            Tell(1, &[NIL, REFUSED]),
        )],
        ..BARE
    },
    Described {
        name: "GKGameSession",
        properties: &[
            ("identifier", Copied),
            ("title", Copied),
            ("owner", Strong),
            ("players", Copied),
            ("lastModifiedDate", Copied),
            ("lastModifiedPlayer", Strong),
            ("maxNumberOfConnectedPlayers", WholeKind(0)),
            ("badgedPlayers", Copied),
        ],
        of_class: &[
            (
                "createSessionInContainer:withTitle:maxConnectedPlayers:completionHandler:",
                Tell(3, &[NIL, REFUSED]),
            ),
            ("loadSessionsInContainer:completionHandler:", Tell(1, &[NIL, REFUSED])),
            ("loadSessionWithIdentifier:completionHandler:", Tell(1, &[NIL, REFUSED])),
            ("removeSessionWithIdentifier:completionHandler:", Tell(1, &[REFUSED])),
        ],
        of_object: &[
            ("getShareURLWithCompletionHandler:", Tell(0, &[NIL, REFUSED])),
            ("loadDataWithCompletionHandler:", Tell(0, &[NIL, REFUSED])),
            ("saveData:completionHandler:", Tell(1, &[NIL, REFUSED])),
            ("setConnectionState:completionHandler:", Tell(1, &[REFUSED])),
            ("sendData:withTransportType:completionHandler:", Tell(2, &[REFUSED])),
            (
                "sendMessageWithLocalizedFormatKey:arguments:data:toPlayers:badgePlayers:completionHandler:",
                Tell(5, &[REFUSED]),
            ),
            ("clearBadgeForPlayers:completionHandler:", Tell(1, &[REFUSED])),
        ],
        ..BARE
    },
    Described {
        name: "GKTurnBasedExchange",
        properties: &[
            ("exchangeID", Copied),
            ("sender", Strong),
            ("recipients", Copied),
            ("status", WholeKind(0)),
            ("message", Copied),
            ("data", Copied),
            ("sendDate", Copied),
            ("timeoutDate", Copied),
            ("completionDate", Copied),
            ("replies", Copied),
        ],
        of_object: &[
            (
                "cancelWithLocalizableMessageKey:arguments:completionHandler:",
                Tell(2, &[REFUSED]),
            ),
            (
                "replyWithLocalizableMessageKey:arguments:data:completionHandler:",
                Tell(3, &[REFUSED]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "GKTurnBasedExchangeReply",
        properties: &[
            ("recipient", Strong),
            ("message", Copied),
            ("data", Copied),
            ("replyDate", Copied),
        ],
        ..BARE
    },
];

/// Registers `GKAccessPoint`, `GKGameActivity*`, and modern GameKit model classes.
pub(super) fn register() {
    describe(ACCESS_AND_MODELS);

    let definition = runtime::class_named("GKGameActivityDefinition");
    methods(definition, &[("playerRange", definition_player_range as usize)]);

    let activity = runtime::class_named("GKGameActivity");
    class_methods(
        activity,
        &[
            ("startWithDefinition:error:", activity_start_with_definition as usize),
            (
                "startWithDefinition:partyCode:error:",
                activity_start_with_party_code as usize,
            ),
            ("isValidPartyCode:", activity_is_valid_party_code as usize),
        ],
    );
    methods(
        activity,
        &[
            ("initWithDefinition:", activity_init as usize),
            ("start", activity_start as usize),
            ("pause", activity_pause as usize),
            ("resume", activity_resume as usize),
            ("end", activity_end as usize),
            ("achievements", activity_achievements as usize),
            ("leaderboardScores", activity_leaderboard_scores as usize),
            ("setAchievementCompleted:", activity_set_achievement_completed as usize),
            (
                "setProgressOnAchievement:toPercentComplete:",
                activity_set_achievement_progress as usize,
            ),
            ("removeAchievements:", activity_remove_achievements as usize),
            ("getProgressOnAchievement:", activity_get_achievement_progress as usize),
            ("setScoreOnLeaderboard:toScore:", activity_set_score as usize),
            (
                "setScoreOnLeaderboard:toScore:context:",
                activity_set_score_with_context as usize,
            ),
            (
                "removeScoresFromLeaderboards:",
                activity_remove_leaderboard_scores as usize,
            ),
            ("getScoreOnLeaderboard:", activity_get_score as usize),
            ("makeMatchRequest", activity_make_match_request as usize),
        ],
    );
    let _ = (answer_later::<1>, not_signed_in_error);
}

/// Returns the player range from `minPlayers` and `maxPlayers`, or `{NSNotFound, 0}` when unknown.
extern "C" fn definition_player_range(this: Id, _: Sel) -> Range {
    let minimum = property_get(this, "minPlayers").unwrap_or(0) as Id;
    let maximum = property_get(this, "maxPlayers").unwrap_or(0) as Id;
    if minimum == 0 {
        return Range {
            location: usize::MAX,
            length: 0,
        };
    }
    let start = runtime::send(minimum, "unsignedIntegerValue", &[]);
    if maximum == 0 {
        return Range {
            location: start,
            length: 0,
        };
    }
    let end = runtime::send(maximum, "unsignedIntegerValue", &[]);
    let length = if end >= start { end - start + 1 } else { 0 };
    Range {
        location: start,
        length,
    }
}

fn initialize_activity(activity: Id, definition: Id, party_code: Id) {
    let sequence = NEXT_ACTIVITY_ID.fetch_add(1, Ordering::Relaxed);
    let identifier = string::make(&format!("activity-{sequence}"));
    property_set_object(activity, "identifier", identifier);
    counted::release(identifier);
    property_set_object(activity, "activityDefinition", definition);
    if party_code != 0 {
        property_set_object(activity, "partyCode", party_code);
    }
    let default_properties = if definition != 0 {
        property_get(definition, "defaultProperties").unwrap_or(0) as Id
    } else {
        0
    };
    if default_properties != 0 {
        property_set_object(activity, "properties", default_properties);
    } else {
        let empty = collections::dictionary_from(&[]);
        property_set_object(activity, "properties", empty);
        counted::release(empty);
    }
    let now = extras::date(extras::now_since_2001());
    property_set_object(activity, "creationDate", now);
    property_set(activity, "state", ACTIVITY_INITIALIZED as u64);
}

extern "C" fn activity_init(this: Id, _: Sel, definition: Id) -> Id {
    initialize_activity(this, definition, 0);
    this
}

extern "C" fn activity_start_with_definition(class: Class, _: Sel, definition: Id, error_out: *mut Id) -> Id {
    activity_start_with_party_code(class, 0, definition, 0, error_out)
}

extern "C" fn activity_start_with_party_code(
    class: Class,
    _: Sel,
    definition: Id,
    party_code: Id,
    error_out: *mut Id,
) -> Id {
    if definition == 0 {
        if !error_out.is_null() {
            unsafe { *error_out = not_signed_in_error() };
        }
        return 0;
    }
    let made = runtime::alloc_instance(class);
    initialize_activity(made, definition, party_code);
    activity_start(made, 0);
    counted::autorelease(made)
}

extern "C" fn activity_is_valid_party_code(_: Class, _: Sel, code: Id) -> bool {
    if code == 0 {
        return false;
    }
    let text = string::get(code);
    !text.is_empty()
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
}

extern "C" fn activity_start(this: Id, _: Sel) {
    let now = extras::date(extras::now_since_2001());
    property_set_object(this, "startDate", now);
    property_set_object(this, "lastResumeDate", now);
    property_set(this, "runningSince", run_loop::media_time().to_bits());
    property_set(this, "state", ACTIVITY_STARTED as u64);
}

fn accumulate_duration(this: Id) {
    let since = property_get(this, "runningSince").map_or(0.0, f64::from_bits);
    if since <= 0.0 {
        return;
    }
    let elapsed = (run_loop::media_time() - since).max(0.0);
    let prior = property_get(this, "duration").map_or(0.0, f64::from_bits);
    property_set(this, "duration", (prior + elapsed).to_bits());
    property_set(this, "runningSince", 0.0f64.to_bits());
}

extern "C" fn activity_pause(this: Id, _: Sel) {
    accumulate_duration(this);
    property_set(this, "state", ACTIVITY_PAUSED as u64);
}

extern "C" fn activity_resume(this: Id, _: Sel) {
    let now = extras::date(extras::now_since_2001());
    property_set_object(this, "lastResumeDate", now);
    property_set(this, "runningSince", run_loop::media_time().to_bits());
    property_set(this, "state", ACTIVITY_STARTED as u64);
}

pub(super) extern "C" fn activity_end(this: Id, _: Sel) {
    accumulate_duration(this);
    let now = extras::date(extras::now_since_2001());
    property_set_object(this, "endDate", now);
    property_set(this, "state", ACTIVITY_ENDED as u64);
}

fn identifier_of(object: Id) -> Option<String> {
    if object == 0 {
        return None;
    }
    let raw = runtime::send(object, "identifier", &[]);
    if raw == 0 {
        return None;
    }
    Some(string::get(raw))
}

extern "C" fn activity_set_achievement_completed(this: Id, _: Sel, achievement: Id) {
    activity_set_achievement_progress(this, 0, achievement, 100.0);
}

extern "C" fn activity_set_achievement_progress(this: Id, _: Sel, achievement: Id, percent: f64) {
    let Some(name) = identifier_of(achievement) else {
        return;
    };
    let mut table = ACHIEVEMENT_PROGRESS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    table
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .insert(name, percent.clamp(0.0, 100.0));
}

extern "C" fn activity_remove_achievements(this: Id, _: Sel, list: Id) {
    if list == 0 {
        return;
    }
    let names: Vec<String> = collections::array_items(list)
        .into_iter()
        .filter_map(identifier_of)
        .collect();
    let mut table = ACHIEVEMENT_PROGRESS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(entries) = table.as_mut().and_then(|map| map.get_mut(&this)) {
        for name in names {
            entries.remove(&name);
        }
    }
}

extern "C" fn activity_get_achievement_progress(this: Id, _: Sel, achievement: Id) -> f64 {
    let Some(name) = identifier_of(achievement) else {
        return 0.0;
    };
    let table = ACHIEVEMENT_PROGRESS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    table
        .as_ref()
        .and_then(|map| map.get(&this))
        .and_then(|entries| entries.get(&name))
        .copied()
        .unwrap_or(0.0)
}

extern "C" fn activity_achievements(this: Id, _: Sel) -> Id {
    let entries: Vec<(String, f64)> = {
        let table = ACHIEVEMENT_PROGRESS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .as_ref()
            .and_then(|map| map.get(&this))
            .map(|entries| entries.iter().map(|(key, value)| (key.clone(), *value)).collect())
            .unwrap_or_default()
    };
    let class = runtime::class_named("GKAchievement");
    let mut built = Vec::with_capacity(entries.len());
    for (name, percent) in entries {
        let made = runtime::alloc_instance(class);
        let key = string::make(&name);
        let item = runtime::send(made, "initWithIdentifier:", &[key]);
        counted::release(key);
        property_set(item, "percentComplete", percent.to_bits());
        built.push(item);
    }
    let set = extras::set_from(&built);
    for item in built {
        counted::release(item);
    }
    set
}

extern "C" fn activity_set_score(this: Id, _: Sel, leaderboard: Id, score: isize) {
    activity_set_score_with_context(this, 0, leaderboard, score, 0);
}

extern "C" fn activity_set_score_with_context(this: Id, _: Sel, leaderboard: Id, score: isize, context: usize) {
    let Some(name) = identifier_of(leaderboard) else {
        return;
    };
    let mut table = LEADERBOARD_SCORES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    table
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .insert(name, (score, context));
}

extern "C" fn activity_remove_leaderboard_scores(this: Id, _: Sel, list: Id) {
    if list == 0 {
        return;
    }
    let names: Vec<String> = collections::array_items(list)
        .into_iter()
        .filter_map(identifier_of)
        .collect();
    let mut table = LEADERBOARD_SCORES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(entries) = table.as_mut().and_then(|map| map.get_mut(&this)) {
        for name in names {
            entries.remove(&name);
        }
    }
}

extern "C" fn activity_get_score(this: Id, _: Sel, leaderboard: Id) -> Id {
    let Some(name) = identifier_of(leaderboard) else {
        return 0;
    };
    let found = {
        let table = LEADERBOARD_SCORES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .as_ref()
            .and_then(|map| map.get(&this))
            .and_then(|entries| entries.get(&name))
            .copied()
    };
    let Some((score, context)) = found else {
        return 0;
    };
    counted::autorelease(make_leaderboard_score(&name, score, context))
}

extern "C" fn activity_leaderboard_scores(this: Id, _: Sel) -> Id {
    let entries: Vec<(String, isize, usize)> = {
        let table = LEADERBOARD_SCORES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .as_ref()
            .and_then(|map| map.get(&this))
            .map(|entries| {
                entries
                    .iter()
                    .map(|(key, &(score, context))| (key.clone(), score, context))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut built = Vec::with_capacity(entries.len());
    for (name, score, context) in entries {
        built.push(make_leaderboard_score(&name, score, context));
    }
    let set = extras::set_from(&built);
    for item in built {
        counted::release(item);
    }
    set
}

fn make_leaderboard_score(name: &str, score: isize, context: usize) -> Id {
    let item = runtime::alloc_instance(runtime::class_named("GKLeaderboardScore"));
    let key = string::make(name);
    property_set_object(item, "leaderboardID", key);
    counted::release(key);
    property_set(item, "value", score as u64);
    property_set(item, "context", context as u64);
    item
}

extern "C" fn activity_make_match_request(this: Id, _: Sel) -> Id {
    let request = runtime::alloc_instance(runtime::class_named("GKMatchRequest"));
    let definition = property_get(this, "activityDefinition").unwrap_or(0) as Id;
    if definition != 0 {
        let minimum = property_get(definition, "minPlayers").unwrap_or(0) as Id;
        let maximum = property_get(definition, "maxPlayers").unwrap_or(0) as Id;
        if minimum != 0 {
            let count = runtime::send(minimum, "integerValue", &[]) as isize;
            runtime::send(request, "setMinPlayers:", &[count as usize]);
        }
        if maximum != 0 {
            let count = runtime::send(maximum, "integerValue", &[]) as isize;
            runtime::send(request, "setMaxPlayers:", &[count as usize]);
        }
    }
    counted::autorelease(request)
}
