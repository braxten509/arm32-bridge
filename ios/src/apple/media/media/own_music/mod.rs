//! The player's own music: the songs on the phone as an iPhone's library, its queries, picker and players.
//!
//! Used by `apple::register`, after the classes of MediaPlayer are there. Uses the phone service "music"
//! (`IosOwnMusic.kt`) through `services::phone_services`; its methods go over those of a phone without music.
//!
//! Where there is no phone nothing here is registered. A game whose player said no finds no songs.
//!
//! Main parts, in order: the parts, `register`, whether the game may read, and the notifications.

mod items;
mod picker;
mod player;
mod query;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Once;

use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::services::phone_services::{self, permission, News};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::linked_sdk::built_with_sdk_at_least;

/// The phone service that reads the music.
const SERVICE: &str = "music";
/// `MPMediaLibraryAuthorizationStatus`.
const NOT_DETERMINED: usize = 0;
const DENIED: usize = 1;
const AUTHORIZED: usize = 3;
const REASON: &str = "NSAppleMusicUsageDescription";
/// The first system that ends a game which reads the library without saying why.
const REASON_NEEDED_SINCE: u32 = 10;
const CHANGED: &str = "MPMediaLibraryDidChangeNotification";

/// Whether the game asked to hear of changes to the library, and how often.
static WATCHERS: AtomicUsize = AtomicUsize::new(0);

/// Puts the phone's music behind MediaPlayer's classes.
pub fn register() {
    if !phone_services::offers(SERVICE) {
        return;
    }
    let library = runtime::class_named("MPMediaLibrary");
    class_methods(
        library,
        &[
            ("authorizationStatus", authorization_status as usize),
            ("requestAuthorization:", request_authorization as usize),
        ],
    );
    methods(
        library,
        &[
            ("lastModifiedDate", last_modified as usize),
            ("beginGeneratingLibraryChangeNotifications", watch as usize),
            ("endGeneratingLibraryChangeNotifications", stop_watching as usize),
        ],
    );
    items::register();
    query::register();
    picker::register();
    player::register();
    // A game makes these again and again.
    for name in [
        "MPMediaQuery",
        "MPMediaQuerySection",
        "MPMediaItemCollection",
        "MPMediaPlaylist",
    ] {
        sweeper::sweep_releasing_class(runtime::class_named(name), |_| {});
    }
}

/// The game's own reason for reading the library; empty when it gives none.
fn reason() -> String {
    let pool = counted::pool_mark();
    let program = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let info = runtime::send(program, "infoDictionary", &[]);
    let reason = match collections::dictionary_named(info, REASON) {
        0 => String::new(),
        text => string::get(text),
    };
    counted::pool_drain(pool);
    reason
}

/// Whether the game may put the question at all: newer games must say why.
fn may_ask() -> bool {
    !built_with_sdk_at_least(REASON_NEEDED_SINCE) || !reason().is_empty()
}

fn status() -> usize {
    if !may_ask() {
        return DENIED;
    }
    match permission::state(SERVICE) {
        permission::State::NotAsked => NOT_DETERMINED,
        permission::State::Allowed => AUTHORIZED,
        permission::State::Refused | permission::State::RefusedForGood => DENIED,
    }
}

/// Asks the player once; `then` hears whether the game may read the library.
fn ask(then: impl FnOnce(bool) + Send + 'static) {
    if !may_ask() {
        return then(false);
    }
    let pool = counted::pool_mark();
    let title = format!("“{}” Would Like to Access Your Media Library", permission::game_name());
    counted::pool_drain(pool);
    let question = permission::Question {
        title,
        message: reason(),
    };
    permission::request_explained(SERVICE, question, then);
}

/// Whether the library can be read now. A game that never asked has the question put up, as an iPhone
/// does, and finds nothing until it is answered.
fn may_read() -> bool {
    match status() {
        AUTHORIZED => true,
        NOT_DETERMINED => {
            run_loop::later::later(|| {
                ask(|allowed| {
                    if allowed {
                        changed();
                    }
                });
            });
            false
        }
        _ => false,
    }
}

/// Posts a notification on the main thread.
fn post(name: &'static str, object: Id) {
    let object = counted::retain(object);
    run_loop::later::later(move || {
        let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
        runtime::send(
            center,
            "postNotificationName:object:",
            &[string::hand_out(name), object],
        );
        counted::release(object);
    });
}

fn library() -> Id {
    runtime::send(runtime::class_named("MPMediaLibrary"), "defaultMediaLibrary", &[])
}

/// The songs on the phone are not what they were.
fn changed() {
    items::forget_all();
    if WATCHERS.load(Ordering::Relaxed) > 0 {
        run_loop::later::later(|| post(CHANGED, library()));
    }
}

extern "C" fn authorization_status(_: Class, _: Sel) -> usize {
    status()
}

extern "C" fn request_authorization(_: Class, _: Sel, handler: usize) {
    let Some(done) = DoneBlock::new(handler, &[]) else {
        return;
    };
    ask(move |_| done_blocks::run(0, move || done.give(&[status()])));
}

/// When the newest song came to the phone; 1970 while there is none to see.
extern "C" fn last_modified(_: Id, _: Sel) -> Id {
    let newest = if status() == AUTHORIZED { items::newest() } else { 0.0 };
    let class = runtime::class_named("NSDate");
    let selector = runtime::sel("dateWithTimeIntervalSince1970:");
    let Some(implementation) = runtime::imp_for(class, selector) else {
        return 0;
    };
    let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(implementation) };
    make(class, selector, newest)
}

fn heard(_: &News) {
    changed();
}

extern "C" fn watch(this: Id, _: Sel) {
    static HEARING: Once = Once::new();
    HEARING.call_once(|| phone_services::listen(SERVICE, heard));
    let depth = property_get(this, "notificationDepth").unwrap_or(0);
    property_set(this, "notificationDepth", depth + 1);
    WATCHERS.fetch_add(1, Ordering::Relaxed);
    if status() == AUTHORIZED {
        phone_services::ask(SERVICE, "watch", &[]);
    }
}

extern "C" fn stop_watching(this: Id, _: Sel) {
    let depth = property_get(this, "notificationDepth").unwrap_or(0);
    if depth > 0 {
        property_set(this, "notificationDepth", depth - 1);
        WATCHERS.fetch_sub(1, Ordering::Relaxed);
    }
}
