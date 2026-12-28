//! Holds `-viewDidAppear:`, `-viewDidDisappear:`, and iOS 7+ controller transitions until commit time.
//!
//! Used by `super::{window, layout, presentation}` and `controls::{navigation, presenting}`. Uses
//! `core_data::run_loop`, `super::{layout, screen, window}`, and `shared::counted`.
//!
//! Main parts, in order: `Told`, `defers_appearance`, pre-layout transition commits, and post-commit
//! appearance completion (`tell_later`, `forget`, `tell_waiting`).
//!
//! UIKit sends `-viewDidAppear:` and `-viewDidDisappear:` only after Core Animation took the turn's changes,
//! and begins modal and navigation transitions at commit time rather than inside the triggering call.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use super::layout::layout_wanted;
use super::window::{tell_did_appear, tell_did_disappear};
use crate::apple::core_data::run_loop;
use crate::apple::core_data::system_version::sdk_of_app;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// The first iOS whose UIKit defers transitions and appearance completion until commit time.
const FIRST_WAITING_SDK: u32 = 7;

/// What a controller is still to be told.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Told {
    Appeared,
    Disappeared,
}

/// The controllers still to be told, each with a reference held, in the order they changed.
static WAITING: Mutex<Vec<(Id, Told)>> = Mutex::new(Vec::new());
/// Whether the main queue was already asked to tell them.
static IS_POSTED: AtomicBool = AtomicBool::new(false);
/// Transitions queued to start right before the turn's layout pass.
static BEFORE_LAYOUT: Mutex<Vec<Box<dyn FnOnce() + Send>>> = Mutex::new(Vec::new());

/// Whether the running app's SDK uses iOS 7+ container loading and transition rules.
pub(in crate::apple::screens) fn uses_modern_uikit() -> bool {
    sdk_of_app().is_some_and(|sdk| sdk >= FIRST_WAITING_SDK)
}

/// Whether the running app defers transitions and appearance completion until commit time.
pub(in crate::apple::screens) fn defers_appearance() -> bool {
    crate::doors::screens::app_is_running() && uses_modern_uikit()
}

/// Queues a transition start to run at commit time, immediately before the turn's layout pass.
pub(in crate::apple::screens) fn before_layout(work: Box<dyn FnOnce() + Send>) {
    BEFORE_LAYOUT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(work);
    layout_wanted();
}

/// Runs every deferred transition start queued before this layout pass.
pub(super) fn run_before_layout() {
    loop {
        let batch = std::mem::take(&mut *BEFORE_LAYOUT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
        if batch.is_empty() {
            break;
        }
        for work in batch {
            work();
        }
    }
}

fn tell(controller: Id, what: Told) {
    match what {
        Told::Appeared => tell_did_appear(controller, false),
        Told::Disappeared => tell_did_disappear(controller, false),
    }
}

/// Tells `controller` once the turn's layout is done, or at once in an app made for an old iOS.
pub(super) fn tell_later(controller: Id, what: Told) {
    if !defers_appearance() {
        return tell(controller, what);
    }
    counted::retain(controller);
    WAITING.lock().unwrap().push((controller, what));
    layout_wanted();
}

/// Once a turn's layout is done, has the main queue tell those that wait, behind what the app queued.
pub(super) fn after_layout() {
    if !WAITING.lock().unwrap().is_empty() && !IS_POSTED.swap(true, Ordering::SeqCst) {
        run_loop::post(run_loop::Work::Queue(Box::new(tell_waiting)));
    }
}

/// Drops what `controller` was still to be told, as the opposite now begins.
pub(in crate::apple::screens) fn forget(controller: Id, what: Told) {
    let mut waiting = WAITING.lock().unwrap();
    let found = waiting.iter().position(|&entry| entry == (controller, what));
    let dropped = found.map(|index| waiting.remove(index));
    drop(waiting);
    if dropped.is_some() {
        counted::release(controller);
    }
}

/// Drops any pending deferred appearance or disappearance notification for `controller`.
pub(in crate::apple::screens) fn forget_all(controller: Id) {
    forget(controller, Told::Appeared);
    forget(controller, Told::Disappeared);
}

/// Tells every controller that waits, oldest first.
fn tell_waiting() {
    IS_POSTED.store(false, Ordering::SeqCst);
    let waiting = std::mem::take(&mut *WAITING.lock().unwrap());
    for (controller, what) in waiting {
        tell(controller, what);
        counted::release(controller);
    }
}
