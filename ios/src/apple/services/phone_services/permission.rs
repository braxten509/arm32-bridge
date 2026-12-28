//! Whether this game may use a phone service that needs an Android permission, and asking the player.
//!
//! Used by the kits behind such services (notifications; later location, microphone, contacts, Bluetooth).
//! Uses `super` for the app, `core_data::foundation::bundle` for where the answer is kept, and `UIAlertView`.
//!
//! As the camera does: the player is asked once for each game, the first time the game asks. Android asks once
//! for all of Game Bridge, so when another game already got the permission, this game's question is put up by
//! us. The answer is kept in `Library/Preferences/gamebridge-<service>.txt`.
//!
//! Main parts, in order: `State` and `Question`, `state`, `request`, and the question.

use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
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

fn answer_file(service: &str) -> String {
    format!("{}/Library/Preferences/gamebridge-{service}.txt", bundle::home())
}

fn android_allows(service: &str) -> bool {
    super::ask_now(service, "allowed", &[]).as_deref() == Some("1")
}

pub fn state(service: &str) -> State {
    match std::fs::read_to_string(answer_file(service)).as_deref().map(str::trim) {
        Ok(YES) if android_allows(service) => State::Allowed,
        Ok(YES | NO) => State::Refused,
        Ok(NEVER) => State::RefusedForGood,
        _ => State::NotAsked,
    }
}

/// Asks the player if nobody did yet; `then` hears whether the game may use the service.
///
/// It runs here and now when the answer is known, else later on any thread.
pub fn request(service: &'static str, question: Question, then: impl FnOnce(bool) + Send + 'static) {
    let known = state(service);
    if known != State::NotAsked || !super::offers(service) {
        return then(known == State::Allowed);
    }
    let first = {
        let mut waiting = waiting();
        match waiting.iter_mut().find(|(name, _)| *name == service) {
            Some((_, list)) => {
                list.push(Box::new(then));
                false
            }
            None => {
                waiting.push((service, vec![Box::new(then) as Then]));
                true
            }
        }
    };
    if !first {
        return;
    }
    if android_allows(service) {
        run_loop::later::later(move || put_up(service, &question));
        return;
    }
    let sent = super::ask_and_wait_for_news(service, "permission", &[], None, move |news| {
        match news.as_ref().map(|news| news.event.as_str()) {
            Some("allowed") => answered(service, Some(YES)),
            Some("refused") => answered(service, Some(NO)),
            Some("never") => answered(service, Some(NEVER)),
            // Cancelled: nothing was answered, and the game may ask again.
            _ => answered(service, None),
        }
    });
    if !sent {
        answered(service, None);
    }
}

fn answered(service: &str, answer: Option<&str>) {
    if let Some(answer) = answer {
        let file = answer_file(service);
        if let Err(problem) = std::fs::write(&file, answer) {
            crate::log!("the answer about {service} can't be kept in {file}: {problem}");
        }
    }
    let list = {
        let mut waiting = waiting();
        let place = waiting.iter().position(|(name, _)| *name == service);
        place.map_or_else(Vec::new, |place| waiting.remove(place).1)
    };
    list.into_iter().for_each(|then| then(answer == Some(YES)));
}

fn put_up(service: &str, question: &Question) {
    const LISTENER: &str = "GameBridgePermissionQuestion";
    if runtime::class_named(LISTENER) == 0 {
        let class = define_class(LISTENER, "NSObject", 8);
        methods(class, &[("alertView:clickedButtonAtIndex:", chosen as usize)]);
    }
    let make = |class: &str| runtime::send(runtime::class_named(class), "alloc", &[]);
    // The listener goes when it has been told the answer.
    let listener = runtime::send(make(LISTENER), "init", &[]);
    property_set_object(listener, "service", string::hand_out(service));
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
    answered(&service, Some(if button == 1 { YES } else { NO }));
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
