//! Game Center that lives on this phone only: whether it is switched on, and what its parts share.
//!
//! Used by `crate::loader::start` (through `super::start`, once the game is loaded) and by `super`. The
//! sibling modules lay their methods over the signed-out ones of `super`; switched off, none of them does.
//!
//! Uses `core_data::{collections, string, foundation}`, `services::extras` and `shared::counted`.
//!
//! Main parts, in order: the modules, the switch, `start`, the error numbers, and objects handed to games.

mod access_point;
mod achievements;
mod activities;
mod banner;
mod bundled;
mod entries;
mod identity;
mod leaderboards;
mod matches;
mod pages;
pub(super) mod player;
mod saved_games;
mod scores;
mod screens;
mod store;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;

use crate::apple::core_data::{collections, foundation, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Id};

/// The setting that switches this Game Center on, and its value for on. The Android app sets it.
const SWITCH: &str = "GAME_CENTER";
const SWITCHED_ON: &str = "local";
/// A game's own file: holding "off", it keeps that game signed out.
const GAME_FILE: &str = "Library/Preferences/gamebridge-game-center.txt";

/// `GKErrorCode` values.
pub(super) const CANCELLED: isize = 2;
pub(super) const COMMUNICATIONS_FAILURE: isize = 3;
pub(super) const NOT_AUTHENTICATED: isize = 6;
pub(super) const INVALID_PLAYER: isize = 8;
pub(super) const SCORE_NOT_SET: isize = 9;
pub(super) const INVALID_PARAMETER: isize = 17;
pub(super) const PLAYER_PHOTO_FAILURE: isize = 26;
pub(super) const FRIEND_REQUEST_NOT_AVAILABLE: isize = 103;

static SIGNED_IN: AtomicBool = AtomicBool::new(false);

/// Classes a game makes again and again, or is handed anew each time it asks.
const PASSING_CLASSES: [&str; 8] = [
    "GKAchievement",
    "GKAchievementDescription",
    "GKScore",
    "GKLeaderboard",
    "GKLeaderboardEntry",
    "GKLeaderboardScore",
    "GKLeaderboardSet",
    "GKSavedGame",
];

/// Reads the switch once, and if it is on puts this Game Center in the place of the signed-out one.
pub(super) fn start() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        if std::env::var(SWITCH).ok().as_deref() != Some(SWITCHED_ON) {
            return;
        }
        let own_file = format!("{}/{GAME_FILE}", foundation::home());
        if std::fs::read_to_string(own_file).is_ok_and(|text| text.trim().eq_ignore_ascii_case("off")) {
            crate::log!("Game Center: switched off for this game");
            return;
        }
        SIGNED_IN.store(true, Ordering::SeqCst);
        crate::log!("Game Center: the one on this phone is switched on");
        for name in PASSING_CLASSES {
            sweeper::sweep_releasing_class(runtime::class_named(name), |_| {});
        }
        player::install();
        achievements::install();
        leaderboards::install();
        saved_games::install();
        screens::install();
        access_point::install();
        banner::install();
        activities::install();
        matches::install();
    });
}

/// Whether this game has the Game Center of this phone.
pub(super) fn signed_in() -> bool {
    SIGNED_IN.load(Ordering::SeqCst)
}

/// The error of a request that came before the player signed in, if it did.
pub(super) fn too_early() -> Option<Id> {
    (!player::authenticated()).then(|| failure(NOT_AUTHENTICATED))
}

/// An error of `GKErrorDomain` to hand to a game.
pub(super) fn failure(code: isize) -> Id {
    let words = match code {
        CANCELLED => "The requested operation has been canceled or disabled by the user.",
        COMMUNICATIONS_FAILURE => {
            "The requested operation could not be completed due to an error communicating with the server."
        }
        NOT_AUTHENTICATED => {
            "The requested operation could not be completed because local player has not been authenticated."
        }
        INVALID_PLAYER => "The requested operation could not be completed because the player is not known.",
        SCORE_NOT_SET => "The requested operation could not be completed because the score was not set.",
        INVALID_PARAMETER => "The requested operation could not be completed because of an invalid parameter.",
        _ => "The requested operation could not be completed.",
    };
    counted::autorelease(extras::error_in(super::error_domain(), code, words))
}

/// A new object of one of our classes, which goes with its pool unless somebody keeps it.
pub(super) fn made(class_name: &str) -> Id {
    let object = runtime::send(runtime::class_named(class_name), "alloc", &[]);
    counted::autorelease(runtime::send(object, "init", &[]))
}

pub(super) fn text(words: &str) -> Id {
    string::hand_out(words)
}

/// The words of a text a game gave, or nothing for nil.
pub(super) fn words(object: Id) -> String {
    if object == 0 {
        String::new()
    } else {
        string::get(object)
    }
}

pub(super) fn list(items: &[Id]) -> Id {
    collections::array_autoreleased(items)
}

/// The entries of a list a game gave; none for nil.
pub(super) fn items(object: Id) -> Vec<Id> {
    if object == 0 {
        Vec::new()
    } else {
        collections::array_items(object)
    }
}

/// A date so many seconds after 2001, which goes with its pool unless somebody keeps it.
pub(super) fn date(seconds: f64) -> Id {
    counted::autorelease(extras::date(seconds))
}
