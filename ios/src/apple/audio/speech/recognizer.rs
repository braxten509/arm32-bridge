//! `SFSpeechRecognizer`: its language, whether it can be used, and asking the player.
//!
//! Used by `super`. Uses `super::tasks` to start recognition and `services::phone_services` for the phone's
//! languages and the permission.
//!
//! A language counts as usable when the phone's own recognizer has it installed.
//!
//! Main parts, in order: `register`, the permission, languages, and the recognizer's methods.

use std::sync::Mutex;

use super::{tasks, SERVICE, SUPPORTED_SPEECH_LOCALES};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::services::phone_services::{self, permission};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `SFSpeechRecognizerAuthorizationStatus`.
const NOT_DETERMINED: usize = 0;
const DENIED: usize = 1;
const AUTHORIZED: usize = 3;
const REASON: &str = "NSSpeechRecognitionUsageDescription";

pub(super) fn register() {
    let recognizer = runtime::class_named("SFSpeechRecognizer");
    class_methods(
        recognizer,
        &[
            ("supportedLocales", supported_locales as usize),
            ("authorizationStatus", authorization_status as usize),
            ("requestAuthorization:", request_authorization as usize),
        ],
    );
    methods(
        recognizer,
        &[
            ("init", init as usize),
            ("initWithLocale:", init_locale as usize),
            ("locale", locale as usize),
            ("isAvailable", is_available as usize),
            ("supportsOnDeviceRecognition", supports_on_device as usize),
            ("setSupportsOnDeviceRecognition:", set_supports_on_device as usize),
            ("defaultTaskHint", task_hint as usize),
            ("setDefaultTaskHint:", set_task_hint as usize),
            ("queue", queue as usize),
            ("setQueue:", set_queue as usize),
            (
                "recognitionTaskWithRequest:resultHandler:",
                tasks::with_handler as usize,
            ),
            ("recognitionTaskWithRequest:delegate:", tasks::with_delegate as usize),
        ],
    );
}

/// The game's own reason for listening; empty when it gives none.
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

/// What the player has said for this game.
pub(super) fn status() -> usize {
    if !super::has_phone() {
        return DENIED;
    }
    match permission::state(SERVICE) {
        permission::State::NotAsked => NOT_DETERMINED,
        permission::State::Allowed => AUTHORIZED,
        permission::State::Refused | permission::State::RefusedForGood => DENIED,
    }
}

pub(super) fn is_authorized() -> bool {
    status() == AUTHORIZED
}

extern "C" fn authorization_status(_: Class, _: Sel) -> usize {
    status()
}

extern "C" fn request_authorization(_: Class, _: Sel, handler: usize) {
    let Some(done) = DoneBlock::new(handler, &[]) else {
        return;
    };
    let tell = move |status: usize| done_blocks::run(0, move || done.give(&[status]));
    let reason = reason();
    // An iPhone ends a game that asks without saying why; here it is refused.
    if !super::has_phone() || reason.is_empty() {
        return tell(DENIED);
    }
    let pool = counted::pool_mark();
    let title = format!("“{}” Would Like to Access Speech Recognition", permission::game_name());
    counted::pool_drain(pool);
    let question = permission::Question { title, message: reason };
    permission::request_explained(SERVICE, question, move |_| tell(status()));
}

/// The languages the phone's own recognizer has installed, as "en-US".
fn installed() -> Vec<String> {
    static KNOWN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    if !known.is_empty() || !super::has_phone() {
        return known;
    }
    let told = phone_services::ask_now(SERVICE, "locales", &[]).unwrap_or_default();
    let found: Vec<String> = told
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    *KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = found.clone();
    found
}

/// A locale identifier as "en-us", without what follows "@".
fn plain(identifier: &str) -> String {
    let trimmed = identifier.split('@').next().unwrap_or(identifier);
    trimmed.replace('_', "-").to_ascii_lowercase()
}

/// Whether `list` has this language: the very one, or for a language without country any of it.
fn has(list: &[impl AsRef<str>], identifier: &str) -> bool {
    let wanted = plain(identifier);
    !wanted.is_empty()
        && list.iter().any(|candidate| {
            let candidate = candidate.as_ref().to_ascii_lowercase();
            candidate == wanted || (!wanted.contains('-') && candidate.split('-').next() == Some(wanted.as_str()))
        })
}

/// The language with its country that stands for a language alone, such as "en-US" for "en": the
/// game's own country where the language is spoken there. `None` when a country is named.
fn usual_for(identifier: &str) -> Option<String> {
    const USUAL: [&str; 9] = [
        "en-US", "es-ES", "fr-FR", "de-DE", "it-IT", "zh-CN", "pt-BR", "nl-NL", "hi-IN",
    ];
    let language = plain(identifier);
    if language.is_empty() || language.contains('-') {
        return None;
    }
    let of_it = |name: &&str| name.to_ascii_lowercase().split('-').next() == Some(language.as_str());
    let locale = runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]);
    let current = match runtime::send(locale, "localeIdentifier", &[]) {
        0 => String::new(),
        text => plain(&string::get(text)),
    };
    let here = SUPPORTED_SPEECH_LOCALES
        .iter()
        .find(|name| of_it(name) && name.eq_ignore_ascii_case(&current));
    here.or_else(|| USUAL.iter().find(|name| of_it(name)))
        .or_else(|| SUPPORTED_SPEECH_LOCALES.iter().find(|name| of_it(name)))
        .map(|name| name.to_string())
}

/// What the recognizer's locale is called.
pub(super) fn identifier_of(recognizer: Id) -> String {
    let locale = locale(recognizer, 0);
    match runtime::send(locale, "localeIdentifier", &[]) {
        0 => String::new(),
        text => string::get(text),
    }
}

/// The installed language that serves a recognizer; `None` when the phone has none for it.
pub(super) fn language_of(recognizer: Id) -> Option<String> {
    let wanted = identifier_of(recognizer);
    installed().into_iter().find(|name| has(&[name], &wanted))
}

extern "C" fn supported_locales(_: Class, _: Sel) -> Id {
    let class = runtime::class_named("NSLocale");
    let locales: Vec<Id> = installed()
        .iter()
        .map(|name| runtime::send(class, "localeWithLocaleIdentifier:", &[string::hand_out(name)]))
        .filter(|&locale| locale != 0)
        .collect();
    counted::autorelease(extras::set_from(&locales))
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    let class = runtime::class_named("NSLocale");
    let current = runtime::send(class, "currentLocale", &[]);
    let name = match runtime::send(current, "localeIdentifier", &[]) {
        0 => String::new(),
        text => string::get(text),
    };
    let chosen = if has(SUPPORTED_SPEECH_LOCALES, &name) {
        current
    } else {
        runtime::send(class, "localeWithLocaleIdentifier:", &[string::hand_out("en_US")])
    };
    init_locale(this, 0, chosen)
}

extern "C" fn init_locale(this: Id, _: Sel, locale: Id) -> Id {
    let identifier = match locale {
        0 => 0,
        locale => runtime::send(locale, "localeIdentifier", &[]),
    };
    let name = if identifier == 0 {
        String::new()
    } else {
        string::get(identifier)
    };
    if !has(SUPPORTED_SPEECH_LOCALES, &name) && !has(&installed(), &name) {
        counted::release(this);
        return 0;
    }
    let locale = match usual_for(&name) {
        Some(full) => runtime::send(
            runtime::class_named("NSLocale"),
            "localeWithLocaleIdentifier:",
            &[string::hand_out(&full)],
        ),
        None => locale,
    };
    property_set_object(this, "locale", locale);
    let queue = runtime::send(runtime::class_named("NSOperationQueue"), "mainQueue", &[]);
    property_set_object(this, "queue", queue);
    this
}

extern "C" fn is_available(this: Id, _: Sel) -> bool {
    language_of(this).is_some()
}

/// What the game set, or whether the phone's own recognizer has the language.
extern "C" fn supports_on_device(this: Id, _: Sel) -> bool {
    property_get(this, "supportsOnDeviceRecognition").map_or_else(|| language_of(this).is_some(), |set| set != 0)
}

extern "C" fn set_supports_on_device(this: Id, _: Sel, value: bool) {
    property_set(this, "supportsOnDeviceRecognition", u64::from(value));
}

extern "C" fn locale(this: Id, _: Sel) -> Id {
    property_get(this, "locale").unwrap_or(0) as Id
}

extern "C" fn task_hint(this: Id, _: Sel) -> isize {
    property_get(this, "defaultTaskHint").unwrap_or(0) as isize
}

extern "C" fn set_task_hint(this: Id, _: Sel, hint: isize) {
    property_set(this, "defaultTaskHint", hint as u64);
}

extern "C" fn queue(this: Id, _: Sel) -> Id {
    property_get(this, "queue").unwrap_or(0) as Id
}

extern "C" fn set_queue(this: Id, _: Sel, queue: Id) {
    property_set_object(this, "queue", queue);
}
