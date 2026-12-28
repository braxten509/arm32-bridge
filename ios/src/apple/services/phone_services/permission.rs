//! Whether this game may use a phone service that needs an Android permission, and asking the player.
//!
//! Used by the kits behind such services (notifications, location, contacts, Bluetooth and the rest) and by
//! `super`, which holds back guarded commands. Uses `super` for the app, `core_data::foundation::bundle` for
//! a game's old answers, and `UIAlertView`.
//!
//! As the camera does: the player is asked once for each game, the first time the game asks. Android asks once
//! for all of Game Bridge, so when another game already got the permission, this game's question is put up by
//! us. The phone app keeps the answer in its own files (`IosGameAnswers.kt`), where the game can't write.
//!
//! Where the game gives its own reason (its `Info.plist` purpose text), Android's question can't say it, so ours
//! is put up first and Android's after it.
//!
//! Main parts, in order: `State` and `Question`, `state`, `request`, `request_explained`, `ask_for_now`,
//! and the question.

use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const YES: &str = "yes";
const NO: &str = "no";
/// Refused to Android so that it no longer asks.
const NEVER: &str = "never";

/// What the player said for this game.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    NotAsked,
    Allowed,
    /// Said no, or took the permission back in Android's settings since.
    Refused,
    /// Android won't ask again.
    RefusedForGood,
}

/// The words of the question an iPhone would put up.
pub struct Question {
    pub title: String,
    pub message: String,
}

type Then = Box<dyn FnOnce(bool) + Send>;

/// Who waits for the answer about a service, while it is being asked.
static WAITING: Mutex<Vec<(&'static str, Vec<Then>)>> = Mutex::new(Vec::new());

fn waiting() -> MutexGuard<'static, Vec<(&'static str, Vec<Then>)>> {
    WAITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What each service does only for a game whose player said yes.
const GUARDED: [(&str, &[&str]); 8] = [
    ("activities", &["changed"]),
    ("hearing", &["listen"]),
    ("music", &["songs", "playlists", "path", "art", "pick", "watch"]),
    ("contacts", &["rows", "groups", "photo", "save"]),
    (
        "calendar",
        &["calendars", "events", "event", "alarms", "save", "remove"],
    ),
    ("location", &["once", "watch"]),
    (
        "bluetooth",
        &[
            "scan",
            "connect",
            "discover",
            "read",
            "readdesc",
            "write",
            "writedesc",
            "notify",
            "rssi",
            "addservice",
            "advertise",
            "update",
            "respond",
        ],
    ),
    ("motion", &["query", "count", "detect", "pressure"]),
];

/// Whether a command may go to the app: what is guarded only with this game's yes.
pub(super) fn may_send(service: &str, command: &str, words: &[&str]) -> bool {
    let guarded = GUARDED
        .iter()
        .any(|(name, commands)| *name == service && commands.contains(&command));
    // Asking to watch with no quality stops watching.
    if !guarded || (command == "watch" && words.first() == Some(&"0")) {
        return true;
    }
    let said = |name: &str| kept(name).as_deref() == Some(YES);
    match (service, command) {
        ("contacts", "save") => said("contacts") && said("contacts_save"),
        ("calendar", "save") => said("calendar") || said("calendar_write"),
        _ => said(service),
    }
}

/// The answer the phone app keeps for this game.
fn kept(service: &str) -> Option<String> {
    super::ask_now(service, "answer", &[]).filter(|answer| !answer.is_empty())
}

/// An answer this game got before the phone app kept them, in a file the game could write itself: only a
/// refusal is taken from it.
fn old_refusal(service: &str) -> Option<String> {
    let file = format!("{}/Library/Preferences/gamebridge-{service}.txt", bundle::home());
    let answer = std::fs::read_to_string(file).ok()?.trim().to_string();
    (answer == NO || answer == NEVER).then_some(answer)
}

fn android_allows(service: &str) -> bool {
    super::ask_now(service, "allowed", &[]).as_deref() == Some("1")
}

pub fn state(service: &str) -> State {
    let answer = kept(service).or_else(|| old_refusal(service));
    match answer.as_deref() {
        Some(YES) if android_allows(service) => State::Allowed,
        Some(YES | NO) => State::Refused,
        Some(NEVER) => State::RefusedForGood,
        _ => State::NotAsked,
    }
}

/// Asks the player if nobody did yet; `then` hears whether the game may use the service.
///
/// It runs here and now when the answer is known, else later on any thread.
pub fn request(service: &'static str, question: Question, then: impl FnOnce(bool) + Send + 'static) {
    ask(service, question, false, Box::new(then));
}

/// The same, with our question (and the game's reason in it) always before Android's.
pub fn request_explained(service: &'static str, question: Question, then: impl FnOnce(bool) + Send + 'static) {
    ask(service, question, true, Box::new(then));
}

fn ask(service: &'static str, question: Question, explain: bool, then: Then) {
    let known = state(service);
    if known != State::NotAsked || !super::offers(service) {
        return then(known == State::Allowed);
    }
    let first = {
        let mut waiting = waiting();
        match waiting.iter_mut().find(|(name, _)| *name == service) {
            Some((_, list)) => {
                list.push(then);
                false
            }
            None => {
                waiting.push((service, vec![then]));
                true
            }
        }
    };
    if !first {
        return;
    }
    if explain || android_allows(service) {
        run_loop::later::later(move || put_up(service, &question, false));
        return;
    }
    ask_android(service);
}

fn ask_android(service: &str) {
    let name = service.to_string();
    let sent = super::ask_and_wait_for_news(service, "permission", &[], None, move |news| {
        match news.as_ref().map(|news| news.event.as_str()) {
            Some("allowed") => answered(&name, Some(YES)),
            Some("refused") => answered(&name, Some(NO)),
            Some("never") => answered(&name, Some(NEVER)),
            // Cancelled: nothing was answered, and the game may ask again.
            _ => answered(&name, None),
        }
    });
    if !sent {
        answered(service, None);
    }
}

fn answered(service: &str, answer: Option<&str>) {
    if let Some(answer) = answer {
        // Kept before anyone hears it, so that what they then send goes through.
        super::ask_now(service, "keep", &[answer]);
    }
    let list = {
        let mut waiting = waiting();
        let place = waiting.iter().position(|(name, _)| *name == service);
        place.map_or_else(Vec::new, |place| waiting.remove(place).1)
    };
    list.into_iter().for_each(|then| then(answer == Some(YES)));
}

/// Who waits for a yes that counts this once, by service.
static FOR_NOW: Mutex<Vec<(&'static str, Then)>> = Mutex::new(Vec::new());

fn for_now() -> MutexGuard<'static, Vec<(&'static str, Then)>> {
    FOR_NOW.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Puts our question up for this once: nothing is kept, and `then` hears the answer on any thread.
pub fn ask_for_now(service: &'static str, question: Question, then: impl FnOnce(bool) + Send + 'static) {
    if !super::offers(service) {
        return then(false);
    }
    let first = {
        let mut waiting = for_now();
        let first = !waiting.iter().any(|(name, _)| *name == service);
        waiting.push((service, Box::new(then)));
        first
    };
    if first {
        run_loop::later::later(move || put_up(service, &question, true));
    }
}

fn answered_for_now(service: &str, yes: bool) {
    let list: Vec<Then> = {
        let mut waiting = for_now();
        let (mine, others) = std::mem::take(&mut *waiting)
            .into_iter()
            .partition(|(name, _)| *name == service);
        *waiting = others;
        mine.into_iter().map(|(_, then)| then).collect()
    };
    list.into_iter().for_each(|then| then(yes));
}

/// The player said yes to our question; Android may still have to be asked.
fn allowed_for_now(service: &str) {
    if android_allows(service) {
        return answered_for_now(service, true);
    }
    let name = service.to_string();
    let sent = super::ask_and_wait_for_news(service, "permission", &[], None, move |news| {
        answered_for_now(&name, news.is_some_and(|news| news.event == "allowed"));
    });
    if !sent {
        answered_for_now(service, false);
    }
}

fn put_up(service: &str, question: &Question, is_for_now: bool) {
    const LISTENER: &str = "GameBridgePermissionQuestion";
    if runtime::class_named(LISTENER) == 0 {
        let class = define_class(LISTENER, "NSObject", 8);
        methods(class, &[("alertView:clickedButtonAtIndex:", chosen as usize)]);
    }
    let make = |class: &str| runtime::send(runtime::class_named(class), "alloc", &[]);
    // The listener goes when it has been told the answer.
    let listener = runtime::send(make(LISTENER), "init", &[]);
    property_set_object(listener, "service", string::hand_out(service));
    property_set(listener, "forNow", u64::from(is_for_now));
    let words = [
        string::hand_out(&question.title),
        string::hand_out(&question.message),
        listener,
        string::hand_out("Don’t Allow"),
        0,
    ];
    let message = "initWithTitle:message:delegate:cancelButtonTitle:otherButtonTitles:";
    let alert = runtime::send(make("UIAlertView"), message, &words);
    runtime::send(alert, "addButtonWithTitle:", &[string::hand_out("Allow")]);
    runtime::send(alert, "show", &[]);
    counted::release(alert);
}

extern "C" fn chosen(this: Id, _: Sel, _alert: Id, button: isize) {
    let service = string::get(property_get(this, "service").unwrap_or(0) as Id);
    if property_get(this, "forNow") == Some(1) {
        if button == 1 {
            allowed_for_now(&service);
        } else {
            answered_for_now(&service, false);
        }
    } else if button != 1 {
        answered(&service, Some(NO));
    } else if android_allows(&service) {
        answered(&service, Some(YES));
    } else {
        ask_android(&service);
    }
    counted::autorelease(this);
}

/// The game's name, as its home screen icon has it.
pub fn game_name() -> String {
    let program = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let info = runtime::send(program, "infoDictionary", &[]);
    let named = |key: &str| match crate::apple::core_data::collections::dictionary_named(info, key) {
        0 => String::new(),
        text => string::get(text),
    };
    match named("CFBundleDisplayName") {
        name if name.is_empty() => named("CFBundleName"),
        name => name,
    }
}
