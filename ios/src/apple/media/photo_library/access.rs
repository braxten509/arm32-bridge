//! Whether the game may see or add to the library, and asking the player: `PHPhotoLibrary`'s permission.
//!
//! Used by `super` and its other modules. Uses `services::phone_services::permission`, which keeps the
//! player's answer for each game.
//!
//! An iPhone has two levels: adding alone, which Android lets every app do, and reading and writing, which
//! is Android's permission and may cover only the pictures the player chose ("limited").
//!
//! Main parts, in order: the statuses, `status` and `request`, the question, and `register`.

use super::store;
use crate::apple::core_data::{collections, string};
use crate::apple::services::phone_services::permission::{self, Question, State};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `PHAuthorizationStatus`.
pub(super) const NOT_DETERMINED: isize = 0;
pub(super) const DENIED: isize = 2;
pub(super) const AUTHORIZED: isize = 3;
pub(super) const LIMITED: isize = 4;
/// `PHAccessLevel`.
pub(super) const ADD_ONLY: isize = 1;
pub(super) const READ_WRITE: isize = 2;

const READING: &str = "photos";
const ADDING: &str = "photosadd";

fn of_state(state: State) -> isize {
    match state {
        State::NotAsked => NOT_DETERMINED,
        State::Allowed => AUTHORIZED,
        State::Refused | State::RefusedForGood => DENIED,
    }
}

pub(super) fn status(level: isize) -> isize {
    let reading = permission::state(READING);
    if reading == State::Allowed {
        return match level == READ_WRITE && store::access_is_limited() {
            true => LIMITED,
            false => AUTHORIZED,
        };
    }
    match level {
        ADD_ONLY => of_state(permission::state(ADDING)),
        _ => of_state(reading),
    }
}

/// The status as the calls from before iOS 14 give it, which know nothing of "limited".
pub(super) fn old_status() -> isize {
    match status(READ_WRITE) {
        LIMITED => AUTHORIZED,
        status => status,
    }
}

/// Whether the game may see the library now.
pub(super) fn readable() -> bool {
    matches!(status(READ_WRITE), AUTHORIZED | LIMITED)
}

fn question(level: isize) -> Question {
    let pool = counted::pool_mark();
    let program = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let info = runtime::send(program, "infoDictionary", &[]);
    let reason = |key: &str| match collections::dictionary_named(info, key) {
        0 => None,
        text => Some(string::get(text)),
    };
    let name = permission::game_name();
    let question = match level {
        ADD_ONLY => Question {
            title: format!("“{name}” Would Like to Add to your Photos"),
            message: reason("NSPhotoLibraryAddUsageDescription")
                .or_else(|| reason("NSPhotoLibraryUsageDescription"))
                .unwrap_or_default(),
        },
        _ => Question {
            title: format!("“{name}” Would Like to Access Your Photo Library"),
            message: reason("NSPhotoLibraryUsageDescription").unwrap_or_default(),
        },
    };
    counted::pool_drain(pool);
    question
}

/// Asks the player if nobody did yet; `then` hears the status, here or later on any thread.
pub(super) fn request(level: isize, then: impl FnOnce(isize) + Send + 'static) {
    let known = status(level);
    if known != NOT_DETERMINED {
        return then(known);
    }
    let service = if level == ADD_ONLY { ADDING } else { READING };
    permission::request(service, question(level), move |_| then(status(level)));
}

/// Tells the game's block a status, on another thread as Apple does.
fn answer(level: isize, block: usize, old: bool) {
    let Some(done) = DoneBlock::new(block, &[]) else {
        return;
    };
    request(level, move |status| {
        let status = if old && status == LIMITED { AUTHORIZED } else { status };
        done_blocks::run(0, move || done.give(&[status as Id]));
    });
}

extern "C" fn authorization_status(_: Class, _: Sel) -> isize {
    old_status()
}

extern "C" fn authorization_status_for(_: Class, _: Sel, level: isize) -> isize {
    status(level)
}

extern "C" fn request_authorization(_: Class, _: Sel, block: usize) {
    answer(READ_WRITE, block, true);
}

extern "C" fn request_authorization_for(_: Class, _: Sel, level: isize, block: usize) {
    answer(level, block, false);
}

extern "C" fn choose_more(_: Id, _: Sel, _controller: Id) {
    store::choose_more();
}

/// Tells the block once, after the player chose, the identifiers of what the game now sees besides.
extern "C" fn choose_more_then(_: Id, _: Sel, _controller: Id, block: usize) {
    let Some(done) = DoneBlock::new(block, &[]) else {
        return;
    };
    let tell = move |keys: Vec<String>| {
        done_blocks::run(0, move || {
            let chosen: Vec<Id> = keys
                .iter()
                .map(|key| string::hand_out(&store::identifier_of(key)))
                .collect();
            done.give(&[collections::array_autoreleased(&chosen)]);
        });
    };
    // Only a game that sees some pictures has more to choose.
    match status(READ_WRITE) {
        LIMITED => store::choose_more_then(tell),
        _ => tell(Vec::new()),
    }
}

pub(super) fn register() {
    let library = runtime::class_named("PHPhotoLibrary");
    class_methods(
        library,
        &[
            ("authorizationStatus", authorization_status as usize),
            ("authorizationStatusForAccessLevel:", authorization_status_for as usize),
            ("requestAuthorization:", request_authorization as usize),
            (
                "requestAuthorizationForAccessLevel:handler:",
                request_authorization_for as usize,
            ),
        ],
    );
    methods(
        library,
        &[
            ("presentLimitedLibraryPickerFromViewController:", choose_more as usize),
            (
                "presentLimitedLibraryPickerFromViewController:completionHandler:",
                choose_more_then as usize,
            ),
        ],
    );
}
