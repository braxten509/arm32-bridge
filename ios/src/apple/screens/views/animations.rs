//! Block-based `UIView` animations and per-thread animation transaction tracking.
//!
//! Used by `views::mod` (re-exporting `will_change`), `views::{view, transitions, controller,
//! presentation}`, and `graphics::layers`. Records property changes inside open animation blocks
//! and turns changed properties into Core Animation layer animations when the block closes.
//!
//! Uses `super::{transitions, view}`, `crate::apple::core_data::run_loop`,
//! `crate::apple::graphics::{animation, drawing, layers}`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: option constants, `BlockTiming`/`OpenBlock` state, `will_change`,
//! transaction helpers for sibling modules, and block animation Objective-C class methods.

use std::cell::RefCell;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::transitions::add_view_transition;
use super::view::{make_layer_for, view_alpha, view_background, view_bounds, view_center, view_layer, view_state};
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::graphics::animation::{self, Curve, Spring, Value, ViewTiming};
use crate::apple::graphics::{drawing, layers};
use crate::apple::shared::object::class_methods;
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

/// `UIViewAnimationOptions` flags honored by block animations.
const LAYOUT_SUBVIEWS: usize = 1 << 0;
/// `UIViewAnimationOptionCurveLinear`.
const LINEAR_OPTION: usize = 3 << 16;
pub(super) const BEGIN_FROM_CURRENT_STATE: usize = 1 << 2;
const REPEAT_OPTION: usize = 1 << 3;
const AUTOREVERSE_OPTION: usize = 1 << 4;
const OVERRIDE_INHERITED_DURATION: usize = 1 << 5;
const OVERRIDE_INHERITED_CURVE: usize = 1 << 6;
const CURVE_OPTION_SHIFT: usize = 16;
const CURVE_MASK: usize = 3;

thread_local! {
    /// Each thread's open blocks, as Core Animation keeps a transaction per thread.
    static OPEN_BLOCKS: RefCell<Vec<OpenBlock>> = const { RefCell::new(Vec::new()) };
}

/// Tracks `+setAnimationsEnabled:` and `+performWithoutAnimation:`.
static ANIMATIONS_ENABLED: AtomicBool = AtomicBool::new(true);

/// Whether changes may be shown moving.
pub(crate) fn may_animate() -> bool {
    ANIMATIONS_ENABLED.load(Ordering::Relaxed)
}

/// Whether a `UIView` animation block is currently open on this thread.
pub(crate) fn in_animation() -> bool {
    OPEN_BLOCKS.with(|blocks| !blocks.borrow().is_empty())
}

/// A block's timing and the `UIViewAnimationOptions` bitmask it was given.
#[derive(Clone, Copy, Debug)]
pub(super) struct BlockTiming {
    pub(super) timing: ViewTiming,
    pub(super) options: usize,
}

impl Deref for BlockTiming {
    type Target = ViewTiming;
    fn deref(&self) -> &Self::Target {
        &self.timing
    }
}

impl DerefMut for BlockTiming {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.timing
    }
}

/// One open animation block: timing, recorded pre-change values, and optional view transition.
pub(super) struct OpenBlock {
    pub(super) timing: BlockTiming,
    pub(super) changes: Vec<(Id, &'static str, Value)>,
    pub(super) transition: Option<(Id, usize)>,
}

/// Records the pre-change value of `key` on `view` when an animation block is open.
///
/// Captures either the model value or (with `BeginFromCurrentState`) the currently presented
/// value, at most once per `(view, key)` within the innermost block.
pub(crate) fn will_change(view: Id, key: &'static str) {
    if !ANIMATIONS_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let noted = with_open_blocks(|blocks| {
        blocks.last().map(|block| {
            (
                block
                    .changes
                    .iter()
                    .any(|&(changed_view, changed_key, _)| changed_view == view && changed_key == key),
                block.timing.options,
            )
        })
    });
    let Some((false, options)) = noted else { return };
    let before = if options & BEGIN_FROM_CURRENT_STATE != 0 {
        shown_value(view, key)
    } else {
        model_value(view, key)
    };
    with_open_blocks(|blocks| {
        if let Some(block) = blocks.last_mut() {
            block.changes.push((view, key, before));
        }
    });
}

/// Registers block-based `UIView` animation class methods on `UIView`.
pub(super) fn register_class_methods(view_class: Class) {
    class_methods(
        view_class,
        &[
            ("animateWithDuration:animations:", animate_simple as usize),
            (
                "animateWithDuration:animations:completion:",
                animate_completion as usize,
            ),
            (
                "animateWithDuration:delay:options:animations:completion:",
                animate_delay as usize,
            ),
            (
                "animateWithDuration:delay:usingSpringWithDamping:initialSpringVelocity:options:animations:completion:",
                animate_spring as usize,
            ),
            ("performWithoutAnimation:", perform_without_animation as usize),
            ("setAnimationsEnabled:", set_animations_enabled as usize),
            ("areAnimationsEnabled", animations_enabled as usize),
        ],
    );
    super::keyframes::register(view_class);
}

pub(super) fn with_open_blocks<Result>(action: impl FnOnce(&mut Vec<OpenBlock>) -> Result) -> Result {
    OPEN_BLOCKS.with(|blocks| action(&mut blocks.borrow_mut()))
}

/// Reports whether the innermost open animation block requests immediate subview layout.
pub(super) fn block_lays_out() -> bool {
    with_open_blocks(|blocks| {
        blocks
            .last()
            .is_some_and(|block| block.timing.options & LAYOUT_SUBVIEWS != 0)
    })
}

/// Converts a `UIViewAnimationOptions` or `UIViewAnimationCurve` integer into a `Curve`.
pub(super) fn view_curve(curve: usize) -> Curve {
    Curve::named(match curve & CURVE_MASK {
        1 => "easeIn",
        2 => "easeOut",
        3 => "linear",
        _ => "easeInEaseOut",
    })
    .unwrap_or(Curve::LINEAR)
}

pub(super) fn view_timing(duration: f64, delay: f64, options: usize) -> BlockTiming {
    let timing = ViewTiming {
        duration,
        delay: delay.max(0.0),
        curve: view_curve(options >> CURVE_OPTION_SHIFT),
        spring: None,
        repeat_count: if options & REPEAT_OPTION != 0 {
            f64::INFINITY
        } else {
            0.0
        },
        autoreverses: options & AUTOREVERSE_OPTION != 0,
        asked: run_loop::animation_time(),
    };
    BlockTiming { timing, options }
}

pub(super) fn open_block(timing: BlockTiming) {
    with_open_blocks(|blocks| {
        blocks.push(OpenBlock {
            timing,
            changes: Vec::new(),
            transition: None,
        })
    });
}

/// Closes the innermost animation block and attaches Core Animation animations for each change.
///
/// Any property that still equals its pre-change value is skipped so an already-running
/// animation continues uninterrupted. Returns the list of started animation handles.
pub(super) fn close_block() -> Vec<Id> {
    let Some(block) = with_open_blocks(|blocks| blocks.pop()) else {
        return Vec::new();
    };
    if block.timing.duration <= 0.0 {
        return Vec::new();
    }
    let mut started = Vec::new();
    if let Some((view, transition)) = block.transition {
        let copy = add_view_transition(
            view_layer(view, 0),
            transition,
            block.timing.duration,
            block.timing.curve,
        );
        if copy != 0 {
            started.push(copy);
        }
    }
    for (view, key, before) in block.changes {
        if model_value(view, key) == before {
            continue;
        }
        if view_state(view).layer == 0 {
            make_layer_for(view);
        }
        let copy = animation::animate_view_change(view_state(view).layer, key, before, block.timing.timing);
        if copy != 0 {
            started.push(copy);
        }
    }
    started
}

/// Invokes `done` once every animation in `started` stops, or defers via `later` when empty.
pub(super) fn when_all_stopped(
    started: Vec<Id>,
    done: Box<dyn FnOnce(bool) + Send>,
    later: impl FnOnce(Box<dyn FnOnce() + Send>),
) {
    if started.is_empty() {
        later(Box::new(move || done(true)));
        return;
    }
    let left = Arc::new(Mutex::new((started.len(), true, Some(done))));
    for handle in started {
        let left = left.clone();
        animation::when_stopped(
            handle,
            Box::new(move |finished| {
                let done = {
                    let mut left = left.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    left.0 -= 1;
                    left.1 &= finished;
                    if left.0 == 0 {
                        left.2.take().map(|done| (done, left.1))
                    } else {
                        None
                    }
                };
                if let Some((done, finished)) = done {
                    done(finished);
                }
            }),
        );
    }
}

/// Runs `animations` inside an open animation block and schedules `completion` when done.
pub(super) fn animate_with(
    timing: BlockTiming,
    animations: usize,
    completion: usize,
    later: impl FnOnce(Box<dyn FnOnce() + Send>),
) {
    let started = animate_blocks(timing, animations);
    if completion != 0 {
        when_all_stopped(started, finished_block(completion), later);
    }
}

/// Runs `animations` inside an open animation block; returns the animations it started.
pub(super) fn animate_blocks(timing: BlockTiming, animations: usize) -> Vec<Id> {
    open_block(timing);
    if animations != 0 {
        unsafe { mach::call_block(animations) };
    }
    close_block()
}

/// Closes the innermost block without starting anything: what changed in it, with the values before.
pub(super) fn close_changes() -> Vec<(Id, &'static str, Value)> {
    let block = with_open_blocks(|blocks| blocks.pop());
    let changes = block.map(|block| block.changes).unwrap_or_default();
    changes
        .into_iter()
        .filter(|(view, key, before)| model_value(*view, key) != *before)
        .collect()
}

/// Copies a completion block and returns what calls it once, with whether the animations got to their end.
pub(super) fn finished_block(completion: usize) -> Box<dyn FnOnce(bool) + Send> {
    let block = mach::block_copy(completion as *mut _) as usize;
    Box::new(move |finished: bool| {
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, u8) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, finished as u8);
        // UIViewAnimationBlockDelegate lets go of its copy when it goes.
        mach::block_release(block as *mut _);
    })
}

pub(super) extern "C" fn animate_delay(
    _class: Class,
    _selector: Sel,
    duration: f64,
    delay: f64,
    options: usize,
    animations: usize,
    completion: usize,
) {
    animate(view_timing(duration, delay, options), animations, completion);
}

/// Reads the view's model value for an animated key path (using its layer's 3D transform).
pub(super) fn model_value(view: Id, key: &str) -> Value {
    let layer = view_state(view).layer;
    match key {
        "opacity" => Value::Number(view_alpha(view, 0)),
        "transform" if layer != 0 => Value::Transform(layers::transform(layer)),
        "transform" => Value::Transform(layers::affine_to_3d(view_state(view).transform)),
        "bounds" => Value::Rect(view_bounds(view, 0)),
        "backgroundColor" => Value::Color(drawing::color_rgba(view_background(view, 0)).unwrap_or([0.0; 4])),
        _ => Value::Point(view_center(view, 0)),
    }
}

/// Reads the currently presented value of `key` on `view`'s layer (animations included).
fn shown_value(view: Id, key: &str) -> Value {
    match view_state(view).layer {
        0 => model_value(view, key),
        // A view's layer's bounds are the view's (not in animation::model_of).
        layer if key == "bounds" => {
            animation::presented_value_at(layer, key, model_value(view, key), run_loop::animation_time())
        }
        layer => animation::shown_value(layer, key).unwrap_or_else(|| model_value(view, key)),
    }
}

/// Inherits duration and curve from an enclosing animation block unless overridden by options.
pub(super) fn inherited(mut timing: BlockTiming) -> BlockTiming {
    if let Some(outer) = with_open_blocks(|blocks| blocks.last().map(|block| block.timing)) {
        if timing.options & OVERRIDE_INHERITED_DURATION == 0 {
            timing.duration = outer.duration;
        }
        if timing.options & OVERRIDE_INHERITED_CURVE == 0 {
            timing.curve = outer.curve;
            timing.spring = timing.spring.or(outer.spring);
        }
    }
    timing
}

fn animate(timing: BlockTiming, animations: usize, completion: usize) {
    animate_with(inherited(timing), animations, completion, |work| {
        run_loop::post(Work::Native(work))
    });
}

/// Animates the changes `work` makes, on a spring of this damping if one is given, then calls `done`.
pub(crate) fn animate_here(
    seconds: f64,
    damping: Option<f64>,
    work: impl FnOnce(),
    done: Option<Box<dyn FnOnce(bool) + Send>>,
) {
    let mut timing = view_timing(seconds, 0.0, 0);
    timing.spring = damping.map(|damping| Spring::lasting(seconds, damping, 0.0));
    open_block(timing);
    work();
    let started = close_block();
    if let Some(done) = done {
        when_all_stopped(started, done, |work| run_loop::post(Work::Native(work)));
    }
}

/// Like `animate_here`, all the way at one speed, for a change that a finger steers.
pub(crate) fn animate_evenly(seconds: f64, work: impl FnOnce(), done: Box<dyn FnOnce(bool) + Send>) {
    open_block(view_timing(seconds, 0.0, LINEAR_OPTION));
    work();
    let started = close_block();
    when_all_stopped(started, done, |work| run_loop::post(Work::Native(work)));
}

extern "C" fn animate_simple(_class: Class, _selector: Sel, duration: f64, animations: usize) {
    animate(view_timing(duration, 0.0, 0), animations, 0);
}

extern "C" fn animate_completion(_class: Class, _selector: Sel, duration: f64, animations: usize, completion: usize) {
    animate(view_timing(duration, 0.0, 0), animations, completion);
}

#[allow(clippy::too_many_arguments)]
extern "C" fn animate_spring(
    _class: Class,
    _selector: Sel,
    duration: f64,
    delay: f64,
    damping: f64,
    velocity: f64,
    options: usize,
    animations: usize,
    completion: usize,
) {
    let mut timing = inherited(view_timing(duration, delay, options));
    timing.spring = Some(Spring::lasting(timing.duration, damping, velocity));
    animate_with(timing, animations, completion, |work| {
        run_loop::post(Work::Native(work))
    });
}

extern "C" fn perform_without_animation(_class: Class, _selector: Sel, actions: usize) {
    let previous = ANIMATIONS_ENABLED.swap(false, Ordering::Relaxed);
    animate_with(view_timing(0.0, 0.0, 0), actions, 0, |_| {});
    ANIMATIONS_ENABLED.store(previous, Ordering::Relaxed);
}

/// Runs our own work with animations off, like `performWithoutAnimation:` a game's.
pub fn without_animation(work: impl FnOnce()) {
    let previous = ANIMATIONS_ENABLED.swap(false, Ordering::Relaxed);
    work();
    ANIMATIONS_ENABLED.store(previous, Ordering::Relaxed);
}

extern "C" fn set_animations_enabled(_class: Class, _selector: Sel, value: u8) {
    ANIMATIONS_ENABLED.store(value != 0, Ordering::Relaxed);
}

extern "C" fn animations_enabled(_class: Class, _selector: Sel) -> bool {
    ANIMATIONS_ENABLED.load(Ordering::Relaxed)
}
