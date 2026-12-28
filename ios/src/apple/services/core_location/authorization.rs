//! Whether the game may know where the player is, and asking them.
//!
//! Used by the parts of `super`. Uses `phone_services` (and its `permission` question) and `super::tracking`,
//! which tells the managers. Android's "while in use" is all there is: asking for "always" gives that.
//!
//! Main parts, in order: statuses, what is remembered, `status`, `services_on`, `precise`, asking, the game's
//! purpose texts, and `changed`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use super::{has_phone, tracking, SERVICE};
use crate::apple::core_data::{collections, string};
use crate::apple::services::phone_services::{self, permission};
use crate::apple_objects::runtime;

// `CLAuthorizationStatus`.
pub(super) const NOT_DETERMINED: isize = 0;
pub(super) const DENIED: isize = 2;
pub(super) const ALWAYS: isize = 3;
pub(super) const WHEN_IN_USE: isize = 4;
/// `CLAccuracyAuthorization`.
pub(super) const FULL_ACCURACY: isize = 0;
pub(super) const REDUCED_ACCURACY: isize = 1;

const WHEN_IN_USE_KEYS: [&str; 3] = [
    "NSLocationWhenInUseUsageDescription",
    "NSLocationAlwaysAndWhenInUseUsageDescription",
    "NSLocationUsageDescription",
];
const ALWAYS_KEYS: [&str; 3] = [
    "NSLocationAlwaysAndWhenInUseUsageDescription",
    "NSLocationAlwaysUsageDescription",
    "NSLocationUsageDescription",
];

/// What the phone said last: asking it every time a game polls would cost a call into Java.
#[derive(Clone, Copy)]
struct Phone {
    status: isize,
    on: bool,
    precise: bool,
}

static KNOWN: Mutex<Option<Phone>> = Mutex::new(None);
/// The game asked without saying why, so it is refused.
static UNEXPLAINED: AtomicBool = AtomicBool::new(false);

fn says_yes(command: &str) -> bool {
    phone_services::ask_now(SERVICE, command, &[]).as_deref() == Some("1")
}

fn phone() -> Phone {
    if let Some(known) = *KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) {
        return known;
    }
    let on = says_yes("on");
    let status = match permission::state(SERVICE) {
        _ if !on => DENIED,
        permission::State::Allowed => WHEN_IN_USE,
        permission::State::NotAsked if !UNEXPLAINED.load(Ordering::Relaxed) => NOT_DETERMINED,
        _ => DENIED,
    };
    let phone = Phone {
        status,
        on,
        precise: says_yes("precise"),
    };
    *KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(phone);
    phone
}

/// The game's `CLAuthorizationStatus`.
pub(super) fn status() -> isize {
    if has_phone() {
        phone().status
    } else {
        DENIED
    }
}

pub(super) fn allowed() -> bool {
    matches!(status(), WHEN_IN_USE | ALWAYS)
}

/// Whether location is switched on for the whole phone.
pub(super) fn services_on() -> bool {
    has_phone() && phone().on
}

/// The game's `CLAccuracyAuthorization`.
pub(super) fn accuracy() -> isize {
    match status() {
        _ if !has_phone() => FULL_ACCURACY,
        WHEN_IN_USE if phone().precise => FULL_ACCURACY,
        DENIED => FULL_ACCURACY,
        _ => REDUCED_ACCURACY,
    }
}

/// The words the game gives under this key of its `Info.plist`, or nothing.
pub fn info_text(key: &str) -> String {
    let program = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let info = runtime::send(program, "infoDictionary", &[]);
    match collections::dictionary_named(info, key) {
        0 => String::new(),
        text => string::get(text),
    }
}

fn purpose(keys: &[&str]) -> Option<String> {
    keys.iter().map(|key| info_text(key)).find(|text| !text.is_empty())
}

/// Asks the player, once for this game, if nobody has; `always` is for "also in the background".
pub(super) fn ask(always: bool) {
    if status() != NOT_DETERMINED {
        return;
    }
    let keys = if always { ALWAYS_KEYS } else { WHEN_IN_USE_KEYS };
    let Some(reason) = purpose(&keys) else {
        if always && purpose(&WHEN_IN_USE_KEYS).is_some() {
            crate::log!("location: asked for \"always\" without its purpose text, so nothing is asked");
            return;
        }
        crate::log!("location: the game gives no purpose text in its Info.plist, so it is refused");
        UNEXPLAINED.store(true, Ordering::Relaxed);
        return changed();
    };
    let question = permission::Question {
        title: format!("Allow “{}” to use your location?", permission::game_name()),
        message: reason,
    };
    permission::request_explained(SERVICE, question, |allowed| {
        if allowed {
            keep_precision();
        }
        changed();
    });
}

/// Keeps, for this game alone, whether the exact place was given with its yes: Android's grant is the app's.
fn keep_precision() {
    let exact = phone_services::ask_now("location_precise", "allowed", &[]).as_deref() == Some("1");
    phone_services::ask_now("location_precise", "keep", &[if exact { "yes" } else { "no" }]);
}

/// The phone's answer may be another now: it is asked again and the game is told what changed.
pub(super) fn changed() {
    let before = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    if before.is_some_and(|known| known.precise) && accuracy() == REDUCED_ACCURACY {
        tracking::forget_fix();
    }
    tracking::authorization_changed();
}
