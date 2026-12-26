//! Holds `-viewDidAppear:` and `-viewDidDisappear:` back until a turn's changes are on the screen.
//!
//! Used by `super::window`, whose callers show and hide screens. Uses `core_data::run_loop` and
//! `super::screen`.
//!
//! Main parts, in order: `Told`, `tell_later`, `forget`, and `tell_waiting`.
//!
//! UIKit sends both only after Core Animation took the turn's changes, never inside the call that
//! shows or hides a screen: a game may set up what `-viewDidAppear:` needs right after
//! `-makeKeyAndVisible`. Up to iOS 6 they came at once.

use super::screen::sdk_of_app;
use super::window::{tell_did_appear, tell_did_disappear};
use crate::apple::core_data::run_loop;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use std::sync::Mutex;

/// The first iOS whose UIKit waits.
const FIRST_WAITING_SDK: u32 = 7;

/// What a controller is still to be told.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Told {
    Appeared,
    Disappeared,
}

/// The controllers still to be told, each with a reference held, in the order they changed.
static WAITING: Mutex<Vec<(Id, Told)>> = Mutex::new(Vec::new());

fn tell(controller: Id, what: Told) {
    match what {
        Told::Appeared => tell_did_appear(controller, false),
        Told::Disappeared => tell_did_disappear(controller, false),
    }
}

/// Tells `controller` once the turn's layout is done, or at once in an app made for an old iOS.
pub(super) fn tell_later(controller: Id, what: Told) {
    if sdk_of_app().is_none_or(|sdk| sdk < FIRST_WAITING_SDK) {
        return tell(controller, what);
    }
    counted::retain(controller);
    let mut waiting = WAITING.lock().unwrap();
    waiting.push((controller, what));
    let first = waiting.len() == 1;
    drop(waiting);
    if first {
        run_loop::post(run_loop::Work::Queue(Box::new(tell_waiting)));
    }
}

/// Drops what `controller` was still to be told, as the opposite now begins.
pub(super) fn forget(controller: Id, what: Told) {
    let mut waiting = WAITING.lock().unwrap();
    let found = waiting.iter().position(|&entry| entry == (controller, what));
    let dropped = found.map(|index| waiting.remove(index));
    drop(waiting);
    if dropped.is_some() {
        counted::release(controller);
    }
}

/// Tells every controller that waits, oldest first.
pub(super) fn tell_waiting() {
    let waiting = std::mem::take(&mut *WAITING.lock().unwrap());
    for (controller, what) in waiting {
        tell(controller, what);
        counted::release(controller);
    }
}
