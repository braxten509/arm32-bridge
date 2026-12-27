//! Shows a screen through its presentation controller.
//!
//! Used by `screens::views::presentation` for everything but plain full screens. Uses `super::{container, controller,
//! hiding, motions, styles, transition}`, `controls::helpers`, `screens::views` and `shared`.
//!
//! Main parts, in order: `show`, the container, who moves it, and the end.

use super::container;
use super::controller::{lay_out_now, place_of, says, view_of};
use super::motions::{animator, Motion};
use super::popovers;
use super::styles::{self, fitted};
use super::transition::{self, begin, change_plan, room_in, Done, Places, Plan};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{class_is, get_id, set_frame, tell};
use crate::apple::screens::views::{
    appeared_at_once, attach, complete_after, defers_appearance, did_appear, did_disappear, disappeared_at_once,
    drain_modal_queue, key_window, leaves_after_all, next_modal_token, place_upright, stays_after_all, take_out,
    view_state, will_appear, will_disappear, window_of, window_turn,
};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach;

/// Kept by a screen while it is shown this way: its presentation controller, the style it really has, and the
/// view of the presenting controller that was taken away for it.
pub(super) const SHOWN_BY: &str = "shownBy";
pub(super) const COVERED: &str = "coveredForIt";

/// Whether a screen is shown by a presentation controller now.
pub(in crate::apple::screens) fn is_shown_so(screen: Id) -> bool {
    get_id(screen, SHOWN_BY) != 0
}

/// Who took part in a showing, for its end.
#[derive(Clone, Copy)]
struct Parts {
    presentation: Id,
    screen: Id,
    presenting: Id,
    covered: Id,
    is_animated: bool,
    /// Whether the two were told that they come and go.
    comes: bool,
    goes: bool,
}

/// Shows `screen` for `presenting`; `completion` is called at the end.
pub(in crate::apple::screens) fn show(presenting: Id, source: Id, screen: Id, is_animated: bool, completion: usize) {
    let own = styles::of(screen, presenting, source);
    let (presentation, shown) = fitted(own, screen, presenting);
    let presenting_view = runtime::send(presenting, "view", &[]);
    let window = match window_of(presenting_view) {
        0 => key_window(),
        window => window,
    };
    property_set_object(screen, SHOWN_BY, presentation);
    if window == 0 {
        return complete_after(0.0, completion); // Nothing is on screen yet.
    }
    let container = place_container(presentation, presenting_view, window);
    let view = view_of(presentation);
    let removes = says(presentation, "shouldRemovePresentersView");
    let covered = if removes && view_state(presenting_view).superview != 0 {
        presenting_view
    } else {
        0
    };
    let plan = Plan {
        owner: presenting,
        from: presenting,
        to: shown,
        from_view: covered,
        to_view: view,
        container,
        style: runtime::send(presentation, "presentationStyle", &[]) as isize,
        ..Plan::default()
    };
    let parts = Parts {
        presentation,
        screen: shown,
        presenting,
        covered,
        is_animated,
        comes: false,
        goes: false,
    };
    let completion = if completion == 0 {
        0
    } else {
        mach::block_copy(completion as *mut _) as usize
    };
    property_set(shown, "beingPresented", 1);
    property_set(shown, "presenting", presenting as u64);
    if !is_animated {
        return at_once(parts, container, view, completion);
    }
    let (mover, steering) = movers(presentation, screen, presenting, source);
    // The end needs to know who was told, which is known only after the transition began.
    let told = std::sync::Arc::new(std::sync::Mutex::new((false, false)));
    let known = told.clone();
    let done: Done = Box::new(move |is_finished| {
        let (comes, goes) = *known.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        end(Parts { comes, goes, ..parts }, is_finished, completion);
    });
    let context = begin(
        Plan {
            animator: 0,
            steering,
            seconds: Some(0.0),
            ..plan
        },
        done,
    );
    tell(
        get_id(presentation, "delegate"),
        "presentationController:willPresentWithAdaptiveStyle:transitionCoordinator:",
        &[presentation, adaptive_style(own, presentation) as usize, context],
    );
    popovers::prepare(presentation);
    runtime::send(presentation, "presentationTransitionWillBegin", &[]);
    let goes = covered != 0 && will_disappear(presenting, true);
    let comes = will_appear(shown, true);
    *told.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = (comes, goes);
    let places = places(presentation, container, covered);
    change_plan(context, |plan| {
        plan.animator = mover;
        plan.places = places;
    });
    transition::start(context);
}

/// "None" when a screen keeps its own style.
fn adaptive_style(own: Id, presentation: Id) -> isize {
    if own == presentation {
        super::controller::NO_STYLE
    } else {
        runtime::send(presentation, "presentationStyle", &[]) as isize
    }
}

fn places(presentation: Id, container: Id, covered: Id) -> Places {
    let from = if covered == 0 {
        room_in(container)
    } else {
        view_state(covered).frame
    };
    Places {
        from_start: from,
        from_end: if covered == 0 { from } else { Rect::default() },
        to_start: Rect::default(),
        to_end: place_of(presentation),
    }
}

// ----- The container -----

/// Puts a new container over the window's content, or over the view of the controller it belongs to.
fn place_container(presentation: Id, presenting_view: Id, window: Id) -> Id {
    let above = view_state(presenting_view).superview;
    let is_inside = above != 0 && above != window && !says(presentation, "shouldPresentInFullscreen");
    let room = if is_inside {
        view_state(presenting_view).frame
    } else {
        room_in(window)
    };
    let container = container::make(presentation, room);
    if is_inside {
        runtime::send(above, "insertSubview:aboveSubview:", &[container, presenting_view]);
    } else {
        // Turned as the root's view is, in an old app's upright window.
        if window_turn().is_some() || room.size.width <= 0.0 || room.size.height <= 0.0 {
            place_upright(window, container);
        }
        attach(window, container, None);
    }
    property_set_object(presentation, "containerView", container);
    counted::release(container);
    container
}

// ----- Who moves it -----

/// A program's animator and what steers it, or one of ours for the screen's `modalTransitionStyle`.
fn movers(presentation: Id, screen: Id, presenting: Id, source: Id) -> (Id, Id) {
    let delegate = get_id(screen, "transitioningDelegate");
    let question = "animationControllerForPresentedController:presentingController:sourceController:";
    let custom = tell(delegate, question, &[screen, presenting, source]).unwrap_or(0);
    let mover = if custom != 0 {
        custom
    } else {
        animator(usual_motion(presentation, screen), presentation, false)
    };
    let question = "interactionControllerForPresentation:";
    (mover, tell(delegate, question, &[mover]).unwrap_or(0))
}

pub(super) fn usual_motion(presentation: Id, screen: Id) -> Motion {
    if class_is(presentation, popovers::CLASS) {
        Motion::Popover
    } else {
        Motion::of_style(runtime::send(screen, "modalTransitionStyle", &[]) as isize)
    }
}

// ----- The end -----

fn at_once(parts: Parts, container: Id, view: Id, completion: usize) {
    let presentation = parts.presentation;
    popovers::prepare(presentation);
    runtime::send(presentation, "presentationTransitionWillBegin", &[]);
    let goes = parts.covered != 0 && will_disappear(parts.presenting, false);
    let comes = will_appear(parts.screen, false);
    set_frame(view, place_of(presentation));
    runtime::send(container, "addSubview:", &[view]);
    lay_out_now(presentation);
    let updated = Parts { comes, goes, ..parts };
    if defers_appearance() {
        let show_token = next_modal_token();
        property_set(updated.screen, "pendingShowToken", show_token);
        run_loop::post(run_loop::Work::Queue(Box::new(move || {
            if property_get(updated.screen, "pendingShowToken") != Some(show_token) {
                if completion != 0 {
                    mach::block_release(completion as *mut _);
                }
                return;
            }
            property_set(updated.screen, "pendingShowToken", 0);
            end_deferred(updated, completion);
        })));
    } else {
        end(updated, true, completion);
    }
}

fn end_deferred(parts: Parts, completion: usize) {
    let Parts {
        presentation,
        screen,
        presenting,
        covered,
        ..
    } = parts;
    if covered != 0 {
        property_set_object(screen, COVERED, covered);
        take_out(covered);
    }
    runtime::send(presentation, "presentationTransitionDidEnd:", &[1]);
    if parts.comes {
        did_appear(screen, false);
    }
    if parts.goes {
        did_disappear(presenting, false);
    }
    property_set(screen, "beingPresented", 0);
    if completion != 0 {
        unsafe { mach::call_block(completion) };
        mach::block_release(completion as *mut _);
    }
    drain_modal_queue(screen, presenting);
}

fn end(parts: Parts, is_finished: bool, completion: usize) {
    let Parts {
        presentation,
        screen,
        presenting,
        covered,
        is_animated,
        ..
    } = parts;
    if is_finished {
        if covered != 0 {
            property_set_object(screen, COVERED, covered);
            take_out(covered);
        }
        runtime::send(presentation, "presentationTransitionDidEnd:", &[1]);
        match (parts.comes, is_animated) {
            (true, true) => did_appear(screen, true),
            (true, false) => appeared_at_once(screen),
            _ => {}
        }
        match (parts.goes, is_animated) {
            (true, true) => did_disappear(presenting, true),
            (true, false) => disappeared_at_once(presenting),
            _ => {}
        }
    } else {
        runtime::send(presentation, "presentationTransitionDidEnd:", &[0]);
        super::hiding::remove(presentation, screen);
        if parts.comes {
            leaves_after_all(screen);
        }
        if parts.goes {
            stays_after_all(presenting);
        }
        super::hiding::unlink(presenting, screen);
    }
    property_set(screen, "beingPresented", 0);
    if completion != 0 {
        if is_animated {
            // SAFETY: our copy of the program's block, which takes nothing.
            unsafe { mach::call_block(completion) };
        } else {
            complete_after(0.0, completion);
        }
        mach::block_release(completion as *mut _);
    }
    drain_modal_queue(screen, presenting);
}
