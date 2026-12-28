//! Game Center (GameKit) stand-ins answering as an offline iPhone.
//!
//! Used by `crate::apple::register` and `super::app` (re-invoking `authenticateHandler` when
//! returning to the foreground). The local player is never signed in and requests fail with
//! `GKErrorDomain` errors so games continue cleanly offline.
//!
//! Uses `super::extras`, `crate::apple::media::media`, `crate::apple::shared::counted`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, `crate::fw::{runloop, string}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations and re-exports, error-code constants,
//! `register`, shared error/callback helpers, and common offline completion stubs.

mod activities;
mod answered_at_once;
mod kept_values;
mod local;
mod matches;
mod missing_methods;
mod newer_leaderboards;
mod player;
mod screens;
mod voice;

#[cfg(feature = "own_tests")]
mod game_center_tests;

use std::sync::{Mutex, OnceLock};

use super::extras;
use crate::apple::core_data::run_loop::{post, Work};
use crate::apple::core_data::string;
use crate::apple::media::media;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Tell;
use crate::apple::shared::described::Kind::Copied;
use crate::apple::shared::described::Told::{Failure, Whole};
use crate::apple::shared::described::{self, Described, BARE};
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::apple_system::mach;
use crate::loader::symbols::{leak, Registry};

pub use player::ask_authenticate_handler_again;

/// `GKErrorCommunicationsFailure`.
pub(super) const COMMUNICATIONS_FAILURE: isize = 3;
/// `GKErrorNotAuthenticated`.
const NOT_AUTHENTICATED: isize = 6;
/// What iOS gives for the old player number where there is no player to name.
const GONE_PLAYER_ID: &str = "playerID is no longer available";
/// The numbers a player nobody signed in as has; an iPhone gives such a player numbers too, not nil.
pub(in crate::apple::services) const UNSIGNED_GAME_PLAYER_ID: &str =
    "8306CB1151920B7C94AE358D98F6A8279D0E6BED09364326EDA591694BD15F25";
pub(in crate::apple::services) const UNSIGNED_TEAM_PLAYER_ID: &str =
    "AA3328D4850780BEA3ECF2A440C3EB407A8745E1603862B6560C544CCB0D8682";
const SELF_NAMED_CONSTANTS: &[&str] = &[
    "GKPlayerAuthenticationDidChangeNotificationName",
    "GKPlayerDidChangeNotificationName",
    "GKVoiceChatServiceErrorDomain",
];

/// A saved game. Signed out there are none, so a game only ever makes an empty one.
const SAVED_GAMES: &[Described] = &[Described {
    name: "GKSavedGame",
    properties: &[("name", Copied), ("deviceName", Copied), ("modificationDate", Copied)],
    of_object: &[(
        "loadDataWithCompletionHandler:",
        Tell(
            0,
            &[
                Whole(0),
                Failure(
                    "GKErrorDomain",
                    NOT_AUTHENTICATED,
                    "The local player has not been authenticated.",
                ),
            ],
        ),
    )],
    ..BARE
}];

/// Switches to the Game Center of this phone, if it is wanted. Called once the game is loaded, before
/// any of its code runs; the signed-out answers stay when it is not.
pub fn start() {
    local::start();
}

/// Registers GameKit string constants and all classes across player, screen, match, and voice modules.
pub fn register(registry: &mut Registry) {
    registry.data("GKErrorDomain", leak(error_domain()));
    registry.data(
        "GKSessionErrorDomain",
        leak(string::make("com.apple.gamekit.GKSessionErrorDomain")),
    );
    for name in SELF_NAMED_CONSTANTS {
        registry.data(name, leak(string::make(name)));
    }
    player::register();
    kept_values::register();
    answered_at_once::register();
    described::describe(SAVED_GAMES);
    newer_leaderboards::register();
    activities::register();
    screens::register();
    matches::register();
    voice::register();
    missing_methods::register();
}

/// Returns the exported `GKErrorDomain` string used by every Game Center error.
pub(super) fn error_domain() -> Id {
    static DOMAIN: OnceLock<Id> = OnceLock::new();
    *DOMAIN.get_or_init(|| string::make("GKErrorDomain"))
}

pub(super) fn offline_error() -> Id {
    counted::autorelease(extras::error_in(
        error_domain(),
        COMMUNICATIONS_FAILURE,
        "The requested operation could not be completed because Game Center is not available.",
    ))
}

pub(super) fn not_signed_in_error() -> Id {
    counted::autorelease(extras::error_in(
        error_domain(),
        NOT_AUTHENTICATED,
        "The requested operation could not be completed because local player has not been authenticated.",
    ))
}

/// Queues a GameKit completion block on the main run loop with up to four object arguments.
///
/// Blocks taking fewer parameters ignore trailing arguments under the C ABI.
pub(super) fn answer_later<const COUNT: usize>(handler: usize, given: [Id; COUNT]) {
    if handler == 0 {
        return;
    }
    let mut arguments = [0; 4];
    arguments[..COUNT].copy_from_slice(&given);
    // Errors and nothing else: each is held until the handler has had it.
    for object in given.into_iter().filter(|&object| object != 0) {
        counted::keep(object);
    }
    let handler = mach::block_copy(handler as *mut _) as usize;
    static PENDING: Mutex<Vec<(usize, [Id; 4])>> = Mutex::new(Vec::new());
    PENDING.lock().unwrap().push((handler, arguments));
    let block = media::make_callback(handler, |handler| {
        let arguments = {
            let mut pending = PENDING.lock().unwrap();
            let index = pending
                .iter()
                .position(|(stored, _)| *stored == handler)
                .expect("pending Game Center answer");
            pending.remove(index).1
        };
        let header = handler as *const mach::BlockHeader;
        let invoke: extern "C" fn(usize, Id, Id, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(handler, arguments[0], arguments[1], arguments[2], arguments[3]);
        for object in arguments.into_iter().filter(|&object| object != 0) {
            counted::release(object);
        }
        // The answer's own copy goes once it has run.
        release_block(handler);
    });
    post(Work::Block(block));
}

/// Gives up one reference to `block` if there is one.
pub(super) fn release_block(block: usize) {
    mach::block_release(block as *mut mach::BlockHeader);
}

/// Completion handler receiving only an offline error.
pub(super) extern "C" fn error_only(_this: Id, _: Sel, handler: usize) {
    answer_later(handler, [offline_error(), 0, 0]);
}

/// Completion handler receiving `(nil, offline_error)`.
pub(super) extern "C" fn nothing_then_error(_this: Id, _: Sel, handler: usize) {
    answer_later(handler, [0, offline_error(), 0]);
}

pub(super) extern "C" fn class_nothing_then_error(_: Class, _: Sel, handler: usize) {
    answer_later(handler, [0, offline_error(), 0]);
}

pub(super) extern "C" fn class_error_only(_: Class, _: Sel, handler: usize) {
    answer_later(handler, [offline_error(), 0, 0]);
}

/// Class report helper for `+reportAchievements:withCompletionHandler:` and `+reportScores:...`.
pub(super) extern "C" fn class_report_error_only(_: Class, _: Sel, _items: Id, handler: usize) {
    answer_later(handler, [offline_error(), 0, 0]);
}

/// Like `class_report_error_only`, for reports that also name the challenges they count for.
pub(super) extern "C" fn class_two_lists_error_only(_: Class, _: Sel, _items: Id, _challenges: Id, handler: usize) {
    answer_later(handler, [offline_error(), 0, 0]);
}

/// Completion handler for `+loadCategoriesWithCompletionHandler:` (`(nil, nil, error)`).
pub(super) extern "C" fn class_two_nothings_then_error(_: Class, _: Sel, handler: usize) {
    answer_later(handler, [0, 0, offline_error()]);
}

/// Matchmaking completion stubs failing immediately because the local player is signed out.
pub(super) extern "C" fn one_object_then_signed_out(_this: Id, _: Sel, _request: Id, handler: usize) {
    answer_later(handler, [0, not_signed_in_error(), 0]);
}

pub(super) extern "C" fn two_objects_then_signed_out(_this: Id, _: Sel, _first: Id, _second: Id, handler: usize) {
    answer_later(handler, [not_signed_in_error(), 0, 0]);
}

pub(super) extern "C" fn count_then_signed_out(_this: Id, _: Sel, handler: usize) {
    answer_later(handler, [0, not_signed_in_error(), 0]);
}

pub(super) extern "C" fn group_count_then_signed_out(_this: Id, _: Sel, _group: usize, handler: usize) {
    answer_later(handler, [0, not_signed_in_error(), 0]);
}

pub(super) extern "C" fn class_one_object_then_signed_out(_: Class, _: Sel, _request: Id, handler: usize) {
    answer_later(handler, [0, not_signed_in_error(), 0]);
}

pub(super) extern "C" fn class_signed_out(_: Class, _: Sel, handler: usize) {
    answer_later(handler, [0, not_signed_in_error(), 0]);
}

pub(super) extern "C" fn zero_state(_this: Id, _: Sel) -> isize {
    0
}

pub(super) extern "C" fn ignore_two(_this: Id, _: Sel, _first: Id, _second: Id) {}

pub(super) extern "C" fn ignore_u64(_this: Id, _: Sel, _value: u64) {}
