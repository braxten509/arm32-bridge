//! Modal `UIViewController` dismissal, stack unlinking, and presentation-controller teardown.
//!
//! Used by `super::presentation` (re-exporting `dismiss`, `close_presented`, `close_shown`) and
//! `super::window`. Uses `super::{appearance_queue, hierarchy, modal_motion, presentation, view, window}`,
//! `controls::presenting`, `core_data::run_loop`, `graphics::geometry`, `shared::{counted, properties}`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: chain lookup helpers (`around`, `stack_above`, `is_busy`), `dismiss`,
//! stack closing (`close_presented`, `close_presented_inner`, `close_shown`), and single-view
//! dismissal (`hide_presented`).

use super::appearance_queue::{before_layout, defers_appearance};
use super::hierarchy::attach;
use super::modal_motion::{
    call_copied_block, cancel_pending_modals, complete_after, copy_block, enqueue_pending_modal, modal_begin,
    modal_busy, modal_end_after, modal_motion, modal_seconds, overlay_seconds, release_copied_block, PendingModal,
};
use super::passing::Passing;
use super::presentation::{drain_modal_queue, shown};
use super::state::view_state;
use super::view::{view_center, view_set_center};
use super::window::{did_appear, did_disappear, disappeared_at_once, take_out};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::controls::presenting::{self, Leaving};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

const MAX_MODAL_STACK_DEPTH: usize = 64;
const MAX_PARENTS: usize = 64;

/// Marks a screen gone: told at once after a transition, else when the turn is done.
fn gone(controller: Id, animated: bool) {
    if animated {
        did_disappear(controller, true);
    } else {
        disappeared_at_once(controller);
    }
}

/// The nearest controller around `controller`, or itself, that has something under `key`; or 0.
pub(super) fn around(controller: Id, key: &'static str) -> Id {
    let mut current = controller;
    for _ in 0..MAX_PARENTS {
        if current == 0 || property_get(current, key).is_some_and(|value| value != 0) {
            return current;
        }
        current = property_get(current, "parentController").unwrap_or(0) as Id;
    }
    0
}

/// Everything presented above `owner`, lowest first.
pub(super) fn stack_above(owner: Id) -> Vec<Id> {
    let mut shown = property_get(owner, "presented").unwrap_or(0) as Id;
    let mut stack = Vec::new();
    while shown != 0 && stack.len() < MAX_MODAL_STACK_DEPTH {
        stack.push(shown);
        shown = property_get(shown, "presented").unwrap_or(0) as Id;
    }
    stack
}

/// Whether a presentation or dismissal by `owner` is under way.
pub(super) fn is_busy(owner: Id) -> bool {
    modal_busy(owner) || presenting::is_busy(owner)
}

/// Dismisses controllers presented by `this` or one around it, or `this` itself when they present nothing.
///
/// On modern UIKit, queues behind an in-flight presentation or dismissal; on older iOS refuses while busy.
pub(super) fn dismiss(this: Id, animated: bool, completion: usize) {
    let owner = match around(this, "presented") {
        0 => match around(this, "presenting") {
            0 => 0,
            shown => property_get(shown, "presenting").unwrap_or(0) as Id,
        },
        presenter => presenter,
    };
    if !defers_appearance() && (is_busy(this) || (owner != 0 && is_busy(owner))) {
        crate::log!(
            "Warning: Attempt to dismiss from view controller {this:#x} while a presentation or dismiss is in progress!"
        );
        return;
    }
    if owner == 0 {
        complete_after(0.0, completion);
        return;
    }
    if defers_appearance() {
        let stack = stack_above(owner);
        if stack
            .iter()
            .any(|&item| runtime::responds(item, "gamebridgeHideOverlay"))
        {
            close_presented(owner, animated, true, completion);
            return;
        }
        let in_flight = is_busy(this)
            || is_busy(owner)
            || stack.iter().any(|&item| {
                property_get(item, "beingPresented") == Some(1)
                    || property_get(item, "beingDismissed") == Some(1)
                    || is_busy(item)
            });
        let copied = copy_block(completion);
        if in_flight {
            enqueue_pending_modal(PendingModal::Dismiss {
                target: this,
                owner,
                animated,
                copied_completion: copied,
            });
            return;
        }
        for &item in &stack {
            property_set(item, "beingDismissed", 1);
        }
        counted::retain(owner);
        before_layout(Box::new(move || {
            close_presented_inner(owner, animated, true, copied, true);
            counted::release(owner);
        }));
    } else {
        close_presented(owner, animated, true, completion);
    }
}

/// Closes every controller presented above `owner`, top first, and restores `owner`'s view if requested.
///
/// Only the top-most presented screen animates out; intermediate screens are removed immediately.
pub(super) fn close_presented(owner: Id, animated: bool, restore: bool, completion: usize) {
    if !restore {
        let mut stale = stack_above(owner);
        stale.push(owner);
        cancel_pending_modals(&stale);
    }
    let copied = copy_block(completion);
    close_presented_inner(owner, animated, restore, copied, false);
}

fn unlink_closed(owner: Id, closed: &[Id]) {
    if closed
        .first()
        .is_some_and(|&first| property_get(owner, "presented") == Some(first as u64))
    {
        property_set(owner, "presented", 0);
    }
    for &shown in closed {
        property_set(shown, "presenting", 0);
        property_set(shown, "presented", 0);
        property_set(shown, "onScreen", 0);
        property_set(shown, "beingPresented", 0);
        property_set(shown, "beingDismissed", 0);
        property_set(shown, "pendingStartToken", 0);
        property_set(shown, "pendingShowToken", 0);
        _ = counted::autorelease(shown);
    }
}

pub(super) fn close_presented_inner(
    owner: Id,
    animated: bool,
    restore: bool,
    copied_completion: usize,
    defer_finish: bool,
) {
    let mut closed = stack_above(owner);
    for &controller in &closed {
        property_set(controller, "pendingStartToken", 0);
        property_set(controller, "pendingShowToken", 0);
    }
    let is_overlay = |controller: Id| runtime::responds(controller, "gamebridgeHideOverlay");
    let lowest = closed.iter().copied().find(|&controller| !is_overlay(controller));
    if lowest.is_some_and(presenting::is_shown_so) {
        let done = move |_| {
            if defer_finish {
                call_copied_block(copied_completion);
            } else {
                complete_after(0.0, copied_completion);
                release_copied_block(copied_completion);
            }
        };
        return close_shown(owner, animated, restore, Box::new(done));
    }
    closed.retain(|&controller| {
        let is_shown_so = presenting::is_shown_so(controller);
        if is_shown_so {
            hide_above(controller, false);
        }
        !is_shown_so
    });
    let mut seconds = 0.0f64;
    let mut screens = Vec::new();
    for &controller in closed.iter().rev() {
        if is_overlay(controller) {
            seconds = seconds.max(hide_presented(
                controller,
                controller,
                0,
                animated,
                false,
                false,
                0,
                Vec::new(),
            ));
        } else {
            screens.push(controller);
        }
    }
    screens.reverse();
    let bottom = screens.first().copied().unwrap_or(0);
    if screens.is_empty() {
        unlink_closed(owner, &closed);
        if defer_finish {
            run_loop::post(run_loop::Work::Queue(Box::new(move || {
                call_copied_block(copied_completion);
                drain_modal_queue(owner, owner);
            })));
        } else {
            complete_after(seconds, copied_completion);
            release_copied_block(copied_completion);
        }
        return;
    }
    let last_index = screens.len() - 1;
    let mut closed_slot = Some(closed);
    for (index, &controller) in screens.iter().enumerate().rev() {
        let top = index == last_index;
        let to_unlink = if top {
            closed_slot.take().unwrap_or_default()
        } else {
            Vec::new()
        };
        let completion_here = if top { copied_completion } else { 0 };
        seconds = seconds.max(hide_presented(
            controller,
            if top { bottom } else { controller },
            if top { owner } else { 0 },
            animated && top,
            restore && top,
            defer_finish && top,
            completion_here,
            to_unlink,
        ));
    }
}

/// Hides something that lies above another screen that goes as well.
fn hide_above(controller: Id, animated: bool) {
    let owner = property_get(controller, "presenting").unwrap_or(0) as Id;
    if presenting::is_shown_so(controller) {
        let leaving = Leaving {
            owner,
            is_animated: animated,
            restores: false,
            steering: 0,
            done: Box::new(move |_| presenting::unlink(owner, controller)),
        };
        presenting::hide(controller, leaving);
    } else {
        hide_presented(controller, controller, 0, animated, false, false, 0, Vec::new());
        presenting::unlink(owner, controller);
    }
}

/// Closes a screen that a presentation controller shows, with all above it; `done` hears whether it is gone.
pub(in crate::apple::screens) fn close_shown(
    owner: Id,
    animated: bool,
    restore: bool,
    done: Box<dyn FnOnce(bool) + Send>,
) {
    let stack = stack_above(owner);
    let Some(&lowest) = stack.first() else {
        return done(true);
    };
    for (index, &controller) in stack.iter().enumerate().skip(1).rev() {
        hide_above(controller, animated && index + 1 == stack.len());
    }
    let leaving = Leaving {
        owner,
        is_animated: animated,
        restores: restore,
        steering: 0,
        done: Box::new(move |is_finished| {
            if is_finished {
                presenting::unlink(owner, lowest);
            }
            property_set(lowest, "beingDismissed", 0);
            done(is_finished);
            drain_modal_queue(lowest, owner);
        }),
    };
    presenting::hide(lowest, leaving);
}

/// Removes a presented controller's view from its window and optionally restores the covered view.
#[allow(clippy::too_many_arguments)]
fn hide_presented(
    controller: Id,
    bottom: Id,
    uncovered: Id,
    animated: bool,
    restore: bool,
    defer_finish: bool,
    copied_completion: usize,
    to_unlink: Vec<Id>,
) -> f64 {
    modal_begin(controller);
    if runtime::responds(controller, "gamebridgeHideOverlay") {
        runtime::send(controller, "gamebridgeHideOverlay", &[]);
        return overlay_seconds(animated);
    }
    let Some(window) = property_get(controller, "presentedInWindow")
        .map(|window| window as Id)
        .filter(|&window| window != 0)
    else {
        if !to_unlink.is_empty() {
            unlink_closed(uncovered, &to_unlink);
        }
        if copied_completion != 0 {
            if defer_finish {
                run_loop::post(run_loop::Work::Queue(Box::new(move || {
                    call_copied_block(copied_completion);
                    drain_modal_queue(controller, uncovered);
                })));
            } else {
                complete_after(0.0, copied_completion);
                release_copied_block(copied_completion);
            }
        } else if defer_finish {
            drain_modal_queue(controller, uncovered);
        }
        return 0.0;
    };
    let view = property_get(controller, "view").unwrap_or(0) as Id;
    let covered = property_get(bottom, "coveredView").unwrap_or(0) as Id;
    property_set(bottom, "coveredView", 0);
    property_set(controller, "beingDismissed", 1);
    let in_window = view != 0 && view_state(view).superview == window;
    let seconds = if animated && in_window {
        modal_seconds(controller)
    } else {
        0.0
    };
    let coordinator = if seconds > 0.0 {
        presenting::accompany(uncovered, (controller, uncovered), window, 0.0)
    } else {
        0
    };
    let hiding = Passing::leaving(controller, view, animated);
    let showing = match restore && covered != 0 {
        true => Passing::arriving(uncovered, covered, animated),
        false => Passing::nobody(),
    };
    if restore && covered != 0 && view_state(covered).superview != window {
        let index = view_state(window).subviews.iter().position(|&child| child == view);
        attach(window, covered, index);
    }
    property_set(controller, "presentedInWindow", 0);
    property_set(controller, "coveredView", 0);
    let center = if view != 0 {
        view_center(view, 0)
    } else {
        Point::default()
    };
    let finish = move || {
        if view != 0 && view_state(view).superview == window {
            take_out(view);
        }
        if seconds > 0.0 {
            view_set_center(view, 0, center);
        }
        presenting::over(coordinator);
        showing.end(|screen| match defer_finish {
            true => did_appear(screen, animated),
            false => shown(screen, animated),
        });
        hiding.end(|screen| match defer_finish {
            true => did_disappear(screen, animated),
            false => gone(screen, animated),
        });
        if !to_unlink.is_empty() {
            unlink_closed(uncovered, &to_unlink);
        }
        property_set(controller, "beingDismissed", 0);
        if defer_finish || seconds > 0.0 {
            call_copied_block(copied_completion);
        } else {
            complete_after(0.0, copied_completion);
            release_copied_block(copied_completion);
        }
        if defer_finish || seconds > 0.0 {
            drain_modal_queue(controller, uncovered);
        }
    };
    if seconds > 0.0 {
        modal_motion(controller, view, seconds, true);
        presenting::go_along(coordinator);
        modal_end_after(controller, uncovered, window, seconds, Box::new(finish));
    } else if defer_finish {
        run_loop::post(run_loop::Work::Queue(Box::new(finish)));
    } else {
        finish();
    }
    seconds
}
