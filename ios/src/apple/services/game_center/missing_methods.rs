//! Missing GameKit classes and offline-safe methods across Game Center features.
//!
//! Used by `super::register`. Adds `GKGameSessionSharingViewController` and missing methods on
//! `GKAccessPoint`, `GKAchievement*`, `GKChallenge*`, `GKGameActivity*`, `GKLeaderboard*`,
//! `GKLocalPlayer`, `GKMatch*`, `GKPlayer`, `GKScore*`, `GKTurnBasedMatch*`, and `GKVoiceChat`.
//!
//! Uses `super::{answer_later, offline_error}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Described` tables, `register`, and offline callback/player helpers.

use super::{answer_later, offline_error};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{EmptyList, Itself, Nothing, Real as RealAnswer, Whole as WholeAnswer};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASSES: &[Described] = &[Described {
    name: "GKGameSessionSharingViewController",
    parent: "UIViewController",
    properties: &[("session", Strong), ("delegate", Weak)],
    of_object: &[("initWithSession:", Itself)],
    ..BARE
}];

const EXTENSIONS: &[Described] = &[
    Described {
        name: "GKAchievementDescription",
        properties: &[("activityProperties", Copied)],
        ..BARE
    },
    Described {
        name: "GKChallengeDefinition",
        properties: &[("repeatable", Flag(false))],
        ..BARE
    },
    Described {
        name: "GKChallengesViewController",
        properties: &[("challengeDelegate", Weak)],
        ..BARE
    },
    Described {
        name: "GKGameCenterViewController",
        of_object: &[("initWithLeaderboard:playerScope:", Itself)],
        ..BARE
    },
    Described {
        name: "GKGameSession",
        of_object: &[
            ("addEventListener:", Nothing),
            ("removeEventListener:", Nothing),
            ("playersWithConnectionState:", EmptyList),
        ],
        ..BARE
    },
    Described {
        name: "GKLeaderboard",
        properties: &[
            ("activityProperties", Copied),
            ("leaderboardDescription", Copied),
            ("activityIdentifier", Copied),
        ],
        of_object: &[
            ("type", WholeAnswer(0)),
            ("duration", RealAnswer(0.0)),
            ("releaseState", WholeAnswer(0)),
        ],
        ..BARE
    },
    Described {
        name: "GKMatchRequest",
        properties: &[
            ("queueName", Copied),
            ("recipientProperties", Copied),
            ("restrictToAutomatch", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "GKMatchmaker",
        of_object: &[
            ("startBrowsingForNearbyPlayersWithHandler:", Nothing),
            ("startGroupActivityWithPlayerHandler:", Nothing),
            ("stopGroupActivity", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "GKMatchmakerViewController",
        properties: &[
            ("canStartWithMinimumPlayers", Flag(false)),
            ("matchmakingMode", Whole(0)),
        ],
        of_object: &[("setHostedPlayer:didConnect:", Nothing)],
        ..BARE
    },
    Described {
        name: "GKScoreChallenge",
        properties: &[("leaderboardEntry", Strong)],
        ..BARE
    },
    Described {
        name: "GKTurnBasedMatch",
        of_object: &[
            ("activeExchanges", EmptyList),
            ("completedExchanges", EmptyList),
            ("exchangeDataMaximumSize", WholeAnswer(1024)),
            ("exchangeMaxInitiatedExchangesPerPlayer", WholeAnswer(10)),
            ("setLocalizableMessageWithKey:arguments:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "GKTurnBasedMatchmakerViewController",
        properties: &[("matchmakingMode", Whole(0))],
        ..BARE
    },
    Described {
        name: "GKVoiceChat",
        of_object: &[("setPlayer:muted:", Nothing)],
        ..BARE
    },
];

/// Registers missing GameKit classes and methods.
pub(super) fn register() {
    describe(CLASSES);
    extend(EXTENSIONS);
    register_callbacks_and_factories();
}

fn register_callbacks_and_factories() {
    let access_point = runtime::class_named("GKAccessPoint");
    if access_point != 0 {
        methods(
            access_point,
            &[
                (
                    "triggerAccessPointWithChallengeDefinitionID:handler:",
                    complete_empty_handler as usize,
                ),
                (
                    "triggerAccessPointWithGameActivity:handler:",
                    complete_empty_handler as usize,
                ),
                (
                    "triggerAccessPointWithGameActivityDefinitionID:handler:",
                    complete_empty_handler as usize,
                ),
            ],
        );
    }

    for name in ["GKAchievement", "GKLeaderboardEntry", "GKScore"] {
        let class = runtime::class_named(name);
        if class != 0 {
            methods(
                class,
                &[
                    (
                        "challengeComposeControllerWithMessage:players:completion:",
                        challenge_compose_nil as usize,
                    ),
                    (
                        "challengeComposeControllerWithMessage:players:completionHandler:",
                        challenge_compose_nil as usize,
                    ),
                    (
                        "challengeComposeControllerWithPlayers:message:completionHandler:",
                        challenge_compose_nil as usize,
                    ),
                ],
            );
        }
    }

    let activity = runtime::class_named("GKGameActivity");
    if activity != 0 {
        class_methods(
            activity,
            &[("validPartyCodeAlphabet", valid_party_code_alphabet as usize)],
        );
    }

    let definition = runtime::class_named("GKGameActivityDefinition");
    if definition != 0 {
        class_methods(
            definition,
            &[(
                "loadGameActivityDefinitionsWithIDs:completionHandler:",
                load_definitions_offline as usize,
            )],
        );
    }

    let local_player = runtime::class_named("GKLocalPlayer");
    if local_player != 0 {
        methods(
            local_player,
            &[(
                "presentFriendRequestCreatorFromViewController:error:",
                present_friend_request_error as usize,
            )],
        );
    }

    let player = runtime::class_named("GKPlayer");
    if player != 0 {
        class_methods(
            player,
            &[("anonymousGuestPlayerWithIdentifier:", anonymous_guest_player as usize)],
        );
        methods(
            player,
            &[
                ("guestIdentifier", player_guest_identifier as usize),
                ("isInvitable", return_false as usize),
            ],
        );
    }

    let turn_match = runtime::class_named("GKTurnBasedMatch");
    if turn_match != 0 {
        methods(
            turn_match,
            &[
                (
                    "endMatchInTurnWithMatchData:scores:achievements:completionHandler:",
                    complete_error_arg3 as usize,
                ),
                (
                    "endMatchInTurnWithMatchData:leaderboardScores:achievements:completionHandler:",
                    complete_error_arg3 as usize,
                ),
                (
                    "saveMergedMatchData:withResolvedExchanges:completionHandler:",
                    complete_error_arg2 as usize,
                ),
                (
                    "sendExchangeToParticipants:data:localizableMessageKey:arguments:timeout:completionHandler:",
                    complete_exchange_error as usize,
                ),
                (
                    "sendReminderToParticipants:localizableMessageKey:arguments:completionHandler:",
                    complete_error_arg3 as usize,
                ),
            ],
        );
    }
}

extern "C" fn return_false(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn complete_empty_handler(_this: Id, _: Sel, _argument: Id, handler: usize) {
    answer_later(handler, [0]);
}

extern "C" fn challenge_compose_nil(_this: Id, _: Sel, _first: Id, _second: Id, _handler: usize) -> Id {
    0
}

extern "C" fn valid_party_code_alphabet(_class: Class, _: Sel) -> Id {
    let letters: Vec<Id> = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789"
        .chars()
        .map(|character| string::hand_out(&character.to_string()))
        .collect();
    collections::array_from(&letters)
}

extern "C" fn load_definitions_offline(_class: Class, _: Sel, _identifiers: Id, handler: usize) {
    answer_later(handler, [collections::array_from(&[]), 0]);
}

extern "C" fn present_friend_request_error(_this: Id, _: Sel, _controller: Id, error_out: *mut Id) -> bool {
    if !error_out.is_null() {
        unsafe { *error_out = offline_error() };
    }
    false
}

extern "C" fn anonymous_guest_player(class: Class, _: Sel, identifier: Id) -> Id {
    let player = runtime::send(runtime::alloc_instance(class), "init", &[]);
    property_set_object(player, "gkGuestIdentifier", identifier);
    counted::autorelease(player)
}

extern "C" fn player_guest_identifier(this: Id, _: Sel) -> Id {
    property_get(this, "gkGuestIdentifier").unwrap_or(0) as Id
}

extern "C" fn complete_error_arg2(_this: Id, _: Sel, _first: Id, _second: Id, handler: usize) {
    answer_later(handler, [offline_error()]);
}

extern "C" fn complete_error_arg3(_this: Id, _: Sel, _first: Id, _second: Id, _third: Id, handler: usize) {
    answer_later(handler, [offline_error()]);
}

extern "C" fn complete_exchange_error(
    _this: Id,
    _: Sel,
    _participants: Id,
    _data: Id,
    _key: Id,
    _arguments: Id,
    _timeout: f64,
    handler: usize,
) {
    answer_later(handler, [0, offline_error()]);
}
