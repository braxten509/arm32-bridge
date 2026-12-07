//! `UIResponder` responder chain, touch/motion forwarding, and per-window first-responder tracking.
//!
//! Used by `views::mod` (`register`, `next_responder`, and `pass_touch`), `views::accelerometer`
//! (delivering shake events), and `views::hierarchy` (clearing focus when a view detaches).
//!
//! Uses `super::{hierarchy, view, window}`, `crate::apple::shared::{counted, object, properties,
//! stubs}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: forwarding depth guard and first-responder table, public responder-chain
//! helpers, `register`, private responder lookup helpers, and `UIResponder` Objective-C methods.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;

use super::hierarchy::window_of;
use super::view::view_state;
use super::window::key_window;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple::shared::stubs::return_false;
use crate::apple_objects::runtime::{self, lock, Id, Sel};

const MAX_FORWARDING_DEPTH: usize = 256;

/// Per-window leaked weak-reference slot (`Box<Id>`) tracking the current first responder.
static FIRST_RESPONDERS: Mutex<Option<HashMap<Id, usize>>> = Mutex::new(None);

thread_local! {
    /// Prevents infinite recursion when a broken view hierarchy points back at itself.
    static TOUCH_FORWARDING: Cell<usize> = const { Cell::new(0) };
}

/// Lowers the forwarding recursion depth even if a game's handler unwinds.
struct ForwardingDepth;

impl Drop for ForwardingDepth {
    fn drop(&mut self) {
        TOUCH_FORWARDING.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

/// Returns the next responder along UIKit's chain for `object`.
///
/// Follows view -> owning controller -> superview -> application -> application delegate.
pub(crate) fn next_responder(object: Id) -> Id {
    let app = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    if object == 0 {
        return 0;
    }
    if object == app {
        return runtime::send(app, "delegate", &[]);
    }
    if class_is(object, "UIView") {
        if let Some(controller) = property_get(object, "viewController").filter(|&owner| owner != 0) {
            return controller as Id;
        }
        let parent = view_state(object).superview;
        return if parent != 0 { parent } else { app };
    }
    if class_is(object, "UIViewController") {
        let view = property_get(object, "view").unwrap_or(0) as Id;
        let parent = if view != 0 { view_state(view).superview } else { 0 };
        if parent != 0 {
            return parent;
        }
        let presenting = property_get(object, "presenting").unwrap_or(0) as Id;
        return if presenting != 0 { presenting } else { app };
    }
    0
}

/// Forwards a `UIResponder` touch callback to `this`'s next responder when it implements `name`.
pub(crate) fn pass_touch(this: Id, name: &'static str, touches: Id, event: Id) {
    if TOUCH_FORWARDING.with(Cell::get) >= MAX_FORWARDING_DEPTH {
        return;
    }
    TOUCH_FORWARDING.with(|depth| depth.set(depth.get() + 1));
    let _depth = ForwardingDepth;
    let next = next_responder(this);
    if next != 0 && runtime::responds(next, name) {
        runtime::send(next, name, &[touches, event]);
    }
}

/// Clears `view` from its enclosing window's first-responder weak slot if it currently holds focus.
pub(super) fn resign_if_first_responder(view: Id) {
    let window = responder_window(view);
    if window == 0 || view == 0 {
        return;
    }
    let slot = first_responder_slot(window);
    let current = counted::load_weak_retained(slot);
    if current == view {
        counted::store_weak(slot, 0);
    }
    if current != 0 {
        counted::release(current);
    }
}

/// Returns the weak-loaded retained first responder for `sender`'s window (or key window), if any.
pub(crate) fn first_responder_for(sender: Id) -> (Id, bool) {
    let window = responder_window(sender);
    if window == 0 {
        return (0, false);
    }
    let first = counted::load_weak_retained(first_responder_slot(window));
    (first, first != 0)
}

/// Delivers a motion gesture event (`motionBegan:withEvent:` / `motionEnded:withEvent:`) to the active responder.
pub(super) fn deliver_motion_event(selector: &'static str, subtype: isize, event: Id) {
    let window = key_window();
    if window == 0 {
        return;
    }
    let (target, retained) = active_motion_responder(window);
    if target != 0 && runtime::responds(target, selector) {
        runtime::send(target, selector, &[subtype as usize, event]);
    }
    if retained {
        counted::release(target);
    }
}

/// Attaches default responder-chain, first-responder, touch, and motion methods to `UIResponder`.
pub(super) fn register() {
    let responder = runtime::class_named("UIResponder");
    methods(
        responder,
        &[
            ("becomeFirstResponder", responder_become_first as usize),
            ("resignFirstResponder", responder_resign_first as usize),
            ("canBecomeFirstResponder", return_false as usize),
            ("isFirstResponder", responder_is_first as usize),
            ("nextResponder", responder_next_responder as usize),
            ("touchesBegan:withEvent:", responder_touches_began as usize),
            ("touchesMoved:withEvent:", responder_touches_moved as usize),
            ("touchesEnded:withEvent:", responder_touches_ended as usize),
            ("touchesCancelled:withEvent:", responder_touches_cancelled as usize),
            ("motionBegan:withEvent:", responder_motion_began as usize),
            ("motionEnded:withEvent:", responder_motion_ended as usize),
            ("motionCancelled:withEvent:", responder_motion_cancelled as usize),
        ],
    );
}

fn class_is(object: Id, name: &str) -> bool {
    let class = runtime::class_named(name);
    if object == 0 || class == 0 {
        false
    } else {
        let guard = lock();
        guard.is_subclass(guard.class_of(object), class)
    }
}

fn first_responder_slot(window: Id) -> *mut Id {
    let mut table = FIRST_RESPONDERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let address = *table
        .get_or_insert_with(HashMap::new)
        .entry(window)
        .or_insert_with(|| Box::into_raw(Box::new(0usize)) as usize);
    address as *mut Id
}

fn responder_window(object: Id) -> Id {
    if object == 0 {
        return 0;
    }
    if class_is(object, "UIWindow") {
        return object;
    }
    if class_is(object, "UIView") {
        let window = window_of(object);
        if window != 0 {
            return window;
        }
    }
    if class_is(object, "UIViewController") {
        let view = property_get(object, "view").unwrap_or(0) as Id;
        if view != 0 {
            let window = window_of(view);
            if window != 0 {
                return window;
            }
        }
    }
    key_window()
}

fn pass_motion(this: Id, name: &'static str, subtype: isize, event: Id) {
    if TOUCH_FORWARDING.with(Cell::get) >= MAX_FORWARDING_DEPTH {
        return;
    }
    TOUCH_FORWARDING.with(|depth| depth.set(depth.get() + 1));
    let _depth = ForwardingDepth;
    let next = runtime::send(this, "nextResponder", &[]);
    if next != 0 && next != this && runtime::responds(next, name) {
        runtime::send(next, name, &[subtype as usize, event]);
    }
}

fn active_motion_responder(window: Id) -> (Id, bool) {
    let first = counted::load_weak_retained(first_responder_slot(window));
    if first != 0 {
        return (first, true);
    }
    let mut current = property_get(window, "rootViewController").unwrap_or(0) as Id;
    if current == 0 {
        return (window, false);
    }
    for _ in 0..MAX_FORWARDING_DEPTH {
        let presented = property_get(current, "presented").unwrap_or(0) as Id;
        if presented != 0 && presented != current {
            current = presented;
            continue;
        }
        if runtime::responds(current, "topViewController") {
            let top = runtime::send(current, "topViewController", &[]);
            if top != 0 && top != current {
                current = top;
                continue;
            }
        }
        if runtime::responds(current, "selectedViewController") {
            let selected = runtime::send(current, "selectedViewController", &[]);
            if selected != 0 && selected != current {
                current = selected;
                continue;
            }
        }
        break;
    }
    (current, false)
}

extern "C" fn responder_become_first(this: Id, _selector: Sel) -> bool {
    let window = responder_window(this);
    if window != 0 && this != 0 {
        counted::store_weak(first_responder_slot(window), this);
    }
    true
}

extern "C" fn responder_resign_first(this: Id, _selector: Sel) -> bool {
    let window = responder_window(this);
    if window != 0 {
        let slot = first_responder_slot(window);
        let current = counted::load_weak_retained(slot);
        if current == this {
            counted::store_weak(slot, 0);
        }
        if current != 0 {
            counted::release(current);
        }
    }
    true
}

extern "C" fn responder_is_first(this: Id, _selector: Sel) -> bool {
    if this == 0 {
        return false;
    }
    let window = responder_window(this);
    if window == 0 {
        return false;
    }
    let current = counted::load_weak_retained(first_responder_slot(window));
    let matches = current == this;
    if current != 0 {
        counted::release(current);
    }
    matches
}

extern "C" fn responder_next_responder(this: Id, _selector: Sel) -> Id {
    next_responder(this)
}

extern "C" fn responder_touches_began(this: Id, _selector: Sel, touches: Id, event: Id) {
    pass_touch(this, "touchesBegan:withEvent:", touches, event);
}

extern "C" fn responder_touches_moved(this: Id, _selector: Sel, touches: Id, event: Id) {
    pass_touch(this, "touchesMoved:withEvent:", touches, event);
}

extern "C" fn responder_touches_ended(this: Id, _selector: Sel, touches: Id, event: Id) {
    pass_touch(this, "touchesEnded:withEvent:", touches, event);
}

extern "C" fn responder_touches_cancelled(this: Id, _selector: Sel, touches: Id, event: Id) {
    pass_touch(this, "touchesCancelled:withEvent:", touches, event);
}

extern "C" fn responder_motion_began(this: Id, _selector: Sel, subtype: isize, event: Id) {
    pass_motion(this, "motionBegan:withEvent:", subtype, event);
}

extern "C" fn responder_motion_ended(this: Id, _selector: Sel, subtype: isize, event: Id) {
    pass_motion(this, "motionEnded:withEvent:", subtype, event);
}

extern "C" fn responder_motion_cancelled(this: Id, _selector: Sel, subtype: isize, event: Id) {
    pass_motion(this, "motionCancelled:withEvent:", subtype, event);
}
