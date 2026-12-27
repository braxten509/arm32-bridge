//! Modal `UIViewController` presentation and dismissal, with plain full screens done here.
//!
//! Used by `views::mod` (re-exporting `modal_transition_running`), `views::controller`
//! (`register_methods`), `views::window` (`close_presented`), and `screens::touch`.
//!
//! Uses `super::{animations, hierarchy, screen, transitions, view, window}`, `controls::presenting`,
//! `crate::apple::core_data::{run_loop, string}`, `crate::apple::graphics::{animation, geometry}`,
//! `crate::apple::shared::{counted, object, properties}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: modal timing constants and pending-transition state,
//! `modal_transition_running`, `register_methods`, sibling presentation/dismissal entry points,
//! modal animation helpers, and Objective-C presentation/dismissal methods.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use super::animations::{view_curve, view_timing};
use super::hierarchy::{attach, window_of};
use super::screen::{place_upright, screen_points, window_turn};
use super::transitions::add_view_transition;
use super::view::{view_center, view_layer, view_set_center, view_state};
use super::window::{
    appeared_at_once, did_appear, did_disappear, disappeared_at_once, key_window, put_on_screen, take_out, will_appear,
    will_disappear,
};
use crate::apple::core_data::{run_loop, string};
use crate::apple::graphics::animation::{self, Value};
use crate::apple::graphics::geometry::{self, Point, IDENTITY};
use crate::apple::screens::controls::presenting::{self, Leaving};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

const MODAL_STYLE_COVER_VERTICAL: usize = 0;
const MODAL_STYLE_FLIP_HORIZONTAL: isize = 1;
const MODAL_STYLE_PARTIAL_CURL: isize = 3;
const MODAL_DURATION_DEFAULT: f64 = 0.4;
const MODAL_DURATION_FLIP: f64 = 0.7;
const MODAL_DURATION_CURL: f64 = 0.6;
/// How long a controller drawn over the window (an alert) takes to come or go.
const OVERLAY_SECONDS: f64 = 0.25;
const MAX_MODAL_STACK_DEPTH: usize = 64;
const MAX_PARENTS: usize = 64;

/// A modal transition whose completion callback has not yet fired.
///
/// If a newer transition starts for the same `controller`, the older entry runs first so a late
/// timer never alters what the newer transition placed on screen.
struct ModalEnd {
    controller: Id,
    owner: Id,
    window: Id,
    number: u64,
    end: Box<dyn FnOnce() + Send>,
}

static MODAL_ENDS: Mutex<Vec<ModalEnd>> = Mutex::new(Vec::new());
static MODAL_COUNT: AtomicU64 = AtomicU64::new(0);

/// Reports whether a modal presentation or dismissal animation is active in `window`.
///
/// While active, UIKit's transition view blocks new touches in that window.
pub fn modal_transition_running(window: Id) -> bool {
    let is_running = MODAL_ENDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .any(|end| end.window == window);
    is_running || presenting::blocks_touches(window)
}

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

/// Schedules a zero-argument completion block after `seconds` (or next run-loop turn if `0`).
pub(in crate::apple::screens) fn complete_after(seconds: f64, completion: usize) {
    if completion == 0 {
        return;
    }
    let block = mach::block_copy(completion as *mut _) as usize;
    if seconds > 0.0 {
        run_loop::post_after(
            seconds,
            Box::new(move || {
                let header = block as *const BlockHeader;
                let invoke: extern "C" fn(usize) = unsafe { std::mem::transmute((*header).invoke) };
                invoke(block);
                mach::block_release(block as *mut _);
            }),
        );
    } else {
        // A main-queue block; our copy goes once it ran (UIViewControllerAction's copy + autorelease).
        run_loop::post(run_loop::Work::Queue(Box::new(move || {
            unsafe { mach::call_block(block) };
            mach::block_release(block as *mut _);
        })));
    }
}

/// Marks a screen shown: told at once after a transition, else when the turn is done.
fn shown(controller: Id, animated: bool) {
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
        return 0.0; // nothing is on screen yet: only linked
    }
    modal_begin(controller);
    let covered = if presenter_view != 0 && view_state(presenter_view).superview == window {
        presenter_view
    } else {
        0
    };
    let view = runtime::send(controller, "view", &[]);
    if view == 0 {
        return 0.0;
    }
    property_set(controller, "beingPresented", 1);
    let seconds = if animated { modal_seconds(controller) } else { 0.0 };
    let coordinator = if animated {
        presenting::accompany(presenter, (presenter, controller), window, seconds)
    } else {
        0
    };
    let hiding = covered != 0 && will_disappear(presenter, animated);
    let showing = will_appear(controller, animated);
    // It fills the screen as the root's view does (turned in an old app's
    // upright window).
    place_upright(window, view);
    attach(window, view, None);
    property_set(controller, "presentedInWindow", window as u64);
    if covered != 0 {
        property_set(controller, "coveredView", covered as u64);
    }
    let finish = move || {
        if covered != 0 && view_state(covered).superview == window {
            take_out(covered);
        }
        if showing {
            shown(controller, animated);
        }
        if hiding {
            gone(presenter, animated);
        }
        presenting::over(coordinator);
    };
    if !animated {
        finish();
        return 0.0;
    }
    modal_motion(controller, view, seconds, false);
    presenting::go_along(coordinator);
    modal_end_after(controller, presenter, window, seconds, Box::new(finish));
    seconds
}

/// Dismisses controllers presented by `this` or one around it, or `this` itself when they present nothing.
///
/// Refuses, and never calls `completion`, while a modal transition is already in progress.
pub(super) fn dismiss(this: Id, animated: bool, completion: usize) {
    let owner = match around(this, "presented") {
        0 => match around(this, "presenting") {
            0 => 0,
            shown => property_get(shown, "presenting").unwrap_or(0) as Id,
        },
        presenter => presenter,
    };
    if is_busy(this) || (owner != 0 && is_busy(owner)) {
        crate::log!(
            "Warning: Attempt to dismiss from view controller {this:#x} while a presentation or dismiss is in progress!"
        );
        return;
    }
    if owner == 0 {
        complete_after(0.0, completion);
    } else {
        close_presented(owner, animated, true, completion);
    }
}

/// The nearest controller around `controller`, or itself, that has something under `key`; or 0.
fn around(controller: Id, key: &'static str) -> Id {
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
fn stack_above(owner: Id) -> Vec<Id> {
    let mut shown = property_get(owner, "presented").unwrap_or(0) as Id;
    let mut stack = Vec::new();
    while shown != 0 && stack.len() < MAX_MODAL_STACK_DEPTH {
        stack.push(shown);
        shown = property_get(shown, "presented").unwrap_or(0) as Id;
    }
    stack
}

/// Closes every controller presented above `owner`, top first, and restores `owner`'s view if requested.
///
/// Only the top-most presented screen animates out; intermediate screens are removed immediately.
pub(super) fn close_presented(owner: Id, animated: bool, restore: bool, completion: usize) {
    let mut closed = stack_above(owner);
    let is_overlay = |controller: Id| runtime::responds(controller, "gamebridgeHideOverlay");
    let lowest = closed.iter().copied().find(|&controller| !is_overlay(controller));
    if lowest.is_some_and(presenting::is_shown_so) {
        let block = if completion == 0 {
            0
        } else {
            mach::block_copy(completion as *mut _) as usize
        };
        let done = move |_| {
            complete_after(0.0, block);
            mach::block_release(block as *mut _);
        };
        return close_shown(owner, animated, restore, Box::new(done));
    }
    // Sheets and the like above a plain screen go at once; the plain one below them is what moves.
    closed.retain(|&controller| {
        let is_shown_so = presenting::is_shown_so(controller);
        if is_shown_so {
            hide_above(controller, false);
        }
        !is_shown_so
    });
    property_set(owner, "presented", 0);
    // Hide any alert overlays first, then dismiss the remaining screens top first so
    // the top non-overlay screen restores `owner`'s covered view instead of an overlay
    // swallowing `restore = true`.
    let mut seconds = 0.0f64;
    let mut screens = Vec::new();
    for &controller in closed.iter().rev() {
        if is_overlay(controller) {
            seconds = seconds.max(hide_presented(controller, controller, 0, animated, false));
        } else {
            screens.push(controller);
        }
    }
    screens.reverse();
    let bottom = screens.first().copied().unwrap_or(0);
    for (index, &controller) in screens.iter().enumerate().rev() {
        let top = index + 1 == screens.len();
        seconds = seconds.max(hide_presented(
            controller,
            if top { bottom } else { controller },
            if top { owner } else { 0 },
            animated && top,
            restore && top,
        ));
    }
    for &shown in &closed {
        property_set(shown, "presenting", 0);
        property_set(shown, "presented", 0);
        property_set(shown, "onScreen", 0); // shown again later: announced again
    }
    // The presenters let go once the dismissal has finished: autoreleased
    // then, so the controllers outlive the turn (a controller that dismissed
    // itself is still running).
    let let_go = move || closed.iter().for_each(|&shown| _ = counted::autorelease(shown));
    if seconds > 0.0 {
        run_loop::post_after(seconds, Box::new(let_go));
    } else {
        let_go();
    }
    complete_after(seconds, completion);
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
        hide_presented(controller, controller, 0, animated, false);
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
            done(is_finished);
        }),
    };
    presenting::hide(lowest, leaving);
}

/// Completes any still-running modal transition for `controller` before a new one starts.
fn modal_begin(controller: Id) {
    let older: Vec<ModalEnd> = {
        let mut ends = MODAL_ENDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (older, rest) = std::mem::take(&mut *ends)
            .into_iter()
            .partition(|end| end.controller == controller);
        *ends = rest;
        older
    };
    for older in older {
        (older.end)();
    }
}

/// Schedules `end` to run after `seconds` while marking `owner` busy and blocking `window` touches.
fn modal_end_after(controller: Id, owner: Id, window: Id, seconds: f64, end: Box<dyn FnOnce() + Send>) {
    let number = MODAL_COUNT.fetch_add(1, Ordering::Relaxed);
    MODAL_ENDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(ModalEnd {
            controller,
            owner,
            window,
            number,
            end,
        });
    run_loop::post_after(
        seconds,
        Box::new(move || {
            let end = {
                let mut ends = MODAL_ENDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                ends.iter()
                    .position(|end| end.number == number)
                    .map(|index| ends.remove(index).end)
            };
            if let Some(end) = end {
                end();
            }
        }),
    );
}

fn modal_busy(owner: Id) -> bool {
    MODAL_ENDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .any(|end| end.owner == owner)
}

/// Returns UIKit's default modal transition duration for `controller`'s `modalTransitionStyle`.
fn modal_seconds(controller: Id) -> f64 {
    match runtime::send(controller, "modalTransitionStyle", &[]) as isize {
        MODAL_STYLE_FLIP_HORIZONTAL => MODAL_DURATION_FLIP,
        MODAL_STYLE_PARTIAL_CURL => MODAL_DURATION_CURL,
        _ => MODAL_DURATION_DEFAULT,
    }
}

/// Runs the entry or exit animation for a presented view according to `modalTransitionStyle`.
///
/// Cover-vertical slides the view to or from one screen height below; flip, cross-dissolve,
/// and partial curl attach a `CATransition` to the enclosing window's layer.
fn modal_motion(controller: Id, view: Id, seconds: f64, off: bool) {
    let style = runtime::send(controller, "modalTransitionStyle", &[]);
    if style != MODAL_STYLE_COVER_VERTICAL {
        let transition = match (style, off) {
            (1, false) => 2,
            (1, true) => 1,
            (3, false) => 3,
            (3, true) => 4,
            _ => 5,
        };
        let window = window_of(view);
        if window != 0 {
            add_view_transition(view_layer(window, 0), transition, seconds, view_curve(0));
        }
        if off && view_state(view).superview != 0 {
            take_out(view);
        }
        return;
    }
    // One screen height down on screen, in window points (an old app's window is turned).
    let (_, high, _) = screen_points();
    let back = window_turn().and_then(geometry::invert).unwrap_or(IDENTITY);
    let (start_x, start_y) = geometry::apply(back, 0.0, 0.0);
    let (end_x, end_y) = geometry::apply(back, 0.0, high);
    let center = view_center(view, 0);
    let below = Point {
        x: center.x + end_x - start_x,
        y: center.y + end_y - start_y,
    };
    let from = if off {
        view_set_center(view, 0, below);
        center
    } else {
        below
    };
    let layer = view_layer(view, 0);
    animation::animate_view_change(
        layer,
        "position",
        Value::Point(from),
        view_timing(seconds, 0.0, 0).timing,
    );
}

fn overlay_seconds(animated: bool) -> f64 {
    if animated {
        OVERLAY_SECONDS
    } else {
        0.0
    }
}

/// Whether a presentation or dismissal by `owner` is under way.
fn is_busy(owner: Id) -> bool {
    modal_busy(owner) || presenting::is_busy(owner)
}

/// Links `controller` as presented by `source`, or the controller around it that presents for it, and shows it.
///
/// Refused while that one is busy or presents something already; the completion never runs then, as UIKit's.
fn present(source: Id, controller: Id, animated: bool, completion: usize) -> bool {
    let this = if controller == 0 {
        source
    } else {
        presenting::presenter_for(source, controller)
    };
    let shown = property_get(this, "presented").unwrap_or(0) as Id;
    if controller != 0 && shown != 0 {
        crate::log!("Warning: Attempt to present {controller:#x} on {this:#x} which is already presenting {shown:#x}");
        return false;
    }
    if controller != 0 && is_busy(this) {
        crate::log!("Warning: Attempt to present {controller:#x} on {this:#x} while a presentation is in progress!");
        return false;
    }
    crate::log!(
        "view controller {this:#x} shows {} {controller:#x} on top",
        string::describe_class_of(controller)
    );
    // Held until its dismissal has finished (UIKit's presenting controller
    // retains what it presents).
    counted::retain(controller);
    property_set(this, "presented", controller as u64);
    if controller == 0 {
        complete_after(0.0, completion);
        return true;
    }
    property_set(controller, "presenting", this as u64);
    // As on iOS: the presentation finishes (completion block) before the
    // user can close the screen. The run loop keeps this order.
    if runtime::responds(controller, "gamebridgeShowOverlay") {
        // An alert draws itself over the window; nothing slides in.
        runtime::send(controller, "gamebridgeShowOverlay", &[]);
        complete_after(overlay_seconds(animated), completion);
    } else if runtime::responds(controller, "gamebridgeAnswerShown") {
        // Screens for services this phone doesn't offer have nothing to show.
        complete_after(0.0, completion);
    } else if presenting::is_plain(controller) {
        complete_after(show_presented(this, controller, animated), completion);
    } else {
        presenting::show(this, source, controller, animated, completion);
    }
    put_on_screen(controller);
    true
}

/// Removes a presented controller's view from its window and optionally restores the covered view.
fn hide_presented(controller: Id, bottom: Id, uncovered: Id, animated: bool, restore: bool) -> f64 {
    modal_begin(controller);
    if runtime::responds(controller, "gamebridgeHideOverlay") {
        runtime::send(controller, "gamebridgeHideOverlay", &[]);
        return overlay_seconds(animated);
    }
    let Some(window) = property_get(controller, "presentedInWindow")
        .map(|window| window as Id)
        .filter(|&window| window != 0)
    else {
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
        presenting::accompany(uncovered, (controller, uncovered), window, seconds)
    } else {
        0
    };
    let hiding = will_disappear(controller, animated);
    let showing = restore && covered != 0 && will_appear(uncovered, animated);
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
            // Back where it was, for a later presentation.
            view_set_center(view, 0, center);
        }
        if showing {
            shown(uncovered, animated);
        }
        if hiding {
            gone(controller, animated);
        }
        presenting::over(coordinator);
    };
    if seconds > 0.0 {
        modal_motion(controller, view, seconds, true);
        presenting::go_along(coordinator);
        // Only the top screen closes animated: `uncovered` is the dismissing one.
        modal_end_after(controller, uncovered, window, seconds, Box::new(finish));
    } else {
        finish();
    }
    seconds
}

/// Queues the synthetic dismissal callback for unavailable-service controllers after presentation.
fn answer_shown_later(controller: Id) {
    if controller != 0 && runtime::responds(controller, "gamebridgeAnswerShown") {
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            runtime::send(controller, "gamebridgeAnswerShown", &[]);
        })));
    }
}

extern "C" fn controller_present(this: Id, _selector: Sel, controller: Id, animated: u8) {
    controller_present_completion(this, 0, controller, animated, 0);
}

extern "C" fn controller_present_completion(this: Id, _selector: Sel, controller: Id, animated: u8, completion: usize) {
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
