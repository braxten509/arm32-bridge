//! `updateProperties`, the step before layout, and which of a program's own steps are watched for changes.
//!
//! Used by `super::layout` and `views::register`. Uses `shared::{object, properties, stubs}`, `super::view` and
//! `apple_objects::runtime`.
//!
//! In that step views and controllers take over what they show. A program's layout, drawing and property
//! steps go through the calls our Swift library adds (`_layoutSubviewsTracked` and its like), which ask for the
//! step again when a value read in it changes.
//!
//! Main parts, in order: `register`, the marks, the pass over the windows, and `watched`.

use super::state::view_state;
use std::sync::atomic::{AtomicBool, Ordering};

use super::window::drawn_windows;
use crate::apple::screens::traits::Look;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs::return_nothing;
use crate::apple_objects::runtime::{self, Id, Sel};

const STEP: &str = "updateProperties";
/// On a view or controller: 1 while it waits for its step, 0 after it. Without it, it never had one.
const WAITS: &str = "waitsForProperties";
/// Whether anything was marked since the last pass.
static MARKED: AtomicBool = AtomicBool::new(false);

/// `UIView` and `UIViewController` have to exist.
pub(super) fn register() {
    for name in ["UIView", "UIViewController"] {
        methods(
            runtime::class_named(name),
            &[
                (STEP, return_nothing as usize),
                ("setNeedsUpdateProperties", mark as usize),
                ("updatePropertiesIfNeeded", update_now as usize),
            ],
        );
    }
}

/// Whether a program wrote the step for this object.
fn has_own_step(object: Id) -> bool {
    runtime::imp_for(object, runtime::sel(STEP)).is_some_and(|function| function != return_nothing as usize)
}

extern "C" fn mark(this: Id, _: Sel) {
    property_set(this, WAITS, 1);
    MARKED.store(true, Ordering::SeqCst);
    super::layout::layout_wanted();
}

/// Runs the step of an object that waits for it, or that never had one.
pub(super) fn update(object: Id) {
    if object == 0 || property_get(object, WAITS) == Some(0) || !has_own_step(object) {
        return;
    }
    property_set(object, WAITS, 0);
    let _look = Look::of(object);
    runtime::send(object, watched(object, STEP, "_updatePropertiesTracked"), &[]);
}

/// The step for a view's controller and then the view, and all in it.
fn update_tree(view: Id) {
    update(property_get(view, "viewController").unwrap_or(0) as Id);
    update(view);
    for child in view_state(view).subviews.clone() {
        update_tree(child);
    }
}

extern "C" fn update_now(this: Id, _: Sel) {
    if runtime::is_kind_of(this, runtime::class_named("UIView")) {
        update_tree(this);
    } else {
        update(this);
        let view = property_get(this, "view").unwrap_or(0) as Id;
        if view != 0 {
            update_tree(view);
        }
    }
}

/// Runs the steps marked since the last time, from the outside in.
pub(super) fn update_marked() {
    if MARKED.swap(false, Ordering::SeqCst) {
        drawn_windows().into_iter().for_each(update_tree);
    }
}

/// The call that runs `step` and watches what it reads, where our Swift library is loaded; else `step` itself.
pub(super) fn watched(object: Id, step: &'static str, watching: &'static str) -> &'static str {
    if runtime::responds(object, watching) {
        watching
    } else {
        step
    }
}
