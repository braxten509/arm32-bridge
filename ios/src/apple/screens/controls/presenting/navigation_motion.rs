//! A navigation controller's way from one screen to another: sliding, a program's own way, and swiping back.
//!
//! Used by `controls::navigation` through `super`. Uses `super::{container, hiding, motions, percent, transition}`,
//! `controls::helpers`, `screens::views`, `graphics` and `shared`.
//!
//! Main parts, in order: `register`, `Change` and `change`, its end, and the swipe from the left edge.

use super::container;
use super::controller::NO_STYLE;
use super::motions::{animator, Motion};
use super::percent;
use super::transition::{self, begin, change_plan, is_busy, layer_of, room_in, Done, Places, Plan};
use crate::apple::graphics::animation::Curve;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::helpers::{
    colored, frame_of, get_flag, get_id, new_object, new_view_named, set_frame, tell,
};
use crate::apple::screens::controls::page_box::holder_of;
use crate::apple::screens::controls::scroll_gestures::{goes_first, GOES_FIRST};
use crate::apple::screens::views::{
    add_view_transition, did_appear, did_disappear, drain_modal_queue, leaves_after_all, may_animate, stays_after_all,
    take_out, view_state, will_appear, will_disappear, window_of,
};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const SWIPE: &str = "_UINavigationInteractiveTransition";
/// Kept by a navigation controller: the recognizer for swiping back, and what a swipe steers with.
const RECOGNIZER: &str = "swipeBack";
const STEERING: &str = "swipeSteering";
/// How dark the lower screen gets.
const SHADE: f64 = 0.1;
const LEFT_EDGE: usize = 2;
const BEGAN: usize = 1;
const CHANGED: usize = 2;
const ENDED: usize = 3;
/// A finger faster than this, in points a second, decides whatever the distance.
const FAST: f64 = 300.0;
const EASE: Curve = Curve([0.42, 0.0, 0.58, 1.0]);

pub(super) fn register() {
    methods(
        define_class(SWIPE, "NSObject", 8),
        &[
            ("handleNavigationTransition:", swiped as usize),
            ("gestureRecognizerShouldBegin:", may_swipe as usize),
            (GOES_FIRST, goes_first as usize),
        ],
    );
    methods(
        runtime::class_named("UINavigationController"),
        &[("interactivePopGestureRecognizer", recognizer as usize)],
    );
}

// ----- From one screen to the next -----

/// One screen of a navigation controller taking the place of another.
pub(in crate::apple::screens::controls) struct Change {
    pub(in crate::apple::screens::controls) navigation: Id,
    pub(in crate::apple::screens::controls) from: Id,
    pub(in crate::apple::screens::controls) to: Id,
    pub(in crate::apple::screens::controls) goes_back: bool,
    /// Where the new screen's view belongs.
    pub(in crate::apple::screens::controls) place: Rect,
    /// Told at the end: whether it stayed with the new screen.
    pub(in crate::apple::screens::controls) done: Done,
}

/// Whether a navigation controller can move now: it is on screen and nothing forbids it.
pub(in crate::apple::screens::controls) fn can_move(navigation: Id, from: Id, to: Id) -> bool {
    let view = get_id(navigation, "view");
    from != 0 && to != 0 && from != to && may_animate() && view != 0 && window_of(view) != 0
}

/// Moves; the bars change after `change` has called `bars`, and fade meanwhile.
pub(in crate::apple::screens::controls) fn change(change: Change, bars: impl FnOnce()) {
    let Change {
        navigation,
        from,
        to,
        goes_back,
        place,
        done,
    } = change;
    let holder = holder_of(navigation);
    let (from_view, to_view) = (runtime::send(from, "view", &[]), runtime::send(to, "view", &[]));
    let start = frame_of(from_view);
    let (animator, steering) = movers(navigation, from, to, goes_back);
    let container = container::make(0, room_in(holder));
    runtime::send(holder, "insertSubview:atIndex:", &[container, 0]);
    let told = std::sync::Arc::new(std::sync::Mutex::new((false, false)));
    let known = told.clone();
    let finish: Done = Box::new(move |is_finished| {
        let told = *known.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (stays, stays_at) = if is_finished {
            (to_view, place)
        } else {
            (from_view, start)
        };
        end(holder, container, stays, stays_at);
        tell_end(from, to, told, is_finished);
        done(is_finished);
        drain_modal_queue(navigation, navigation);
    });
    let context = begin(
        Plan {
            owner: navigation,
            from,
            to,
            from_view,
            to_view,
            container,
            style: NO_STYLE,
            animator,
            steering,
            ..Plan::default()
        },
        finish,
    );
    let goes = will_disappear(from, true);
    let comes = will_appear(to, true);
    *told.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = (goes, comes);
    runtime::send(container, "addSubview:", &[from_view]);
    let bar = get_id(navigation, "navigationBar");
    if bar != 0 {
        let seconds = transition::going(context).seconds;
        if steering == 0 {
            add_view_transition(layer_of(bar), 5, seconds, EASE);
        }
        bars();
    }
    change_plan(context, |plan| {
        plan.places = Places {
            from_start: start,
            from_end: Rect::default(),
            to_start: Rect::default(),
            to_end: place,
        }
    });
    transition::start(context);
}

/// The delegate's animator and what steers it, or ours, steered by a swipe if there is one.
fn movers(navigation: Id, from: Id, to: Id, goes_back: bool) -> (Id, Id) {
    let delegate = get_id(navigation, "delegate");
    let operation = if goes_back { 2 } else { 1 };
    let question = "navigationController:animationControllerForOperation:fromViewController:toViewController:";
    let custom = tell(delegate, question, &[navigation, operation, from, to]).unwrap_or(0);
    if custom != 0 {
        let question = "navigationController:interactionControllerForAnimationController:";
        return (custom, tell(delegate, question, &[navigation, custom]).unwrap_or(0));
    }
    (animator(Motion::Sideways, 0, goes_back), get_id(navigation, STEERING))
}

/// The screen that stays goes back to its usual place, and what was there for moving goes.
fn end(holder: Id, container: Id, stays: Id, place: Rect) {
    for view in view_state(container).subviews.clone() {
        if view != stays {
            take_out(view);
        }
    }
    let index = view_state(holder).subviews.iter().position(|&view| view == container);
    runtime::send(holder, "insertSubview:atIndex:", &[stays, index.unwrap_or(0)]);
    set_frame(stays, place);
    take_out(container);
    counted::release(container);
}

fn tell_end(from: Id, to: Id, (goes, comes): (bool, bool), is_finished: bool) {
    match (is_finished, goes) {
        (true, true) => did_disappear(from, true),
        (false, true) => stays_after_all(from),
        _ => {}
    }
    match (is_finished, comes) {
        (true, true) => did_appear(to, true),
        (false, true) => leaves_after_all(to),
        _ => {}
    }
}

/// Brings a change that is under way to its end now, because the next one begins.
pub(in crate::apple::screens::controls) fn finish_now(navigation: Id) {
    transition::finish_now(navigation);
}

/// A shade below the upper one of two screens; it goes with their container.
pub(super) fn add_shade_over(container: Id, upper: Id) -> Id {
    let shade = new_view_named("UIView", room_in(container));
    runtime::send(shade, "setBackgroundColor:", &[colored([0.0, 0.0, 0.0, SHADE])]);
    runtime::send(container, "insertSubview:belowSubview:", &[shade, upper]);
    counted::autorelease(shade)
}

// ----- Swiping back -----

/// The recognizer for a swipe from the left edge, made when first asked for.
pub(in crate::apple::screens::controls) extern "C" fn recognizer(this: Id, _: Sel) -> Id {
    let known = get_id(this, RECOGNIZER);
    if known != 0 {
        return known;
    }
    let helper = new_object(SWIPE);
    property_set(helper, "navigation", this as u64);
    property_set_object(this, "swipeHelper", helper);
    counted::release(helper);
    let class = runtime::class_named("UIScreenEdgePanGestureRecognizer");
    let made = runtime::send(class, "alloc", &[]);
    let action = runtime::sel("handleNavigationTransition:");
    let made = runtime::send(made, "initWithTarget:action:", &[helper, action]);
    runtime::send(made, "setEdges:", &[LEFT_EDGE]);
    runtime::send(made, "setDelegate:", &[helper]);
    property_set_object(this, RECOGNIZER, made);
    counted::release(made);
    made
}

/// Lets a navigation controller's view notice swipes back.
pub(in crate::apple::screens::controls) fn watch(navigation: Id, view: Id) {
    if property_get(navigation, "swipeWatched") != Some(view as u64) {
        property_set(navigation, "swipeWatched", view as u64);
        runtime::send(view, "addGestureRecognizer:", &[recognizer(navigation, 0)]);
    }
}

fn stack_of(navigation: Id) -> Vec<Id> {
    crate::apple::core_data::collections::array_items(runtime::send(navigation, "viewControllers", &[]))
}

/// Only where the bar has its own back button; a program that wants more sets its own delegate.
extern "C" fn may_swipe(this: Id, _: Sel, _recognizer: Id) -> bool {
    let navigation = get_id(this, "navigation");
    let stack = stack_of(navigation);
    let Some(&top) = stack.last().filter(|_| stack.len() > 1) else {
        return false;
    };
    if is_busy(navigation) || runtime::send(navigation, "isNavigationBarHidden", &[]) & 0xFF != 0 {
        return false;
    }
    let item = runtime::send(top, "navigationItem", &[]);
    let has_own =
        runtime::send(item, "leftBarButtonItem", &[]) != 0 && !get_flag(item, "leftItemsSupplementBackButton", false);
    !has_own && runtime::send(item, "hidesBackButton", &[]) & 0xFF == 0
}

fn asked_point(recognizer: Id, name: &str, view: Id) -> Point {
    let selector = runtime::sel(name);
    runtime::imp_for(recognizer, selector).map_or(Point::default(), |function| {
        // SAFETY: these methods of a pan recognizer take a view and answer a point.
        let ask: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(function) };
        ask(recognizer, selector, view)
    })
}

extern "C" fn swiped(this: Id, _: Sel, recognizer: Id) {
    let navigation = get_id(this, "navigation");
    let view = get_id(navigation, "view");
    if view == 0 {
        return;
    }
    let state = runtime::send(recognizer, "state", &[]);
    let share = asked_point(recognizer, "translationInView:", view).x / room_in(view).size.width.max(1.0);
    let share = share.clamp(0.0, 1.0);
    if state == BEGAN {
        if stack_of(navigation).len() < 2 || is_busy(navigation) {
            return;
        }
        let steering = new_object(percent::CLASS);
        property_set_object(navigation, STEERING, steering);
        counted::release(steering);
        runtime::send(navigation, "popViewControllerAnimated:", &[1]);
        return;
    }
    let steering = get_id(navigation, STEERING);
    if steering == 0 {
        return;
    }
    if state == CHANGED {
        crate::apple::graphics::layers::send_struct(steering, "updateInteractiveTransition:", share);
        return;
    }
    let speed = asked_point(recognizer, "velocityInView:", view).x;
    let goes = state == ENDED && (speed > FAST || (speed > -FAST && share > 0.5));
    counted::autorelease(counted::retain(steering));
    property_set_object(navigation, STEERING, 0);
    let message = if goes {
        "finishInteractiveTransition"
    } else {
        "cancelInteractiveTransition"
    };
    runtime::send(steering, message, &[]);
}
