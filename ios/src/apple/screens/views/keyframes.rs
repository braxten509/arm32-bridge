//! `UIView`'s keyframe animations: several changes, each at its own part of one animation.
//!
//! Used by `super::animations` (`register_class_methods`). Uses `super::{animations, view}`,
//! `graphics::animation`, `core_data::run_loop`, `shared::object` and `apple_system::mach`.
//!
//! Every property that the keyframes of one animation change gets a single `CAKeyframeAnimation` over the
//! whole time, so repeating and running backward work like for any other animation.
//!
//! Main parts, in order: the animation being described, `register`, its two methods, and making the animations.

use super::state::view_state;
use std::cell::RefCell;

use super::animations::{
    animate_blocks, close_changes, inherited, model_value, open_block, view_timing, when_all_stopped, BlockTiming,
};
use super::view::make_layer_for;
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::graphics::animation::{animate_view_keys, Value};
use crate::apple::shared::object::class_methods;
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::apple_system::mach;

/// `UIViewKeyframeAnimationOptions`' way of getting from one value to the next.
const MODE_SHIFT: usize = 10;
const MODE_MASK: usize = 7;
const DISCRETE: usize = 1;
const MODES: [&str; 5] = ["linear", "linear", "paced", "cubic", "cubicPaced"];
/// How long a jump takes, as a part of the whole.
const JUMP: f64 = 1e-6;

/// One property's change in one keyframe; the times are parts of the whole.
struct Change {
    view: Id,
    key: &'static str,
    start: f64,
    end: f64,
    before: Value,
    after: Value,
}

thread_local! {
    /// The keyframe animations whose blocks are running now, the innermost last.
    static OPEN: RefCell<Vec<Vec<Change>>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn register(view_class: Class) {
    class_methods(
        view_class,
        &[
            (
                "animateKeyframesWithDuration:delay:options:animations:completion:",
                animate_keyframes as usize,
            ),
            (
                "addKeyframeWithRelativeStartTime:relativeDuration:animations:",
                add_keyframe as usize,
            ),
        ],
    );
}

extern "C" fn animate_keyframes(
    _: Class,
    _: Sel,
    duration: f64,
    delay: f64,
    options: usize,
    animations: usize,
    completion: usize,
) {
    let timing = inherited(view_timing(duration, delay, options));
    OPEN.with(|open| open.borrow_mut().push(Vec::new()));
    // What changes outside of any keyframe takes the whole time.
    let mut started = animate_blocks(timing, animations);
    let changes = OPEN.with(|open| open.borrow_mut().pop()).unwrap_or_default();
    started.extend(start(changes, timing, options >> MODE_SHIFT & MODE_MASK));
    if completion != 0 {
        when_all_stopped(started, super::animations::finished_block(completion), |work| {
            run_loop::post(Work::Native(work))
        });
    }
}

extern "C" fn add_keyframe(_: Class, _: Sel, start: f64, duration: f64, animations: usize) {
    if animations == 0 {
        return;
    }
    if OPEN.with(|open| open.borrow().is_empty()) {
        return unsafe { mach::call_block(animations) };
    }
    // Only notes what changes; a block that lasts no time starts nothing itself.
    open_block(view_timing(0.0, 0.0, 0));
    unsafe { mach::call_block(animations) };
    let start = start.clamp(0.0, 1.0);
    let end = (start + duration.max(0.0)).clamp(start, 1.0);
    let changes = close_changes().into_iter().map(|(view, key, before)| Change {
        view,
        key,
        start,
        end,
        before,
        after: model_value(view, key),
    });
    let changes: Vec<Change> = changes.collect();
    OPEN.with(|open| {
        if let Some(innermost) = open.borrow_mut().last_mut() {
            innermost.extend(changes);
        }
    });
}

/// Values and times of one property over the whole animation.
fn steps(changes: &[&Change], jumps: bool) -> (Vec<Value>, Vec<f64>) {
    let mut value = changes[0].before;
    let (mut values, mut times) = (vec![value], vec![0.0]);
    for change in changes {
        let last = times[times.len() - 1];
        let (start, end) = if jumps {
            (change.start, change.start + JUMP)
        } else {
            (change.start, change.end.max(change.start + JUMP))
        };
        let start = start.max(last);
        if start > last {
            values.push(value);
            times.push(start);
        }
        value = change.after;
        values.push(value);
        times.push(end.max(start));
    }
    if times[times.len() - 1] < 1.0 {
        values.push(value);
        times.push(1.0);
    }
    (values, times)
}

fn start(changes: Vec<Change>, timing: BlockTiming, mode: usize) -> Vec<Id> {
    if timing.duration <= 0.0 {
        return Vec::new();
    }
    let mut known: Vec<(Id, &'static str)> = Vec::new();
    for change in &changes {
        if !known.contains(&(change.view, change.key)) {
            known.push((change.view, change.key));
        }
    }
    let mut started = Vec::new();
    for (view, key) in known {
        let mut own: Vec<&Change> = changes
            .iter()
            .filter(|change| change.view == view && change.key == key)
            .collect();
        own.sort_by(|first, second| first.start.total_cmp(&second.start));
        let (values, times) = steps(&own, mode == DISCRETE);
        if view_state(view).layer == 0 {
            make_layer_for(view);
        }
        let name = MODES.get(mode).copied().unwrap_or(MODES[0]);
        let copy = animate_view_keys(view_state(view).layer, key, &values, &times, name, timing.timing);
        if copy != 0 {
            started.push(copy);
        }
    }
    started
}
