//! The ways screens come and go by themselves: sliding up, turning over, fading and curling.
//!
//! Used by `super::{register, showing, hiding}`. Uses `super::transition`, `screens::views`, `graphics::animation`,
//! `controls::helpers` and `apple_objects::runtime`.
//!
//! They are objects like a program's own animators, so that everything goes one way and a finger can steer them too.
//!
//! Main parts, in order: `Motion`, `register`, `animator`, its two methods, and the motions.

use super::transition::{self, plan, room_in, Plan};
use super::{navigation_motion, sheet_look};
use crate::apple::graphics::animation::{self, Curve};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{frame_of, get_float, get_id, new_object, set_float, set_frame};
use crate::apple::screens::views::{add_view_transition, animate_evenly, animate_here, without_animation};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const CLASS: &str = "_UIViewControllerBuiltInAnimator";
const SLIDE_SECONDS: f64 = 0.5;
const FADE_SECONDS: f64 = 0.4;
const FLIP_SECONDS: f64 = 0.7;
const CURL_SECONDS: f64 = 0.6;
const POPOVER_SECONDS: f64 = 0.25;
const SIDEWAYS_SECONDS: f64 = 0.35;
/// How far the lower of two screens lies aside while the upper one covers it.
const LOWER_SHARE: f64 = 0.3;
const EASE: Curve = Curve([0.42, 0.0, 0.58, 1.0]);

/// How a screen comes; it goes the other way round.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Motion {
    /// Up from below the container, on a spring that doesn't swing.
    Slide = 0,
    Flip = 1,
    Fade = 2,
    Curl = 3,
    /// A box beside what it belongs to.
    Popover = 4,
    /// From the side over the one before it, as a navigation controller does it.
    Sideways = 5,
}

impl Motion {
    /// For a `UIModalTransitionStyle`.
    pub(super) fn of_style(style: isize) -> Self {
        match style {
            1 => Motion::Flip,
            2 => Motion::Fade,
            3 => Motion::Curl,
            _ => Motion::Slide,
        }
    }

    fn of(animator: Id) -> Self {
        match property_get(animator, "motion").unwrap_or(0) {
            4 => Motion::Popover,
            5 => Motion::Sideways,
            style => Motion::of_style(style as isize),
        }
    }

    fn seconds(self) -> f64 {
        match self {
            Motion::Slide => SLIDE_SECONDS,
            Motion::Flip => FLIP_SECONDS,
            Motion::Fade => FADE_SECONDS,
            Motion::Curl => CURL_SECONDS,
            Motion::Popover => POPOVER_SECONDS,
            Motion::Sideways => SIDEWAYS_SECONDS,
        }
    }
}

pub(super) fn register() {
    methods(
        define_class(CLASS, "NSObject", 8),
        &[
            ("transitionDuration:", seconds as usize),
            ("animateTransition:", animate as usize),
        ],
    );
}

/// An autoreleased animator; `presentation` is what is shown or hidden with it.
pub(super) fn animator(motion: Motion, presentation: Id, is_leaving: bool) -> Id {
    let animator = counted::autorelease(new_object(CLASS));
    property_set(animator, "motion", motion as u64);
    property_set(animator, "leaves", is_leaving.into());
    property_set_object(animator, "presentation", presentation);
    set_float(animator, "seconds", motion.seconds());
    animator
}

extern "C" fn seconds(this: Id, _: Sel, _context: Id) -> f64 {
    get_float(this, "seconds", SLIDE_SECONDS)
}

/// Ends a transition the way it went.
fn end(context: Id) {
    let is_cancelled = transition::going(context).is_cancelled;
    transition::complete(context, !is_cancelled);
}

extern "C" fn animate(this: Id, _: Sel, context: Id) {
    let Some((container, from, to, places)) = plan(context, |plan: &Plan| {
        (plan.container, plan.from_view, plan.to_view, plan.places)
    }) else {
        return;
    };
    let is_leaving = property_get(this, "leaves") == Some(1);
    let presentation = get_id(this, "presentation");
    let motion = Motion::of(this);
    if !is_leaving && motion != Motion::Sideways {
        without_animation(|| {
            set_frame(to, places.to_end);
            runtime::send(container, "addSubview:", &[to]);
            super::controller::lay_out_now(presentation);
            sheet_look::before_coming(presentation);
        });
    }
    let moving = if is_leaving { from } else { to };
    match motion {
        Motion::Sideways => sideways(context, container, (from, to), is_leaving),
        Motion::Slide => slide(context, container, moving, (presentation, is_leaving)),
        Motion::Fade | Motion::Popover => fade(context, moving, motion.seconds(), is_leaving),
        Motion::Flip => turn(context, container, moving, if is_leaving { 1 } else { 2 }, motion),
        Motion::Curl => turn(context, container, moving, if is_leaving { 4 } else { 3 }, motion),
    }
}

/// Where a view is out of sight below its container.
fn below(container: Id, place: Rect) -> Rect {
    let room = room_in(container);
    Rect::new(
        place.origin.x,
        room.origin.y + room.size.height,
        place.size.width,
        place.size.height,
    )
}

fn slide(context: Id, container: Id, view: Id, (presentation, is_leaving): (Id, bool)) {
    let place = frame_of(view);
    let hidden = below(container, place);
    if !is_leaving {
        without_animation(|| set_frame(view, hidden));
    }
    let target = if is_leaving { hidden } else { place };
    let work = || {
        set_frame(view, target);
        sheet_look::along(presentation, is_leaving);
    };
    run(context, SLIDE_SECONDS, work);
}

/// Moves on a spring that doesn't swing, or evenly under a finger, and then ends the transition.
fn run(context: Id, seconds: f64, work: impl FnOnce()) {
    let done: Box<dyn FnOnce(bool) + Send> = Box::new(move |_| end(context));
    if transition::going(context).began_steered {
        animate_evenly(seconds, work, done);
    } else {
        animate_here(seconds, Some(1.0), work, Some(done));
    }
}

/// The new screen comes from the right over the old one, or the old one goes and uncovers what was there before.
fn sideways(context: Id, container: Id, (from, to): (Id, Id), goes_back: bool) {
    let width = room_in(container).size.width;
    let place = plan(context, |plan| plan.places.to_end).unwrap_or_default();
    let start = frame_of(from);
    let aside = |place: Rect, distance: f64| {
        Rect::new(
            place.origin.x + distance,
            place.origin.y,
            place.size.width,
            place.size.height,
        )
    };
    let upper = if goes_back { from } else { to };
    let mut shade = 0;
    without_animation(|| {
        let first = if goes_back { -width * LOWER_SHARE } else { width };
        set_frame(to, aside(place, first));
        runtime::send(container, "addSubview:", &[to]);
        runtime::send(container, "bringSubviewToFront:", &[upper]);
        shade = navigation_motion::add_shade_over(container, upper);
        send_struct(shade, "setAlpha:", if goes_back { 1.0f64 } else { 0.0 });
    });
    let last = if goes_back { width } else { -width * LOWER_SHARE };
    run(context, SIDEWAYS_SECONDS, || {
        set_frame(to, place);
        set_frame(from, aside(start, last));
        send_struct(shade, "setAlpha:", if goes_back { 0.0f64 } else { 1.0 });
    });
}

fn fade(context: Id, view: Id, seconds: f64, is_leaving: bool) {
    if !is_leaving {
        without_animation(|| send_struct(view, "setAlpha:", 0.0f64));
    }
    let target = if is_leaving { 0.0f64 } else { 1.0 };
    animate_here(
        seconds,
        None,
        || send_struct(view, "setAlpha:", target),
        Some(Box::new(move |_| {
            end(context);
            // As it was, for the next time it is shown.
            send_struct(view, "setAlpha:", 1.0f64);
        })),
    );
}

/// Turns the whole container over, or curls it away.
fn turn(context: Id, container: Id, view: Id, kind: usize, motion: Motion) {
    let layer = transition::layer_of(container);
    let running = add_view_transition(layer, kind, motion.seconds(), EASE);
    if kind == 1 || kind == 4 {
        runtime::send(view, "setHidden:", &[1]);
    }
    let done = move |_| {
        end(context);
        runtime::send(view, "setHidden:", &[0]);
    };
    if running == 0 {
        done(true);
    } else {
        animation::when_stopped(running, Box::new(done));
    }
}
