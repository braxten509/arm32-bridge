//! `UIPercentDrivenInteractiveTransition`: a finger decides how far a transition is.
//!
//! Used by `super::{register, transition}` and by swiping back in `controls::navigation`. Uses `super::transition`,
//! `graphics::{animation, layers}`, `core_data::run_loop`, `controls::scroll_motion` and `shared`.
//!
//! The animations of the container stand still while the finger moves: its layer's clock is stopped, and set to the
//! moment that belongs to how far the finger is. Let go, the clock is moved on, or back to where it began.
//!
//! An animator that hands out a `UIViewPropertyAnimator` is steered through that instead.
//!
//! Main parts, in order: `Drive` and its table, `register`, beginning, the clock, letting go, and the messages.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::transition::{self, going, layer_of, plan};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::animation::{self, Curve};
use crate::apple::graphics::geometry::{Point, Rect, Transform};
use crate::apple::graphics::layers::{self, send_struct, Child};
use crate::apple::graphics::pictures;
use crate::apple::screens::controls::frame_delay;
use crate::apple::screens::controls::helpers::{get_float, get_id};
use crate::apple::screens::views::without_animation;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const CLASS: &str = "UIPercentDrivenInteractiveTransition";
/// What is added to the end's time so that everything is really over then.
const JUST_PAST: f64 = 0.001;
/// `UIViewAnimatingStateActive`.
const ACTIVE: usize = 1;
const EASE_OUT: Curve = Curve([0.0, 0.0, 0.58, 1.0]);

/// How a view was before the transition, to be put back when it is called off.
struct Before {
    view: Id,
    center: Point,
    bounds: Rect,
    transform: Transform,
    alpha: f64,
}

/// The way from one share to another that is left after the finger is gone.
#[derive(Clone, Copy)]
struct Way {
    begun: f64,
    seconds: f64,
    from: f64,
    goes_back: bool,
}

struct Drive {
    context: Id,
    /// The program's `UIViewPropertyAnimator`, held, or 0 when the clock is used.
    animator: Id,
    /// The layers whose clocks are used, held, each with the time at which the transition began.
    clocks: Vec<(Id, f64)>,
    is_still: bool,
    before: Vec<Before>,
    way: Option<Way>,
}

static DRIVES: Mutex<Option<HashMap<Id, Drive>>> = Mutex::new(None);

fn drives() -> MutexGuard<'static, Option<HashMap<Id, Drive>>> {
    DRIVES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with<Answer>(this: Id, action: impl FnOnce(&mut Drive) -> Answer) -> Option<Answer> {
    drives().as_mut()?.get_mut(&this).map(action)
}

pub(super) fn register() {
    let class = define_class(CLASS, "NSObject", 8);
    stored_settings(
        class,
        &[
            ("completionSpeed", Setting::Number(1.0)),
            ("completionCurve", Setting::Integer(0)),
            ("timingCurve", Setting::Object),
            ("wantsInteractiveStart", Setting::Flag(true)),
        ],
    );
    methods(
        class,
        &[
            ("startInteractiveTransition:", start as usize),
            ("updateInteractiveTransition:", update as usize),
            ("pauseInteractiveTransition", pause as usize),
            ("finishInteractiveTransition", finish as usize),
            ("cancelInteractiveTransition", cancel as usize),
            ("percentComplete", percent as usize),
            ("duration", duration as usize),
        ],
    );
}

/// Whether what steers a transition does so from its beginning.
pub(super) fn wants_to_begin(steering: Id) -> bool {
    !runtime::responds(steering, "wantsInteractiveStart")
        || runtime::send(steering, "wantsInteractiveStart", &[]) & 0xFF != 0
}

// ----- Beginning -----

extern "C" fn start(this: Id, _: Sel, context: Id) {
    let Some((animator, container, views)) = plan(context, |plan| {
        (plan.animator, plan.container, [plan.from_view, plan.to_view])
    }) else {
        return;
    };
    counted::retain(this);
    let own = if runtime::responds(animator, "interruptibleAnimatorForTransition:") {
        runtime::send(animator, "interruptibleAnimatorForTransition:", &[context])
    } else {
        0
    };
    counted::retain(own);
    let before = views.into_iter().filter(|&view| view != 0).map(|view| Before {
        view: counted::retain(view),
        center: ask(view, "center"),
        bounds: ask(view, "bounds"),
        transform: ask(view, "transform"),
        alpha: ask(view, "alpha"),
    });
    let drive = Drive {
        context,
        animator: own,
        clocks: Vec::new(),
        is_still: false,
        before: before.collect(),
        way: None,
    };
    drives().get_or_insert_with(HashMap::new).insert(this, drive);
    let begins_steered = going(context).is_steered;
    if own != 0 {
        if begins_steered {
            runtime::send(own, "pauseAnimation", &[]);
            with(this, |drive| drive.is_still = true);
        } else {
            runtime::send(own, "startAnimation", &[]);
        }
        return;
    }
    add_clock(this, layer_of(container));
    if begins_steered {
        hold(this);
    }
    runtime::send(animator, "animateTransition:", &[context]);
}

fn add_clock(this: Id, layer: Id) {
    if layer == 0 {
        return;
    }
    let begun = layers::local_time(layer, run_loop::animation_time());
    let is_new = with(this, |drive| {
        let is_new = drive.clocks.iter().all(|&(known, _)| known != layer);
        if is_new {
            drive.clocks.push((counted::retain(layer), begun));
        }
        is_new && drive.is_still
    });
    if is_new == Some(true) {
        set_clock(layer, begun, 0.0);
    }
}

/// Lets something outside the container stand still as well.
pub(super) fn also_hold(this: Id, layer: Id) {
    add_clock(this, layer);
}

// ----- The clock -----

/// From now on a layer's time is `time`, and goes on at `speed`.
fn set_clock(layer: Id, time: f64, speed: f32) {
    let above = ask::<Id>(layer, "superlayer");
    let now = run_loop::animation_time();
    let begin = if above == 0 {
        now
    } else {
        layers::local_time(above, now)
    };
    send_struct(layer, "setBeginTime:", begin);
    send_struct(layer, "setTimeOffset:", time);
    send_struct(layer, "setSpeed:", speed);
}

fn clocks(this: Id) -> Vec<(Id, f64)> {
    with(this, |drive| drive.clocks.clone()).unwrap_or_default()
}

/// Stops everything where it is now.
fn hold(this: Id) {
    let now = run_loop::animation_time();
    for (layer, _) in clocks(this) {
        set_clock(layer, layers::local_time(layer, now), 0.0);
    }
    with(this, |drive| drive.is_still = true);
}

fn go_on(this: Id) {
    let now = run_loop::animation_time();
    for (layer, _) in clocks(this) {
        set_clock(layer, layers::local_time(layer, now), 1.0);
    }
}

/// Shows everything as it is at a share of the whole way.
fn show(this: Id, share: f64) {
    let Some((context, animator)) = with(this, |drive| (drive.context, drive.animator)) else {
        return;
    };
    if animator != 0 {
        send_struct(animator, "setFractionComplete:", share);
        return;
    }
    let seconds = going(context).seconds;
    for (layer, begun) in clocks(this) {
        send_struct(layer, "setTimeOffset:", begun + seconds * share);
    }
    pictures::draw_soon();
}

// ----- Letting go -----

fn let_go(this: Id, goes_back: bool) {
    let Some((context, animator)) = with(this, |drive| (drive.context, drive.animator)) else {
        return;
    };
    let from = going(context).percent;
    transition::leave_alone(context, goes_back);
    let speed = get_float(this, "completionSpeed", 1.0).max(0.01);
    if animator != 0 {
        let rest = if goes_back { from } else { 1.0 - from };
        runtime::send(animator, "setReversed:", &[goes_back as usize]);
        if runtime::send(animator, "state", &[]) != ACTIVE {
            runtime::send(animator, "startAnimation", &[]);
            return;
        }
        carry_on(animator, get_id(this, "timingCurve"), rest / speed);
        return;
    }
    let share = if goes_back { from } else { 1.0 - from };
    let way = Way {
        begun: run_loop::media_time(),
        seconds: going(context).seconds * share / speed,
        from,
        goes_back,
    };
    with(this, |drive| drive.way = Some(way));
    counted::retain(this);
    run_loop::post_after(0.0, Box::new(move || move_on(this)));
}

fn carry_on(animator: Id, timing: Id, factor: f64) {
    let selector = runtime::sel("continueAnimationWithTimingParameters:durationFactor:");
    if let Some(found) = runtime::imp_to_tell(animator, selector) {
        // SAFETY: Apple's protocol gives this method that shape.
        let function: extern "C" fn(Id, Sel, Id, f64) = unsafe { std::mem::transmute(found) };
        function(animator, selector, timing, factor);
    }
}

/// One picture of the way that is left; the last one ends the transition.
fn move_on(this: Id) {
    let Some(way) = with(this, |drive| drive.way).flatten() else {
        return counted::release(this);
    };
    let passed = run_loop::media_time() - way.begun;
    if passed < way.seconds {
        let eased = EASE_OUT.at(passed / way.seconds);
        let end = if way.goes_back { 0.0 } else { 1.0 };
        show(this, way.from + (end - way.from) * eased);
        return run_loop::post_after(frame_delay(), Box::new(move || move_on(this)));
    }
    if way.goes_back {
        go_back(this);
    } else {
        arrive(this);
    }
    end(this);
    counted::release(this);
}

/// Every animation of the way is over now, and says so.
fn arrive(this: Id) {
    let context = with(this, |drive| drive.context).unwrap_or(0);
    let seconds = going(context).seconds;
    for (layer, begun) in clocks(this) {
        set_clock(layer, begun + seconds + JUST_PAST, 0.0);
    }
    animation::tick();
    go_on(this);
}

/// The views are as before, and the animations are told that they didn't get to their end.
fn go_back(this: Id) {
    show(this, 0.0);
    let before = with(this, |drive| std::mem::take(&mut drive.before)).unwrap_or_default();
    without_animation(|| {
        for old in &before {
            send_struct(old.view, "setTransform:", old.transform);
            send_struct(old.view, "setBounds:", old.bounds);
            send_struct(old.view, "setCenter:", old.center);
            send_struct(old.view, "setAlpha:", old.alpha);
        }
    });
    let mut layers = Vec::new();
    for (layer, _) in clocks(this) {
        gather(layer, &mut layers);
    }
    animation::call_off(&layers);
    go_on(this);
    before.into_iter().for_each(|old| counted::release(old.view));
}

fn gather(layer: Id, list: &mut Vec<Id>) {
    list.push(layer);
    for below in layers::children(layer) {
        let below = match below {
            Child::View(view) => layer_of(view),
            Child::Layer(layer) => layer,
        };
        gather(below, list);
    }
}

fn end(this: Id) {
    let gone = drives().as_mut().and_then(|all| all.remove(&this));
    if let Some(drive) = gone {
        drive.clocks.into_iter().for_each(|(layer, _)| counted::release(layer));
        drive.before.into_iter().for_each(|old| counted::release(old.view));
        counted::release(drive.animator);
        counted::release(this);
    }
}

/// Forgets what steered a transition that ended in another way.
pub(super) fn forget(this: Id) {
    let is_moving = with(this, |drive| drive.way.is_some());
    if is_moving == Some(false) {
        end(this);
    }
}

// ----- The messages -----

extern "C" fn update(this: Id, _: Sel, percent: f64) {
    let percent = percent.clamp(0.0, 1.0);
    let Some(context) = with(this, |drive| drive.context) else {
        return;
    };
    if !going(context).is_steered {
        return;
    }
    send_struct(context, "updateInteractiveTransition:", percent);
    show(this, percent);
}

/// Takes up a transition that runs by itself.
extern "C" fn pause(this: Id, _: Sel) {
    let Some((context, animator)) = with(this, |drive| (drive.context, drive.animator)) else {
        return;
    };
    let now = going(context);
    if now.is_steered {
        return;
    }
    let share = if animator != 0 {
        runtime::send(animator, "pauseAnimation", &[]);
        ask(animator, "fractionComplete")
    } else {
        hold(this);
        let time = run_loop::animation_time();
        let first = clocks(this).first().copied();
        first.map_or(0.0, |(layer, begun)| {
            (layers::local_time(layer, time) - begun) / now.seconds.max(JUST_PAST)
        })
    };
    with(this, |drive| {
        (drive.way, drive.is_still) = (None, true);
    });
    transition::set_percent(context, share);
    runtime::send(context, "pauseInteractiveTransition", &[]);
}

extern "C" fn finish(this: Id, _: Sel) {
    let_go(this, false);
}

extern "C" fn cancel(this: Id, _: Sel) {
    let_go(this, true);
}

extern "C" fn percent(this: Id, _: Sel) -> f64 {
    let context = with(this, |drive| drive.context).unwrap_or(0);
    going(context).percent
}

extern "C" fn duration(this: Id, _: Sel) -> f64 {
    let context = with(this, |drive| drive.context).unwrap_or(0);
    going(context).seconds
}
