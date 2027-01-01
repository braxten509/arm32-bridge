//! Modal `UIViewController` presentation and queue orchestration, with plain full screens done here.
//!
//! Used by `views::mod`, `views::controller` (`register_methods`), `views::window` (`close_presented`),
//! and `screens::controls::presenting`.
//!
//! Uses `super::{appearance_queue, hierarchy, modal_dismiss, modal_motion, screen, view, window}`,
//! `controls::presenting`, `core_data::{run_loop, string}`, `graphics::geometry`,
//! `shared::{counted, object, properties}`, `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: `register_methods`, full-screen presentation (`show_presented`),
//! queue draining (`drain_modal_queue`), presentation entry points, and Objective-C methods.

use super::appearance_queue::{before_layout, defers_appearance};
use super::hierarchy::attach;
pub(in crate::apple::screens) use super::modal_dismiss::close_shown;
use super::modal_dismiss::{around, close_presented_inner, is_busy, stack_above};
pub(super) use super::modal_dismiss::{close_presented, dismiss};
use super::modal_motion::{
    call_copied_block, copy_block, enqueue_pending_modal, modal_begin, modal_end_after, modal_motion, modal_seconds,
    overlay_seconds, release_copied_block, take_pending_dismiss, take_pending_modal, PendingModal,
};
pub(super) use super::modal_motion::{complete_after, next_modal_token};
use super::passing::Passing;
use super::screen::{allows_cross_shape, place_upright};
use super::state::{view_state, window_of};
use super::window::{
    appeared_at_once, did_appear, did_disappear, disappeared_at_once, key_window, put_on_screen, take_out,
};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::screens::controls::presenting;
use crate::apple::screens::scene_windows::face_an_allowed_way;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach;

/// Registers modal presentation and dismissal Objective-C methods on `UIViewController`.
pub(super) fn register_methods(controller_class: Class) {
    methods(
        controller_class,
        &[
            ("presentModalViewController:animated:", controller_present as usize),
            (
                "presentViewController:animated:completion:",
                controller_present_completion as usize,
            ),
            ("dismissModalViewControllerAnimated:", controller_dismiss as usize),
            (
                "dismissViewControllerAnimated:completion:",
                controller_dismiss_completion as usize,
            ),
            ("presentedViewController", controller_presented as usize),
            ("modalViewController", controller_presented as usize),
            ("presentingViewController", controller_presenting as usize),
        ],
    );
}

/// Marks a screen shown: told at once after a transition, else when the turn is done.
pub(super) fn shown(controller: Id, animated: bool) {
    if animated {
        did_appear(controller, true);
    } else {
        appeared_at_once(controller);
    }
}

/// Marks a screen gone: told at once after a transition, else when the turn is done.
fn gone(controller: Id, animated: bool) {
    if animated {
        did_disappear(controller, true);
    } else {
        disappeared_at_once(controller);
    }
}

/// Presents `controller` full-screen over `presenter` in the active window.
///
/// When animated, slides or transitions the new view over the presenter's view and defers
/// removing the covered view and sending `-viewDidAppear:` until the transition finishes.
pub(super) fn show_presented(presenter: Id, controller: Id, animated: bool) -> f64 {
    show_presented_with_completion(presenter, controller, animated, 0, false)
}

fn show_presented_with_completion(
    presenter: Id,
    controller: Id,
    animated: bool,
    copied_completion: usize,
    defer_finish: bool,
) -> f64 {
    let presenter_view = property_get(presenter, "view").unwrap_or(0) as Id;
    let window = match if presenter_view != 0 {
        window_of(presenter_view)
    } else {
        0
    } {
        0 => key_window(),
        window => window,
    };
    if window == 0 {
        complete_after(0.0, copied_completion);
        if copied_completion != 0 {
            mach::block_release(copied_completion as *mut _);
        }
        return 0.0; // nothing is on screen yet: only linked
    }
    modal_begin(controller);
    let covered = if presenter_view != 0 && view_state(presenter_view).superview == window {
        presenter_view
    } else {
        0
    };
    let loaded_view = runtime::send(controller, "view", &[]);
    if loaded_view == 0 {
        complete_after(0.0, copied_completion);
        if copied_completion != 0 {
            mach::block_release(copied_completion as *mut _);
        }
        return 0.0;
    }
    let (view, covered) = if allows_cross_shape() && window == key_window() {
        face_an_allowed_way();
        let still_presented = property_get(presenter, "presented") == Some(controller as u64)
            && property_get(controller, "presenting") == Some(presenter as u64);
        let view = property_get(controller, "view").unwrap_or(loaded_view as u64) as Id;
        if !still_presented || view == 0 {
            complete_after(0.0, copied_completion);
            if copied_completion != 0 {
                mach::block_release(copied_completion as *mut _);
            }
            return 0.0;
        }
        let covered = if covered != 0 && view_state(covered).superview == window {
            covered
        } else {
            0
        };
        (view, covered)
    } else {
        (loaded_view, covered)
    };
    property_set(controller, "beingPresented", 1);
    let seconds = if animated { modal_seconds(controller) } else { 0.0 };
    let coordinator = if animated {
        presenting::accompany(presenter, (presenter, controller), window, 0.0)
    } else {
        0
    };
    let hiding = match covered {
        0 => Passing::nobody(),
        _ => Passing::leaving(presenter, covered, animated),
    };
    let showing = Passing::arriving(controller, view, animated);
    place_upright(window, view);
    attach(window, view, None);
    property_set(controller, "presentedInWindow", window as u64);
    if covered != 0 {
        property_set(controller, "coveredView", covered as u64);
    }
    let show_token = if !animated && defer_finish {
        let token = next_modal_token();
        property_set(controller, "pendingShowToken", token);
        token
    } else {
        0
    };
    let finish = move || {
        if show_token != 0 {
            if property_get(controller, "pendingShowToken") != Some(show_token) {
                release_copied_block(copied_completion);
                return;
            }
            property_set(controller, "pendingShowToken", 0);
        }
        if covered != 0 && view_state(covered).superview == window {
            take_out(covered);
        }
        showing.end(|screen| match defer_finish {
            true => did_appear(screen, animated),
            false => shown(screen, animated),
        });
        hiding.end(|screen| match defer_finish {
            true => did_disappear(screen, animated),
            false => gone(screen, animated),
        });
        property_set(controller, "beingPresented", 0);
        presenting::over(coordinator);
        call_copied_block(copied_completion);
        drain_modal_queue(controller, presenter);
    };
    if !animated {
        if defer_finish {
            run_loop::post(run_loop::Work::Queue(Box::new(finish)));
        } else {
            finish();
        }
        return 0.0;
    }
    modal_motion(controller, view, seconds, false);
    presenting::go_along(coordinator);
    modal_end_after(controller, presenter, window, seconds, Box::new(finish));
    seconds
}

/// Runs the next queued modal presentation or dismissal for `controller` or `owner`, if any.
pub(in crate::apple::screens) fn drain_modal_queue(controller: Id, owner: Id) {
    let Some(action) = take_pending_modal(controller, owner) else {
        return;
    };
    run_pending_modal(action);
}

fn run_pending_modal(action: PendingModal) {
    match action {
        PendingModal::Present {
            source,
            presenter,
            controller: next,
            animated,
            copied_completion,
        } => {
            let shown = property_get(presenter, "presented").unwrap_or(0) as Id;
            if shown != 0 {
                refuse(next);
                release_copied_block(copied_completion);
            } else {
                start_present(source, presenter, next, animated, copied_completion, false);
                if !animated {
                    if let Some(dismiss_action) = take_pending_dismiss(next, presenter) {
                        run_pending_modal(dismiss_action);
                    }
                }
            }
            counted::release(next);
            counted::release(presenter);
            counted::release(source);
        }
        PendingModal::Dismiss {
            target,
            owner: dismiss_owner,
            animated,
            copied_completion,
        } => {
            let stack = stack_above(dismiss_owner);
            if stack.is_empty() {
                call_copied_block(copied_completion);
                drain_modal_queue(target, dismiss_owner);
            } else {
                for &item in &stack {
                    property_set(item, "beingDismissed", 1);
                }
                close_presented_inner(dismiss_owner, animated, true, copied_completion, true);
            }
            counted::release(dismiss_owner);
            counted::release(target);
        }
    }
}

/// Tells a screen of ours that asks to hear it that it will not be shown, so its completion is never called.
fn refuse(controller: Id) {
    if runtime::responds(controller, "gamebridgePresentationRefused") {
        runtime::send(controller, "gamebridgePresentationRefused", &[]);
    }
}

/// Links `controller` as presented by `source`, or queues when dismissing/presenting on modern UIKit.
fn present(source: Id, controller: Id, animated: bool, completion: usize) -> bool {
    let this = if controller == 0 {
        source
    } else {
        presenting::presenter_for(source, controller)
    };
    let shown = property_get(this, "presented").unwrap_or(0) as Id;
    if controller != 0 && shown != 0 {
        if defers_appearance() && property_get(shown, "beingDismissed") == Some(1) {
            enqueue_pending_modal(PendingModal::Present {
                source,
                presenter: this,
                controller,
                animated,
                copied_completion: copy_block(completion),
            });
            return true;
        }
        crate::log!("Warning: Attempt to present {controller:#x} on {this:#x} which is already presenting {shown:#x}");
        refuse(controller);
        return false;
    }
    if controller != 0
        && defers_appearance()
        && (property_get(this, "beingPresented") == Some(1)
            || property_get(this, "beingDismissed") == Some(1)
            || is_busy(this))
    {
        enqueue_pending_modal(PendingModal::Present {
            source,
            presenter: this,
            controller,
            animated,
            copied_completion: copy_block(completion),
        });
        return true;
    }
    if controller != 0 && is_busy(this) {
        crate::log!("Warning: Attempt to present {controller:#x} on {this:#x} while a presentation is in progress!");
        refuse(controller);
        return false;
    }
    start_present(source, this, controller, animated, copy_block(completion), true);
    true
}

fn start_present(source: Id, this: Id, controller: Id, animated: bool, copied_completion: usize, defer_start: bool) {
    crate::log!(
        "view controller {this:#x} shows {} {controller:#x} on top",
        string::describe_class_of(controller)
    );
    // Held until its dismissal has finished (UIKit's presenting controller
    // retains what it presents).
    counted::retain(controller);
    property_set(this, "presented", controller as u64);
    if controller == 0 {
        complete_after(0.0, copied_completion);
        release_copied_block(copied_completion);
        return;
    }
    property_set(controller, "presenting", this as u64);
    // As on iOS: the presentation finishes (completion block) before the
    // user can close the screen. The run loop keeps this order.
    if runtime::responds(controller, "gamebridgeShowOverlay") {
        // An alert draws itself over the window; nothing slides in.
        runtime::send(controller, "gamebridgeShowOverlay", &[]);
        complete_after(overlay_seconds(animated), copied_completion);
        release_copied_block(copied_completion);
    } else if runtime::responds(controller, "gamebridgeAnswerShown") {
        // Screens for services this phone doesn't offer have nothing to show.
        complete_after(0.0, copied_completion);
        release_copied_block(copied_completion);
    } else if presenting::is_plain(controller) {
        if defers_appearance() {
            property_set(controller, "beingPresented", 1);
            runtime::send(controller, "view", &[]);
            if defer_start {
                let start_token = next_modal_token();
                property_set(controller, "pendingStartToken", start_token);
                counted::retain(this);
                counted::retain(controller);
                before_layout(Box::new(move || {
                    let still_linked = property_get(controller, "pendingStartToken") == Some(start_token)
                        && property_get(this, "presented") == Some(controller as u64)
                        && property_get(controller, "presenting") == Some(this as u64);
                    if still_linked {
                        property_set(controller, "pendingStartToken", 0);
                        show_presented_with_completion(this, controller, animated, copied_completion, true);
                        put_on_screen(controller);
                    } else {
                        release_copied_block(copied_completion);
                    }
                    counted::release(controller);
                    counted::release(this);
                }));
            } else {
                show_presented_with_completion(this, controller, animated, copied_completion, true);
                put_on_screen(controller);
            }
            return;
        }
        let seconds = show_presented(this, controller, animated);
        complete_after(seconds, copied_completion);
        release_copied_block(copied_completion);
    } else if defers_appearance() {
        property_set(controller, "beingPresented", 1);
        runtime::send(controller, "view", &[]);
        if defer_start {
            let start_token = next_modal_token();
            property_set(controller, "pendingStartToken", start_token);
            counted::retain(this);
            counted::retain(source);
            counted::retain(controller);
            before_layout(Box::new(move || {
                let still_linked = property_get(controller, "pendingStartToken") == Some(start_token)
                    && property_get(this, "presented") == Some(controller as u64)
                    && property_get(controller, "presenting") == Some(this as u64);
                if still_linked {
                    property_set(controller, "pendingStartToken", 0);
                    presenting::show(this, source, controller, animated, copied_completion);
                    put_on_screen(controller);
                }
                release_copied_block(copied_completion);
                counted::release(controller);
                counted::release(source);
                counted::release(this);
            }));
        } else {
            presenting::show(this, source, controller, animated, copied_completion);
            release_copied_block(copied_completion);
            put_on_screen(controller);
        }
        return;
    } else {
        presenting::show(this, source, controller, animated, copied_completion);
        release_copied_block(copied_completion);
    }
    put_on_screen(controller);
}

/// Queues the synthetic dismissal callback for unavailable-service controllers after presentation.
fn answer_shown_later(controller: Id) {
    if controller != 0 && runtime::responds(controller, "gamebridgeAnswerShown") {
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            runtime::send(controller, "gamebridgeAnswerShown", &[]);
        })));
    }
}

extern "C-unwind" fn controller_present(this: Id, _selector: Sel, controller: Id, animated: u8) {
    controller_present_completion(this, 0, controller, animated, 0);
}

extern "C-unwind" fn controller_present_completion(
    this: Id,
    _selector: Sel,
    controller: Id,
    animated: u8,
    completion: usize,
) {
    if controller == 0 {
        let target = string::describe_class_of(this);
        let reason =
            format!("Application tried to present a nil modal view controller on target <{target}: {this:#x}>.");
        return collections::raise_named("NSInvalidArgumentException", reason);
    }
    if present(this, controller, animated != 0, completion) {
        answer_shown_later(controller);
    }
}

extern "C" fn controller_dismiss(this: Id, _selector: Sel, animated: u8) {
    dismiss(this, animated != 0, 0);
}

extern "C" fn controller_dismiss_completion(this: Id, _selector: Sel, animated: u8, completion: usize) {
    dismiss(this, animated != 0, completion);
}

/// A controller inside another is asked for the one around it.
extern "C" fn controller_presenting(this: Id, _selector: Sel) -> Id {
    property_get(around(this, "presenting"), "presenting").unwrap_or(0) as Id
}

extern "C" fn controller_presented(this: Id, _selector: Sel) -> Id {
    property_get(around(this, "presented"), "presented").unwrap_or(0) as Id
}
