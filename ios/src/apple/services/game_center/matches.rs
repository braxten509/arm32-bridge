//! Game Center matchmaking, challenges, and turn-based match stand-ins.
//!
//! Used by `super::register`. Stores match-request and event-handler properties while
//! answering all online matchmaking and turn updates with `GKErrorNotAuthenticated`.
//!
//! Uses `super` callback helpers, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: player-limit constants, `register`, `define_property!` accessors,
//! singleton matchmaker/handler getters, and turn-based error callbacks.

use std::sync::OnceLock;

use super::{
    answer_later, class_one_object_then_signed_out, class_signed_out, count_then_signed_out, error_only,
    group_count_then_signed_out, not_signed_in_error, nothing_then_error, one_object_then_signed_out, release_block,
    two_objects_then_signed_out, zero_state,
};
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach;

/// `GKMatchType`: peer to peer, hosted, turn based. Each takes so many players.
const MATCH_TYPES: usize = 3;
const MOST_PLAYERS: usize = 16;
/// What a new `GKMatchRequest` holds.
const DEFAULT_MIN_PLAYERS: isize = 2;
const DEFAULT_MAX_PLAYERS: isize = 2;
const DEFAULT_PLAYER_GROUP: isize = 1;
const ALL_ATTRIBUTES: isize = 0xFFFF_FFFF;

/// Registers matchmaking, challenge, and turn-based match classes.
pub(super) fn register() {
    let request = define_class("GKMatchRequest", "NSObject", 8);
    class_methods(
        request,
        &[("maxPlayersAllowedForMatchOfType:", class_maximum_players as usize)],
    );
    methods(
        request,
        &[
            ("minPlayers", request_min as usize),
            ("setMinPlayers:", request_set_min as usize),
            ("maxPlayers", request_max as usize),
            ("setMaxPlayers:", request_set_max as usize),
            ("defaultNumberOfPlayers", request_default as usize),
            ("setDefaultNumberOfPlayers:", request_set_default as usize),
            ("playerGroup", request_group as usize),
            ("setPlayerGroup:", request_set_group as usize),
            ("playerAttributes", request_attributes as usize),
            ("setPlayerAttributes:", request_set_attributes as usize),
            ("playersToInvite", request_invitees as usize),
            ("setPlayersToInvite:", request_set_invitees as usize),
            ("recipients", request_recipients as usize),
            ("setRecipients:", request_set_recipients as usize),
            ("inviteMessage", request_message as usize),
            ("setInviteMessage:", request_set_message as usize),
            ("setRecipientResponseHandler:", stubs::ignore_object as usize),
            ("setInviteeResponseHandler:", stubs::ignore_object as usize),
        ],
    );

    let matchmaker = define_class("GKMatchmaker", "NSObject", 8);
    class_methods(matchmaker, &[("sharedMatchmaker", shared_matchmaker as usize)]);
    methods(
        matchmaker,
        &[
            ("inviteHandler", invite_handler as usize),
            ("setInviteHandler:", set_invite_handler as usize),
            (
                "findMatchForRequest:withCompletionHandler:",
                one_object_then_signed_out as usize,
            ),
            (
                "findPlayersForHostedMatchRequest:withCompletionHandler:",
                one_object_then_signed_out as usize,
            ),
            (
                "findPlayersForHostedRequest:withCompletionHandler:",
                one_object_then_signed_out as usize,
            ),
            ("matchForInvite:completionHandler:", one_object_then_signed_out as usize),
            (
                "addPlayersToMatch:matchRequest:completionHandler:",
                two_objects_then_signed_out as usize,
            ),
            ("queryActivityWithCompletionHandler:", count_then_signed_out as usize),
            (
                "queryPlayerGroupActivity:withCompletionHandler:",
                group_count_then_signed_out as usize,
            ),
            ("cancel", stubs::return_nothing as usize),
            ("cancelInviteToPlayer:", stubs::ignore_object as usize),
            ("cancelPendingInviteToPlayer:", stubs::ignore_object as usize),
            ("finishMatchmakingForMatch:", stubs::ignore_object as usize),
            ("stopBrowsingForNearbyPlayers", stubs::return_nothing as usize),
        ],
    );

    let challenge = define_class("GKChallenge", "NSObject", 8);
    class_methods(
        challenge,
        &[(
            "loadReceivedChallengesWithCompletionHandler:",
            class_signed_out as usize,
        )],
    );
    methods(
        challenge,
        &[
            ("issuingPlayerID", gone_player_id as usize),
            ("receivingPlayerID", gone_player_id as usize),
            ("issuingPlayer", issuing_player as usize),
            ("receivingPlayer", stubs::return_nil as usize),
            ("state", zero_state as usize),
            ("issueDate", stubs::return_nil as usize),
            ("completionDate", stubs::return_nil as usize),
            ("message", stubs::return_nil as usize),
            ("decline", stubs::return_nothing as usize),
        ],
    );

    let score_challenge = define_class("GKScoreChallenge", "GKChallenge", 8);
    methods(score_challenge, &[("score", stubs::return_nil as usize)]);

    let achievement_challenge = define_class("GKAchievementChallenge", "GKChallenge", 8);
    methods(achievement_challenge, &[("achievement", stubs::return_nil as usize)]);

    let event_handler = define_class("GKChallengeEventHandler", "NSObject", 8);
    class_methods(event_handler, &[("challengeEventHandler", challenge_handler as usize)]);
    methods(
        event_handler,
        &[
            ("delegate", handler_delegate as usize),
            ("setDelegate:", handler_set_delegate as usize),
        ],
    );

    let turn_based = define_class("GKTurnBasedMatch", "NSObject", 8);
    class_methods(
        turn_based,
        &[
            ("loadMatchesWithCompletionHandler:", class_signed_out as usize),
            (
                "findMatchForRequest:withCompletionHandler:",
                class_one_object_then_signed_out as usize,
            ),
            (
                "loadMatchWithID:withCompletionHandler:",
                class_one_object_then_signed_out as usize,
            ),
        ],
    );
    methods(
        turn_based,
        &[
            ("matchID", stubs::return_nil as usize),
            ("participants", stubs::return_nil as usize),
            ("currentParticipant", stubs::return_nil as usize),
            ("matchData", stubs::return_nil as usize),
            ("message", stubs::return_nil as usize),
            ("creationDate", stubs::return_nil as usize),
            ("status", zero_state as usize),
            ("loadMatchDataWithCompletionHandler:", nothing_then_error as usize),
            ("removeWithCompletionHandler:", error_only as usize),
            (
                "endMatchInTurnWithMatchData:completionHandler:",
                end_match_in_turn as usize,
            ),
            (
                "saveCurrentTurnWithMatchData:completionHandler:",
                end_match_in_turn as usize,
            ),
            (
                "endTurnWithNextParticipant:matchData:completionHandler:",
                end_turn as usize,
            ),
            (
                "endTurnWithNextParticipants:turnTimeout:matchData:completionHandler:",
                end_turn_with_timeout as usize,
            ),
            (
                "participantQuitInTurnWithOutcome:nextParticipant:matchData:completionHandler:",
                quit_in_turn as usize,
            ),
            (
                "participantQuitOutOfTurnWithOutcome:withCompletionHandler:",
                quit_out_of_turn as usize,
            ),
        ],
    );

    let turn_handler = define_class("GKTurnBasedEventHandler", "NSObject", 8);
    class_methods(
        turn_handler,
        &[("sharedTurnBasedEventHandler", turn_based_event_handler as usize)],
    );
    methods(
        turn_handler,
        &[
            ("delegate", handler_delegate as usize),
            ("setDelegate:", handler_set_delegate as usize),
        ],
    );

    let participant = define_class("GKTurnBasedParticipant", "NSObject", 8);
    methods(
        participant,
        &[
            ("playerID", stubs::return_nil as usize),
            ("player", stubs::return_nil as usize),
            ("lastTurnDate", stubs::return_nil as usize),
            ("timeoutDate", stubs::return_nil as usize),
            ("status", zero_state as usize),
            ("matchOutcome", participant_outcome as usize),
            ("setMatchOutcome:", participant_set_outcome as usize),
        ],
    );
}

define_property!(request_min, request_set_min, "minPlayers", isize, DEFAULT_MIN_PLAYERS);
define_property!(request_max, request_set_max, "maxPlayers", isize, DEFAULT_MAX_PLAYERS);
define_property!(request_default, request_set_default, "defaultNumberOfPlayers", isize, 0);
define_property!(
    request_group,
    request_set_group,
    "playerGroup",
    isize,
    DEFAULT_PLAYER_GROUP
);
define_property!(
    request_attributes,
    request_set_attributes,
    "playerAttributes",
    isize,
    ALL_ATTRIBUTES
);
define_property!(request_invitees, request_set_invitees, "playersToInvite", assign, 0);
define_property!(request_recipients, request_set_recipients, "recipients", assign, 0);
define_property!(request_message, request_set_message, "inviteMessage", assign, 0);
define_property!(invite_handler, set_invite_handler_raw, "inviteHandler", assign, 0);
define_property!(handler_delegate, handler_set_delegate, "delegate", assign, 0);
define_property!(participant_outcome, participant_set_outcome, "matchOutcome", isize, 0);

extern "C" fn class_maximum_players(_: Class, _: Sel, kind: usize) -> usize {
    if kind < MATCH_TYPES {
        MOST_PLAYERS
    } else {
        0
    }
}

extern "C" fn issuing_player(_: Id, _: Sel) -> Id {
    super::kept_values::empty_player()
}

extern "C" fn gone_player_id(_: Id, _: Sel) -> Id {
    string::hand_out(super::GONE_PLAYER_ID)
}

extern "C" fn shared_matchmaker(_: Class, _: Sel) -> Id {
    static SHARED: OnceLock<Id> = OnceLock::new();
    *SHARED.get_or_init(|| runtime::alloc_instance(runtime::class_named("GKMatchmaker")))
}

extern "C" fn set_invite_handler(this: Id, selector: Sel, handler: usize) {
    // Kept, never called: no invitations can arrive. A copy property: the
    // handler it replaces is let go of.
    let handler = if handler != 0 {
        mach::block_copy(handler as *mut _) as usize
    } else {
        0
    };
    let old = invite_handler(this, selector);
    set_invite_handler_raw(this, selector, handler);
    release_block(old);
}

extern "C" fn challenge_handler(_: Class, _: Sel) -> Id {
    static SHARED: OnceLock<Id> = OnceLock::new();
    *SHARED.get_or_init(|| runtime::alloc_instance(runtime::class_named("GKChallengeEventHandler")))
}

extern "C" fn turn_based_event_handler(_: Class, _: Sel) -> Id {
    static SHARED: OnceLock<Id> = OnceLock::new();
    *SHARED.get_or_init(|| runtime::alloc_instance(runtime::class_named("GKTurnBasedEventHandler")))
}

/// Turn changes can't reach Game Center: the handler hears the player isn't
/// signed in (its only argument is the error).
extern "C" fn end_match_in_turn(_this: Id, _: Sel, _data: Id, handler: usize) {
    answer_later(handler, [not_signed_in_error(), 0, 0]);
}

extern "C" fn end_turn(_this: Id, _: Sel, _next: Id, _data: Id, handler: usize) {
    answer_later(handler, [not_signed_in_error(), 0, 0]);
}

extern "C" fn end_turn_with_timeout(_this: Id, _: Sel, _next: Id, _timeout: f64, _data: Id, handler: usize) {
    answer_later(handler, [not_signed_in_error(), 0, 0]);
}

extern "C" fn quit_in_turn(_this: Id, _: Sel, _outcome: isize, _next: Id, _data: Id, handler: usize) {
    answer_later(handler, [not_signed_in_error(), 0, 0]);
}

extern "C" fn quit_out_of_turn(_this: Id, _: Sel, _outcome: isize, handler: usize) {
    answer_later(handler, [not_signed_in_error(), 0, 0]);
}
