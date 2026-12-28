//! Legacy iOS 3 `UIView` animation blocks and `CATransition`-backed view transitions.
//!
//! Used by `views::mod` (re-exporting `add_view_transition`), `views::view`
//! (`register_class_methods`), `views::animations`, `views::controller`, and
//! `views::presentation`.
//!
//! Uses `super::{animations, view}`, `crate::apple::core_data::{collections, run_loop, string}`,
//! `crate::apple::graphics::animation`, `crate::apple::shared::{object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: transition constants and legacy stack state, `add_view_transition`,
//! sibling helpers and class-method registration, legacy `beginAnimations:`/`commitAnimations`
//! handlers, and block-based view transitions.

use super::state::view_state;
use std::sync::Mutex;

use super::animations::{
    animate_with, close_block, open_block, view_curve, view_timing, when_all_stopped, with_open_blocks, BlockTiming,
    BEGIN_FROM_CURRENT_STATE,
};
use super::view::view_layer;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::animation::{self, Curve};
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::class_methods;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

/// `UIViewAnimationOptionShowHideTransitionViews`: hide/show instead of removing/adding.
pub(super) const SHOW_HIDE_TRANSITION_VIEWS: usize = 1 << 8;
const DEFAULT_OLD_ANIMATION_DURATION: f64 = 0.2;
const TRANSITION_OPTION_SHIFT: usize = 20;
const TRANSITION_OPTION_MASK: usize = 7;

#[derive(Clone, Copy)]
struct OldAnimation {
    identifier: Id,
    context: usize,
    delegate: Id,
    will_start: Sel,
    did_stop: Sel,
}

static OLD_ANIMATIONS: Mutex<Vec<OldAnimation>> = Mutex::new(Vec::new());

/// Attaches a `CATransition` matching UIKit's `UIViewAnimationTransition` index to `layer`.
///
/// Maps indices 1/2/6/7 to `"oglFlip"` (left/right/top/bottom), 3 to `"pageCurl"`, 4 to
/// `"pageUnCurl"`, and 5 to `"fade"`, returning the layer's running animation copy or `0`.
pub(crate) fn add_view_transition(layer: Id, transition: usize, duration: f64, curve: Curve) -> Id {
    let (kind, subtype) = match transition {
        1 => ("oglFlip", "fromLeft"),
        2 => ("oglFlip", "fromRight"),
        3 => ("pageCurl", ""),
        4 => ("pageUnCurl", ""),
        5 => ("fade", ""),
        6 => ("oglFlip", "fromTop"),
        7 => ("oglFlip", "fromBottom"),
        _ => return 0,
    };
    if layer == 0 || duration <= 0.0 {
        return 0;
    }
    let handle = runtime::send(runtime::class_named("CATransition"), "animation", &[]);
    runtime::send(handle, "setType:", &[string::make(kind)]);
    if !subtype.is_empty() {
        runtime::send(handle, "setSubtype:", &[string::make(subtype)]);
    }
    property_set(handle, "duration", duration.to_bits());
    runtime::send(handle, "setTimingFunction:", &[animation::timing_function(curve)]);
    runtime::send(handle, "setFillMode:", &[string::make("both")]);
    animation::add(layer, handle, string::make("transition"))
}

/// Registers legacy iOS 3 animation and view-transition class methods on `UIView`.
pub(super) fn register_class_methods(view_class: Class) {
    class_methods(
        view_class,
        &[
            (
                "transitionWithView:duration:options:animations:completion:",
                transition_with_view as usize,
            ),
            (
                "transitionFromView:toView:duration:options:completion:",
                transition_from_view as usize,
            ),
            ("beginAnimations:context:", begin_animations as usize),
            ("commitAnimations", commit_animations as usize),
            ("setAnimationDelegate:", set_animation_delegate as usize),
            ("setAnimationWillStartSelector:", set_animation_will_start as usize),
            ("setAnimationDidStopSelector:", set_animation_did_stop as usize),
            ("setAnimationDuration:", set_animation_duration as usize),
            ("setAnimationDelay:", set_animation_delay as usize),
            ("setAnimationStartDate:", ignore_class_word as usize),
            ("setAnimationCurve:", set_animation_curve as usize),
            ("setAnimationRepeatCount:", set_animation_repeat_count as usize),
            (
                "setAnimationRepeatAutoreverses:",
                set_animation_repeat_autoreverses as usize,
            ),
            (
                "setAnimationBeginsFromCurrentState:",
                set_animation_begins_from_current_state as usize,
            ),
            (
                "setAnimationTransition:forView:cache:",
                set_animation_transition as usize,
            ),
        ],
    );
}

/// Attaches the transition requested by `UIViewAnimationOptionTransition*` bits on `layer`.
pub(super) fn add_options_transition(layer: Id, duration: f64, options: usize) {
    add_view_transition(
        layer,
        (options >> TRANSITION_OPTION_SHIFT) & TRANSITION_OPTION_MASK,
        duration,
        view_timing(duration, 0.0, options).timing.curve,
    );
}

/// Commits the innermost legacy iOS 3 animation block and notifies its delegate.
///
/// When nothing animated, sends did-stop synchronously inside commit without will-start;
/// otherwise schedules will-start through `later` and sends did-stop when all animations end.
pub(super) fn commit_old_animation(mut later: impl FnMut(Box<dyn FnOnce() + Send>)) {
    let Some(mut done) = OLD_ANIMATIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .pop()
    else {
        return;
    };
    // An iOS 3 block's animations begin at its commit, not its begin.
    with_open_timing(|timing| timing.asked = run_loop::animation_time());
    let started = close_block();
    if done.delegate != 0 {
        done.will_start = delegate_selector(
            done.delegate,
            done.will_start,
            &["animationWillStart:context:", "animationWillStart:"],
        );
        done.did_stop = delegate_selector(
            done.delegate,
            done.did_stop,
            &[
                "animationDidStop:finished:context:",
                "animationDidStop:finished:",
                "animationDidStop:",
            ],
        );
    }
    if done.delegate == 0 || (done.will_start == 0 && done.did_stop == 0) {
        runtime::send(done.identifier, "release", &[]);
        return;
    }
    runtime::send(done.delegate, "retain", &[]);
    if started.is_empty() {
        send_to_delegate(
            done.delegate,
            done.did_stop,
            &[done.identifier, collections::number_bool(true), done.context],
        );
        runtime::send(done.delegate, "release", &[]);
        runtime::send(done.identifier, "release", &[]);
        return;
    }
    later(Box::new(move || {
        send_to_delegate(done.delegate, done.will_start, &[done.identifier, done.context])
    }));
    let stop = Box::new(move |finished: bool| {
        send_to_delegate(
            done.delegate,
            done.did_stop,
            &[done.identifier, collections::number_bool(finished), done.context],
        );
        runtime::send(done.delegate, "release", &[]);
        runtime::send(done.identifier, "release", &[]);
    });
    when_all_stopped(started, stop, |_| {});
}

pub(super) extern "C" fn set_animation_duration(_class: Class, _selector: Sel, value: f64) {
    with_open_timing(|timing| timing.duration = value);
}

pub(super) extern "C" fn set_animation_curve(_class: Class, _selector: Sel, curve: usize) {
    with_open_timing(|timing| timing.curve = view_curve(curve));
}

/// Transitions from `from` to `to` within `from`'s superview with optional `CATransition`.
///
/// Adds `to` on top (or unhides it with `SHOW_HIDE_TRANSITION_VIEWS`), removes or hides `from`
/// immediately when a transition style is selected (else after `duration`), then runs completion.
pub(super) extern "C" fn transition_from_view(
    _class: Class,
    _selector: Sel,
    from: Id,
    to: Id,
    duration: f64,
    options: usize,
    completion: usize,
) {
    // The transition runs on the views' superview's layer.
    let parent = if from == 0 { 0 } else { view_state(from).superview };
    if parent != 0 {
        add_options_transition(view_layer(parent, 0), duration, options);
    }
    let show_hide = options & SHOW_HIDE_TRANSITION_VIEWS != 0;
    if show_hide {
        property_set(to, "hidden", 0);
    } else if parent != 0 && to != 0 {
        runtime::send(parent, "addSubview:", &[to]);
    }
    let take_away = move || {
        if from != 0 && from != to {
            if show_hide {
                property_set(from, "hidden", 1);
            } else {
                runtime::send(from, "removeFromSuperview", &[]);
            }
        }
    };
    let styled = (options >> TRANSITION_OPTION_SHIFT) & TRANSITION_OPTION_MASK != 0;
    if styled {
        take_away();
    }
    let completion = if completion == 0 {
        0
    } else {
        mach::block_copy(completion as *mut _) as usize
    };
    run_loop::post_after(
        duration.max(0.0),
        Box::new(move || {
            if !styled {
                take_away();
            }
            if completion != 0 {
                let header = completion as *const BlockHeader;
                let invoke: extern "C" fn(usize, u8) = unsafe { std::mem::transmute((*header).invoke) };
                invoke(completion, 1);
                mach::block_release(completion as *mut _);
            }
        }),
    );
}

fn with_open_animation(change: impl FnOnce(&mut OldAnimation)) {
    if let Some(open) = OLD_ANIMATIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .last_mut()
    {
        change(open);
    }
}

fn with_open_timing(change: impl FnOnce(&mut BlockTiming)) {
    with_open_blocks(|blocks| {
        if let Some(block) = blocks.last_mut() {
            change(&mut block.timing);
        }
    });
}

/// Sends `selector` with as many entries from `arguments` as its name has colons.
fn send_to_delegate(delegate: Id, selector: Sel, arguments: &[usize]) {
    if selector == 0 {
        return;
    }
    let name = lock().sel_name(selector);
    let count = name.matches(':').count().min(arguments.len());
    runtime::send(delegate, &name, &arguments[..count]);
}

/// Resolves an animation delegate selector: explicit setting or first implemented default.
fn delegate_selector(delegate: Id, configured: Sel, defaults: &[&str]) -> Sel {
    if configured != 0 {
        return configured;
    }
    defaults
        .iter()
        .find(|name| runtime::responds(delegate, name))
        .map_or(0, |name| runtime::sel(name))
}

extern "C" fn set_animation_begins_from_current_state(_class: Class, _selector: Sel, value: u8) {
    with_open_timing(|timing| {
        timing.options = if value != 0 {
            timing.options | BEGIN_FROM_CURRENT_STATE
        } else {
            timing.options & !BEGIN_FROM_CURRENT_STATE
        };
    });
}

extern "C" fn begin_animations(_class: Class, _selector: Sel, identifier: Id, context: usize) {
    runtime::send(identifier, "retain", &[]);
    let open = OldAnimation {
        identifier,
        context,
        delegate: 0,
        will_start: 0,
        did_stop: 0,
    };
    OLD_ANIMATIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(open);
    open_block(view_timing(DEFAULT_OLD_ANIMATION_DURATION, 0.0, 0));
}

extern "C" fn set_animation_delegate(_class: Class, _selector: Sel, delegate: Id) {
    note_named(delegate);
    with_open_animation(|open| open.delegate = delegate);
}

extern "C" fn set_animation_will_start(_class: Class, _selector: Sel, selector: Sel) {
    with_open_animation(|open| open.will_start = selector);
}

extern "C" fn set_animation_did_stop(_class: Class, _selector: Sel, selector: Sel) {
    with_open_animation(|open| open.did_stop = selector);
}

extern "C" fn set_animation_delay(_class: Class, _selector: Sel, value: f64) {
    with_open_timing(|timing| timing.delay = value.max(0.0));
}

extern "C" fn set_animation_repeat_count(_class: Class, _selector: Sel, value: f32) {
    with_open_timing(|timing| timing.repeat_count = value as f64);
}

extern "C" fn set_animation_repeat_autoreverses(_class: Class, _selector: Sel, value: u8) {
    with_open_timing(|timing| timing.autoreverses = value != 0);
}

extern "C" fn commit_animations(_class: Class, _selector: Sel) {
    commit_old_animation(|work| run_loop::post(run_loop::Work::Native(work)));
}

extern "C" fn ignore_class_word(_class: Class, _selector: Sel, _value: usize) {}

/// Records a legacy view transition on the current animation block until commit.
extern "C" fn set_animation_transition(_class: Class, _selector: Sel, transition: usize, view: Id, _cache: u8) {
    with_open_blocks(|blocks| {
        if let Some(block) = blocks.last_mut() {
            block.transition = (view != 0 && transition != 0).then_some((view, transition));
        }
    });
}

/// Runs a block transition on `view`'s layer and invokes `completion` after `duration`.
extern "C" fn transition_with_view(
    _class: Class,
    _selector: Sel,
    view: Id,
    duration: f64,
    options: usize,
    animations: usize,
    completion: usize,
) {
    add_options_transition(view_layer(view, 0), duration, options);
    animate_with(view_timing(0.0, 0.0, 0), animations, completion, |work| {
        run_loop::post_after(duration.max(0.0), work)
    });
}
