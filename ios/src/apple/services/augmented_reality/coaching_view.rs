//! `ARCoachingOverlayView`: the view that shows a player how to move the phone until tracking is good.
//!
//! Used by `super::register`. Uses `view_parts` and `session`.
//!
//! It draws nothing of its own, as there is no floor to find: it turns itself on and off as an iPhone's
//! does, tells its delegate, and goes away once tracking is good or can't be had.
//!
//! Main parts, in order: `register`, turning on and off, following the session, and what a game sets.

use super::view_parts;
use super::{has_camera, kept_weakly, object_of, session};
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

/// As large as `UIView`, which it builds on.
const VIEW_INSTANCE_SIZE: usize = 16;
const ACTIVE: &str = "coachingActive";
const DELEGATE: &str = "delegate";
const PROVIDER: &str = "sessionProvider";

pub(super) fn register() {
    let view = define_class("ARCoachingOverlayView", "UIView", VIEW_INSTANCE_SIZE);
    methods(
        view,
        &[
            ("dealloc", dealloc as usize),
            ("session", session_of as usize),
            ("setSession:", set_session as usize),
            ("sessionProvider", provider as usize),
            ("setSessionProvider:", set_provider as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("goal", goal as usize),
            ("setGoal:", set_goal as usize),
            ("activatesAutomatically", activates_itself as usize),
            ("setActivatesAutomatically:", set_activates_itself as usize),
            ("isActive", is_active as usize),
            ("setActive:", set_active as usize),
            ("setActive:animated:", set_active_animated as usize),
            ("gamebridgeSessionMoved", session_moved as usize),
            ("hitTest:withEvent:", hit_test as usize),
        ],
    );
}

// ----- Turning on and off -----

fn tell(view: Id, message: &str) {
    let delegate = delegate(view, 0);
    if delegate != 0 && runtime::responds(delegate, message) {
        runtime::send(delegate, message, &[view]);
    }
}

fn turn(view: Id, on: bool) {
    if is_active(view, 0) == on {
        return;
    }
    property_set(view, ACTIVE, u64::from(on));
    tell(
        view,
        if on {
            "coachingOverlayViewWillActivate:"
        } else {
            "coachingOverlayViewDidDeactivate:"
        },
    );
}

extern "C" fn set_active_animated(this: Id, _: Sel, on: bool, _animated: bool) {
    // Without a camera it never turns on, as in the simulator.
    if !has_camera() {
        return;
    }
    turn(this, on);
    // Looked at again soon: a session that already tracks needs no coaching.
    if on && object_of(this, "session") != 0 {
        super::session_news::wake_views(object_of(this, "session"));
    }
}

extern "C" fn set_active(this: Id, selector: Sel, on: bool) {
    set_active_animated(this, selector, on, false);
}

// ----- Following the session -----

extern "C" fn session_moved(this: Id, _: Sel) {
    let watched = object_of(this, "session");
    if watched == 0 {
        return;
    }
    let good = session::is_tracking(watched);
    let running = session::is_running(watched);
    let asked = object_of(watched, "configuration") != 0;
    if is_active(this, 0) {
        if good || (asked && !running) {
            turn(this, false);
        }
    } else if activates_itself(this, 0) && running && !good {
        turn(this, true);
    }
}

extern "C" fn session_of(this: Id, _: Sel) -> Id {
    object_of(this, "session")
}

extern "C" fn set_session(this: Id, _: Sel, session: Id) {
    view_parts::adopt(this, session);
}

extern "C" fn provider(this: Id, _: Sel) -> Id {
    kept_weakly::read(this, PROVIDER)
}

extern "C" fn set_provider(this: Id, _: Sel, provider: Id) {
    kept_weakly::keep(this, PROVIDER, provider);
    if provider != 0 {
        view_parts::adopt(this, runtime::send(provider, "session", &[]));
    }
}

// ----- What a game sets -----

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    kept_weakly::read(this, DELEGATE)
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    kept_weakly::keep(this, DELEGATE, delegate);
}

extern "C" fn dealloc(this: Id, _: Sel) {
    kept_weakly::forget(this);
    if let Some(found) = view_parts::inherited("UIView", "dealloc") {
        // SAFETY: `dealloc` takes nothing.
        let end: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(found) };
        end(this, runtime::sel("dealloc"));
    }
}

extern "C" fn goal(this: Id, _: Sel) -> isize {
    property_get(this, "coachingGoal").unwrap_or(0) as isize
}

extern "C" fn set_goal(this: Id, _: Sel, goal: isize) {
    property_set(this, "coachingGoal", goal as u64);
}

extern "C" fn activates_itself(this: Id, _: Sel) -> bool {
    property_get(this, "coachingByItself").map_or_else(has_camera, |value| value != 0)
}

extern "C" fn set_activates_itself(this: Id, _: Sel, on: bool) {
    property_set(this, "coachingByItself", u64::from(on));
}

extern "C" fn is_active(this: Id, _: Sel) -> bool {
    property_get(this, ACTIVE).unwrap_or(0) != 0
}

/// Touches go through it to the game, as it has no buttons of its own.
extern "C" fn hit_test(_: Id, _: Sel, _at: Point, _event: Id) -> Id {
    0
}
