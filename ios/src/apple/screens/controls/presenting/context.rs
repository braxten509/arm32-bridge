//! What a program can ask and tell a transition: the context and coordinator protocols in one object.
//!
//! Used by `super::register`. Uses `super::transition`, `graphics::geometry`, `core_data::string`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, who takes part, how it goes, being steered, and running along.

use super::transition::{self, going, plan, CLASS};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Transform, IDENTITY};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) fn register() {
    methods(
        define_class(CLASS, "NSObject", 8),
        &[
            ("dealloc", dealloc as usize),
            ("viewControllerForKey:", controller_for_key as usize),
            ("viewForKey:", view_for_key as usize),
            ("containerView", container as usize),
            ("presentationStyle", style as usize),
            ("targetTransform", target_transform as usize),
            ("initialFrameForViewController:", initial_frame as usize),
            ("finalFrameForViewController:", final_frame as usize),
            ("isAnimated", is_animated as usize),
            ("isInteractive", is_interactive as usize),
            ("isInterruptible", is_interruptible as usize),
            ("initiallyInteractive", began_interactive as usize),
            ("transitionWasCancelled", is_cancelled as usize),
            ("isCancelled", is_cancelled as usize),
            ("transitionDuration", seconds as usize),
            ("percentComplete", percent as usize),
            ("completionVelocity", one as usize),
            ("completionCurve", curve as usize),
            ("updateInteractiveTransition:", update as usize),
            ("pauseInteractiveTransition", pause as usize),
            ("finishInteractiveTransition", finish as usize),
            ("cancelInteractiveTransition", cancel as usize),
            ("completeTransition:", complete as usize),
            ("animateAlongsideTransition:completion:", along as usize),
            (
                "animateAlongsideTransitionInView:animation:completion:",
                along_in_view as usize,
            ),
            ("notifyWhenInteractionEndsUsingBlock:", when_let_go as usize),
            ("notifyWhenInteractionChangesUsingBlock:", when_changed as usize),
        ],
    );
}

extern "C" fn dealloc(this: Id, _: Sel) {
    transition::forget(this);
    let selector = runtime::sel("dealloc");
    let parent = runtime::class_named("NSObject");
    let found = runtime::lock().lookup(parent, selector);
    if let Some(found) = found {
        // SAFETY: `dealloc` of NSObject takes only the object.
        let function: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(found) };
        function(this, selector);
    }
}

// ----- Who takes part -----

extern "C" fn controller_for_key(this: Id, _: Sel, key: Id) -> Id {
    let key = string::get(key);
    plan(this, |plan| match key.as_str() {
        "UITransitionContextFromViewController" => plan.from,
        "UITransitionContextToViewController" => plan.to,
        _ => 0,
    })
    .unwrap_or(0)
}

extern "C" fn view_for_key(this: Id, _: Sel, key: Id) -> Id {
    let key = string::get(key);
    plan(this, |plan| match key.as_str() {
        "UITransitionContextFromView" => plan.from_view,
        "UITransitionContextToView" => plan.to_view,
        _ => 0,
    })
    .unwrap_or(0)
}

extern "C" fn container(this: Id, _: Sel) -> Id {
    plan(this, |plan| plan.container).unwrap_or(0)
}

extern "C" fn style(this: Id, _: Sel) -> isize {
    plan(this, |plan| plan.style).unwrap_or(0)
}

/// Screens aren't turned between two that follow each other here.
extern "C" fn target_transform(_: Id, _: Sel) -> Transform {
    IDENTITY
}

extern "C" fn initial_frame(this: Id, _: Sel, controller: Id) -> Rect {
    place(this, controller, |places| (places.from_start, places.to_start))
}

extern "C" fn final_frame(this: Id, _: Sel, controller: Id) -> Rect {
    place(this, controller, |places| (places.from_end, places.to_end))
}

fn place(context: Id, controller: Id, read: impl FnOnce(&transition::Places) -> (Rect, Rect)) -> Rect {
    plan(context, |plan| {
        let (from, to) = read(&plan.places);
        match controller {
            0 => Rect::default(),
            _ if controller == plan.from => from,
            _ if controller == plan.to => to,
            _ => Rect::default(),
        }
    })
    .unwrap_or_default()
}

// ----- How it goes -----

extern "C" fn is_animated(this: Id, _: Sel) -> bool {
    plan(this, |plan| plan.animator != 0 || plan.seconds.is_some()).unwrap_or(false)
}

extern "C" fn is_interactive(this: Id, _: Sel) -> bool {
    going(this).is_steered
}

extern "C" fn is_interruptible(this: Id, _: Sel) -> bool {
    plan(this, |plan| plan.steering != 0).unwrap_or(false)
}

extern "C" fn began_interactive(this: Id, _: Sel) -> bool {
    going(this).began_steered
}

extern "C" fn is_cancelled(this: Id, _: Sel) -> bool {
    going(this).is_cancelled
}

extern "C" fn seconds(this: Id, _: Sel) -> f64 {
    going(this).seconds
}

extern "C" fn percent(this: Id, _: Sel) -> f64 {
    going(this).percent
}

extern "C" fn one(_: Id, _: Sel) -> f64 {
    1.0
}

/// `UIViewAnimationCurveEaseInOut`.
extern "C" fn curve(_: Id, _: Sel) -> isize {
    0
}

// ----- Being steered -----

extern "C" fn update(this: Id, _: Sel, percent: f64) {
    transition::set_percent(this, percent);
}

extern "C" fn pause(this: Id, _: Sel) {
    transition::take_up(this);
}

extern "C" fn finish(this: Id, _: Sel) {
    transition::leave_alone(this, false);
}

extern "C" fn cancel(this: Id, _: Sel) {
    transition::leave_alone(this, true);
}

extern "C" fn complete(this: Id, _: Sel, is_finished: u8) {
    transition::complete(this, is_finished != 0);
}

// ----- Running along -----

extern "C" fn along(this: Id, _: Sel, animation: usize, completion: usize) -> bool {
    transition::run_with(this, 0, animation, completion)
}

extern "C" fn along_in_view(this: Id, _: Sel, view: Id, animation: usize, completion: usize) -> bool {
    transition::run_with(this, view, animation, completion)
}

extern "C" fn when_let_go(this: Id, _: Sel, block: usize) {
    if block != 0 {
        transition::tell_when_let_go(this, block);
    }
}

extern "C" fn when_changed(this: Id, _: Sel, block: usize) {
    if block != 0 {
        transition::tell_each_change(this, block);
    }
}
