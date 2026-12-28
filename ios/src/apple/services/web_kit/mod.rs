//! WebKit beyond the settings of a web view: loading with its questions, history, scripts and exports.
//!
//! Used by `crate::apple::register`, after UIKit's controls made `WKWebView`. Uses the controls' page
//! drawing, `services::extras` for errors and `apple_objects::runtime`.
//!
//! Main parts, in order: the parts of the module, `register`, and helpers for objects, errors and answers.
//!
//! In the phone app a page shows in Android's web viewer (`pages`). Without one, as on the PC, it shows
//! as text or as a picture, and scripts run without a page tree.

mod content_rules;
mod cookies;
mod downloads;
mod export;
mod extensions;
mod history;
mod loading;
mod missing_methods;
mod pages;
mod proxies;
mod scheme_tasks;
mod scripts;
mod settings;
mod values;

use crate::apple::core_data::string;
use crate::apple::screens::controls::later;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

pub(super) const ERROR_DOMAIN: &str = "WKErrorDomain";

/// The cookies of a store that a request for an address carries.
pub fn matching_cookies(store: Id, url: Id) -> Vec<Id> {
    cookies::matching_cookies(store, url)
}

/// Registers every WebKit class and method beyond the web view's own settings.
pub fn register(registry: &mut Registry) {
    values::register();
    history::register();
    loading::register();
    scheme_tasks::register();
    scripts::register();
    export::register();
    content_rules::register();
    downloads::register();
    proxies::register();
    settings::register();
    extensions::register(registry);
    missing_methods::register(registry);
}

/// An error of the web view's own domain, `WKErrorDomain`.
pub(super) fn refusal_of(code: isize, text: &str) -> Id {
    error(ERROR_DOMAIN, code, text)
}

/// A new object of one of our classes, `alloc` and `init`, which the caller releases.
pub(super) fn new_of(class: &str) -> Id {
    runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[])
}

/// The same, let go of by itself after this turn.
pub(super) fn autoreleased(class: &str) -> Id {
    counted::autorelease(new_of(class))
}

/// An error that lives until the end of this turn.
pub(super) fn error(domain: &str, code: isize, text: &str) -> Id {
    counted::autorelease(extras::error(domain, code, text))
}

/// A text object that lives until the end of this turn.
pub(super) fn text(value: &str) -> Id {
    counted::autorelease(string::make(value))
}

/// The address of an `NSURL`, or nothing.
pub(super) fn address_of(url: Id) -> String {
    if url == 0 {
        return String::new();
    }
    string::get(runtime::send(url, "absoluteString", &[]))
}

/// A new `NSURL` for `address`, or 0 when it is none.
pub(super) fn url_of(address: &str) -> Id {
    runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[text(address)])
}

/// Calls a game's block with up to three words on the main thread later, holding the objects meanwhile.
pub(super) fn answer_later(block: usize, arguments: [usize; 3], objects: &[Id]) {
    if block == 0 {
        return;
    }
    for &object in objects.iter().filter(|&&object| object != 0) {
        counted::retain(object);
    }
    let held: Vec<Id> = objects.iter().copied().filter(|&object| object != 0).collect();
    crate::apple::screens::controls::call_block_later_releasing(block, arguments, held);
}

/// Keeps objects alive until the work that uses them is done.
pub(super) struct Kept(pub Vec<Id>);

impl Kept {
    pub(super) fn new(objects: &[Id]) -> Self {
        let held: Vec<Id> = objects.iter().copied().filter(|&object| object != 0).collect();
        for &object in &held {
            runtime::send(object, "retain", &[]);
        }
        Self(held)
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        for &object in &self.0 {
            runtime::send(object, "release", &[]);
        }
    }
}

/// Runs `work` later on the main thread while `objects` stay alive.
pub(super) fn soon(objects: &[Id], work: impl FnOnce() + Send + 'static) {
    let kept = Kept::new(objects);
    later(move || {
        work();
        drop(kept);
    });
}
