//! Game Center view controllers and notification banners.
//!
//! Used by `super::register`. Presented Game Center screens immediately tell their delegates
//! they were closed or cancelled, matching an offline iPhone after the player dismisses them.
//!
//! Uses `super::{answer_later, ignore_two}`, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::fw::{controls, string}`.
//!
//! Main parts, in order: default property constants, `register`, shared property accessors,
//! screen dismissal helpers, and notification banner handlers.

use super::{answer_later, ignore_two};
use crate::apple::core_data::string;
use crate::apple::screens::controls;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_held};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DEFAULT_TIME_SCOPE_ALL_TIME: isize = 2;
const DEFAULT_SHOW_EXISTING_MATCHES: bool = true;
const MAX_FRIEND_REQUEST_RECIPIENTS: usize = 1;

/// Registers Game Center navigation controllers and `GKNotificationBanner`.
pub(super) fn register() {
    let game_center = define_class("GKGameCenterViewController", "UINavigationController", 8);
    methods(
        game_center,
        &[
            ("gameCenterDelegate", game_center_delegate as usize),
            ("setGameCenterDelegate:", game_center_set_delegate as usize),
            ("viewState", view_state as usize),
            ("setViewState:", set_view_state as usize),
            ("leaderboardTimeScope", time_scope as usize),
            ("setLeaderboardTimeScope:", set_time_scope as usize),
            ("leaderboardCategory", category as usize),
            ("setLeaderboardCategory:", set_category as usize),
            ("leaderboardIdentifier", category as usize),
            ("setLeaderboardIdentifier:", set_category as usize),
            ("initWithState:", init_with_state as usize),
            ("initWithAchievementID:", init_with_achievement as usize),
            ("initWithLeaderboardID:playerScope:timeScope:", init_with_board as usize),
            ("initWithLeaderboardSetID:", init_with_board_set as usize),
            ("initWithPlayer:", init_with_player as usize),
            ("gamebridgeAnswerShown", game_center_answer_shown as usize),
        ],
    );

    let achievements = define_class("GKAchievementViewController", "GKGameCenterViewController", 8);
    methods(
        achievements,
        &[
            ("achievementDelegate", achievements_delegate as usize),
            ("setAchievementDelegate:", achievements_set_delegate as usize),
            ("gamebridgeAnswerShown", achievements_answer_shown as usize),
        ],
    );

    let leaderboards = define_class("GKLeaderboardViewController", "GKGameCenterViewController", 8);
    methods(
        leaderboards,
        &[
            ("leaderboardDelegate", leaderboard_delegate as usize),
            ("setLeaderboardDelegate:", leaderboard_set_delegate as usize),
            ("timeScope", time_scope as usize),
            ("setTimeScope:", set_time_scope as usize),
            ("category", category as usize),
            ("setCategory:", set_category as usize),
            ("gamebridgeAnswerShown", leaderboard_answer_shown as usize),
        ],
    );

    let friend_request = define_class("GKFriendRequestComposeViewController", "UINavigationController", 8);
    class_methods(
        friend_request,
        &[("maxNumberOfRecipients", class_max_recipients as usize)],
    );
    methods(
        friend_request,
        &[
            ("composeViewDelegate", compose_delegate as usize),
            ("setComposeViewDelegate:", compose_set_delegate as usize),
            ("setMessage:", stubs::ignore_object as usize),
            ("addRecipientsWithEmailAddresses:", stubs::ignore_object as usize),
            ("addRecipientsWithPlayerIDs:", stubs::ignore_object as usize),
            ("addRecipientPlayers:", stubs::ignore_object as usize),
            ("gamebridgeAnswerShown", friend_request_answer_shown as usize),
        ],
    );

    let matchmaker_screen = define_class("GKMatchmakerViewController", "UINavigationController", 8);
    methods(
        matchmaker_screen,
        &[
            ("initWithMatchRequest:", matchmaker_init_with_request as usize),
            ("initWithInvite:", matchmaker_init_with_request as usize),
            ("matchmakerDelegate", matchmaker_delegate as usize),
            ("setMatchmakerDelegate:", matchmaker_set_delegate as usize),
            ("matchRequest", match_request as usize),
            ("setHosted:", stubs::ignore_bool as usize),
            ("isHosted", stubs::return_false as usize),
            ("addPlayersToMatch:", stubs::ignore_object as usize),
            ("setHostedPlayer:connected:", ignore_two as usize),
            ("gamebridgeAnswerShown", matchmaker_answer_shown as usize),
        ],
    );
    let _ = set_match_request;

    let turn_screen = define_class("GKTurnBasedMatchmakerViewController", "UINavigationController", 8);
    methods(
        turn_screen,
        &[
            ("initWithMatchRequest:", matchmaker_init_with_request as usize),
            ("turnBasedMatchmakerDelegate", turn_matchmaker_delegate as usize),
            ("setTurnBasedMatchmakerDelegate:", turn_matchmaker_set_delegate as usize),
            ("showExistingMatches", show_existing_matches as usize),
            ("setShowExistingMatches:", set_show_existing_matches as usize),
            ("gamebridgeAnswerShown", turn_matchmaker_answer_shown as usize),
        ],
    );

    let banner = define_class("GKNotificationBanner", "NSObject", 8);
    class_methods(
        banner,
        &[
            ("showBannerWithTitle:message:completionHandler:", banner_show as usize),
            (
                "showBannerWithTitle:message:duration:completionHandler:",
                banner_show_duration as usize,
            ),
        ],
    );
}

define_property!(
    game_center_delegate,
    game_center_set_delegate,
    "gameCenterDelegate",
    assign,
    0
);
define_property!(
    achievements_delegate,
    achievements_set_delegate,
    "achievementDelegate",
    assign,
    0
);
define_property!(
    leaderboard_delegate,
    leaderboard_set_delegate,
    "leaderboardDelegate",
    assign,
    0
);
define_property!(
    matchmaker_delegate,
    matchmaker_set_delegate,
    "matchmakerDelegate",
    assign,
    0
);
define_property!(compose_delegate, compose_set_delegate, "composeViewDelegate", assign, 0);
define_property!(
    turn_matchmaker_delegate,
    turn_matchmaker_set_delegate,
    "turnBasedMatchmakerDelegate",
    assign,
    0
);
define_property!(category, set_category, "category", copy, 0);
define_property!(match_request, set_match_request, "matchRequest", assign, 0);
define_property!(view_state, set_view_state, "viewState", isize, 0);
define_property!(
    time_scope,
    set_time_scope,
    "timeScope",
    isize,
    DEFAULT_TIME_SCOPE_ALL_TIME
);
define_property!(
    show_existing_matches,
    set_show_existing_matches,
    "showExistingMatches",
    bool,
    DEFAULT_SHOW_EXISTING_MATCHES
);

// The older states a new screen starts on: `GKGameCenterViewControllerState`.
const LEADERBOARDS_STATE: isize = 0;
const ACHIEVEMENTS_STATE: isize = 1;
const PROFILE_STATE: isize = 3;

extern "C" fn init_with_state(this: Id, _: Sel, state: isize) -> Id {
    set_view_state(this, runtime::sel("setViewState:"), state);
    this
}

fn init_on(this: Id, state: isize, key: &'static str, name: Id) -> Id {
    set_view_state(this, runtime::sel("setViewState:"), state);
    property_set_held(this, key, name);
    this
}

extern "C" fn init_with_achievement(this: Id, _: Sel, identifier: Id) -> Id {
    init_on(this, ACHIEVEMENTS_STATE, "achievementID", identifier)
}

extern "C" fn init_with_board(this: Id, _: Sel, identifier: Id, _players: isize, scope: isize) -> Id {
    set_time_scope(this, runtime::sel("setTimeScope:"), scope);
    init_on(this, LEADERBOARDS_STATE, "category", identifier)
}

extern "C" fn init_with_board_set(this: Id, _: Sel, identifier: Id) -> Id {
    init_on(this, LEADERBOARDS_STATE, "leaderboardSetID", identifier)
}

extern "C" fn init_with_player(this: Id, _: Sel, _player: Id) -> Id {
    set_view_state(this, runtime::sel("setViewState:"), PROFILE_STATE);
    this
}

/// Notifies a presented Game Center screen's delegate that the screen closed.
fn finish_screen(this: Id, delegate_key: &'static str, message: &str) {
    crate::log!("Game Center screen shown: not available here, telling the game it was closed");
    let delegate = property_get(this, delegate_key).unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, message) {
        runtime::send(delegate, message, &[this]);
    }
}

extern "C" fn game_center_answer_shown(this: Id, _: Sel) {
    finish_screen(this, "gameCenterDelegate", "gameCenterViewControllerDidFinish:");
}

extern "C" fn achievements_answer_shown(this: Id, _: Sel) {
    finish_screen(this, "achievementDelegate", "achievementViewControllerDidFinish:");
}

extern "C" fn leaderboard_answer_shown(this: Id, _: Sel) {
    finish_screen(this, "leaderboardDelegate", "leaderboardViewControllerDidFinish:");
}

extern "C" fn friend_request_answer_shown(this: Id, _: Sel) {
    finish_screen(
        this,
        "composeViewDelegate",
        "friendRequestComposeViewControllerDidFinish:",
    );
}

/// The matchmaker screen is cancelled (its delegate must handle that one).
extern "C" fn matchmaker_answer_shown(this: Id, _: Sel) {
    finish_screen(this, "matchmakerDelegate", "matchmakerViewControllerWasCancelled:");
}

/// The turn-based matchmaker screen is cancelled once shown.
extern "C" fn turn_matchmaker_answer_shown(this: Id, _: Sel) {
    finish_screen(
        this,
        "turnBasedMatchmakerDelegate",
        "turnBasedMatchmakerViewControllerWasCancelled:",
    );
}

extern "C" fn matchmaker_init_with_request(this: Id, _: Sel, request: Id) -> Id {
    property_set_held(this, "matchRequest", request);
    this
}

extern "C" fn class_max_recipients(_: Class, _: Sel) -> usize {
    MAX_FRIEND_REQUEST_RECIPIENTS
}

/// Completes a `GKNotificationBanner` immediately without drawing it.
extern "C" fn banner_show(_: Class, _: Sel, title: Id, message: Id, handler: usize) {
    controls::not_drawn(&format!(
        "Game Center banner \"{}\" / \"{}\"",
        string::describe(title),
        string::describe(message)
    ));
    answer_later(handler, [0, 0, 0]);
}

extern "C" fn banner_show_duration(
    class: Class,
    selector: Sel,
    title: Id,
    message: Id,
    _duration: f64,
    handler: usize,
) {
    banner_show(class, selector, title, message, handler);
}
