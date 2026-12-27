//! Takes a screen away that a presentation controller shows.
//!
//! Used by `screens::views::presentation`, `super::{showing, sheet_pulling, popovers}`. Uses `super::{container,
//! controller, motions, showing, transition}`, `controls::helpers`, `screens::views` and `shared`.
//!
//! Main parts, in order: `hide`, who moves it, the end, and closing it because somebody tapped beside it.

use super::controller::{container_of, presented_of, says, view_of};
use super::motions::animator;
use super::showing::{usual_motion, COVERED, SHOWN_BY};
use super::transition::{self, begin, change_plan, room_in, Done, Places, Plan};
use super::{container, sheet_look};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{get_flag, get_id, tell};
use crate::apple::screens::views::{
    appeared_at_once, attach, close_shown, defers_appearance, did_appear, did_disappear, disappeared_at_once,
    leaves_after_all, stays_after_all, take_out, view_state, will_appear, will_disappear,
};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};

/// How a screen goes away.
pub(in crate::apple::screens) struct Leaving {
    /// The controller that presented it.
    pub(in crate::apple::screens) owner: Id,
    pub(in crate::apple::screens) is_animated: bool,
    /// Whether the view that was taken away for it comes back.
    pub(in crate::apple::screens) restores: bool,
    /// What moves it along with a finger, or 0.
    pub(in crate::apple::screens) steering: Id,
    /// Told once it is gone, or that it stays.
    pub(in crate::apple::screens) done: Done,
}

/// Hides `screen`; returns the transition, or 0 when it is gone at once.
pub(in crate::apple::screens) fn hide(screen: Id, leaving: Leaving) -> Id {
    let Leaving {
        owner,
        is_animated,
        restores,
        steering,
        done,
    } = leaving;
    let presentation = get_id(screen, SHOWN_BY);
    let container = container_of(presentation);
    if container == 0 {
        // It was never on screen.
        property_set_object(screen, SHOWN_BY, 0);
        done(true);
        return 0;
    }
    counted::autorelease(counted::retain(presentation));
    let shown = presented_of(presentation);
    let covered = if restores { get_id(shown, COVERED) } else { 0 };
    property_set(shown, "beingDismissed", 1);
    if !is_animated && defers_appearance() {
        runtime::send(presentation, "dismissalTransitionWillBegin", &[]);
        let goes = will_disappear(shown, false);
        let comes = bring_back(container, covered) && will_appear(owner, false);
        counted::retain(presentation);
        run_loop::post(run_loop::Work::Queue(Box::new(move || {
            remove(presentation, shown);
            runtime::send(presentation, "dismissalTransitionDidEnd:", &[1]);
            if comes {
                did_appear(owner, false);
            }
            if goes {
                did_disappear(shown, false);
            }
            property_set(shown, "beingDismissed", 0);
            property_set_object(screen, SHOWN_BY, 0);
            done(true);
            counted::release(presentation);
        })));
        return 0;
    }
    let told = std::sync::Arc::new(std::sync::Mutex::new((false, false)));
    let known = told.clone();
    let finish: Done = Box::new(move |is_finished| {
        let (goes, comes) = *known.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        end(
            presentation,
            shown,
            owner,
            covered,
            (goes, comes),
            is_animated,
            is_finished,
        );
        if is_finished {
            property_set_object(screen, SHOWN_BY, 0);
        }
        done(is_finished);
    });
    let (mover, context) = if is_animated {
        let (mover, steering) = movers(presentation, screen, steering);
        let context = begin(
            Plan {
                owner,
                from: shown,
                to: owner,
                from_view: view_of(presentation),
                to_view: covered,
                container,
                style: runtime::send(presentation, "presentationStyle", &[]) as isize,
                animator: 0,
                steering,
                seconds: Some(0.0),
                ..Plan::default()
            },
            finish,
        );
        (mover, context)
    } else {
        runtime::send(presentation, "dismissalTransitionWillBegin", &[]);
        let goes = will_disappear(shown, false);
        let comes = bring_back(container, covered) && will_appear(owner, false);
        *told.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = (goes, comes);
        finish(true);
        return 0;
    };
    runtime::send(presentation, "dismissalTransitionWillBegin", &[]);
    let goes = will_disappear(shown, true);
    let comes = covered != 0 && will_appear(owner, true);
    bring_back(container, covered);
    *told.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = (goes, comes);
    let from = view_state(view_of(presentation)).frame;
    let room = room_in(container);
    change_plan(context, |plan| {
        plan.animator = mover;
        plan.places = Places {
            from_start: from,
            from_end: from,
            to_start: Rect::default(),
            to_end: room,
        }
    });
    transition::start(context);
    context
}

/// Puts the presenting controller's view back below the container; false where none was taken away.
fn bring_back(container: Id, covered: Id) -> bool {
    if covered == 0 {
        return false;
    }
    let above = view_state(container).superview;
    if above != 0 && view_state(covered).superview != above {
        let index = view_state(above).subviews.iter().position(|&view| view == container);
        attach(above, covered, index);
    }
    true
}

/// A program's animator and what steers it, or one of ours.
fn movers(presentation: Id, screen: Id, steering: Id) -> (Id, Id) {
    let delegate = get_id(screen, "transitioningDelegate");
    let custom = if steering == 0 {
        tell(delegate, "animationControllerForDismissedController:", &[screen]).unwrap_or(0)
    } else {
        0
    };
    let mover = if custom != 0 {
        custom
    } else {
        animator(usual_motion(presentation, screen), presentation, true)
    };
    if steering != 0 {
        return (mover, steering);
    }
    let question = "interactionControllerForDismissal:";
    (mover, tell(delegate, question, &[mover]).unwrap_or(0))
}

// ----- The end -----

fn end(
    presentation: Id,
    shown: Id,
    owner: Id,
    covered: Id,
    (goes, comes): (bool, bool),
    is_animated: bool,
    is_finished: bool,
) {
    if !is_finished {
        if covered != 0 {
            take_out(covered);
        }
        runtime::send(presentation, "dismissalTransitionDidEnd:", &[0]);
        if comes {
            leaves_after_all(owner);
        }
        if goes {
            stays_after_all(shown);
        }
        property_set(shown, "beingDismissed", 0);
        return;
    }
    remove(presentation, shown);
    runtime::send(presentation, "dismissalTransitionDidEnd:", &[1]);
    property_set(owner, "hideCoordinator", 1);
    property_set(shown, "hideCoordinator", 1);
    match (comes, is_animated) {
        (true, true) => did_appear(owner, true),
        (true, false) => appeared_at_once(owner),
        _ => {}
    }
    match (goes, is_animated) {
        (true, true) => did_disappear(shown, true),
        (true, false) => disappeared_at_once(shown),
        _ => {}
    }
    property_set(owner, "hideCoordinator", 0);
    property_set(shown, "hideCoordinator", 0);
}

/// Takes the container and what is in it off the screen.
pub(super) fn remove(presentation: Id, shown: Id) {
    let container = container_of(presentation);
    if container == 0 {
        return;
    }
    sheet_look::after_leaving(presentation);
    let view = view_of(presentation);
    if view != 0 && view_state(view).superview == container {
        take_out(view);
    }
    container::let_go(container);
    take_out(container);
    property_set_object(presentation, "containerView", 0);
    property_set_object(shown, COVERED, 0);
}

/// Two controllers that have nothing to do with each other any more; the screen is let go of.
pub(in crate::apple::screens) fn unlink(presenting: Id, screen: Id) {
    if property_get(presenting, "presented") == Some(screen as u64) {
        property_set(presenting, "presented", 0);
    }
    property_set(screen, "presenting", 0);
    property_set(screen, "onScreen", 0);
    property_set_object(screen, SHOWN_BY, 0);
    counted::autorelease(screen);
}

// ----- Closed by the user -----

/// Whether the user may close a screen; asks its delegate.
pub(super) fn may_close(presentation: Id) -> bool {
    let shown = presented_of(presentation);
    if get_flag(shown, "modalInPresentation", false) || says(shown, "isModalInPopover") {
        return false;
    }
    let delegate = get_id(presentation, "delegate");
    tell(delegate, "presentationControllerShouldDismiss:", &[presentation]).is_none_or(|answer| answer & 0xFF != 0)
}

/// Tells a delegate one of the things that happen when the user closes a screen.
pub(super) fn tell_delegate(presentation: Id, message: &str) {
    tell(get_id(presentation, "delegate"), message, &[presentation]);
}

/// Closes a screen because the user tapped beside it, or tells that they tried.
pub(super) fn close_by_user(presentation: Id) {
    let shown = presented_of(presentation);
    let owner = get_id(shown, "presenting");
    if owner == 0 || transition::is_busy(owner) {
        return;
    }
    if !may_close(presentation) {
        return tell_delegate(presentation, "presentationControllerDidAttemptToDismiss:");
    }
    tell_delegate(presentation, "presentationControllerWillDismiss:");
    counted::retain(presentation);
    let done: Done = Box::new(move |is_finished| {
        if is_finished {
            tell_delegate(presentation, "presentationControllerDidDismiss:");
        }
        counted::release(presentation);
    });
    close_shown(owner, true, true, done);
}
