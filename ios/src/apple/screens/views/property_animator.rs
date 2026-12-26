//! `UIViewPropertyAnimator`: view animations a game can pause, move by hand, turn around and take up again.
//!
//! Used by `super::register`. Uses `super::{animations, timing_parameters, view}`,
//! `crate::apple::graphics::{animation, drawing, layers}`, `crate::apple::core_data::run_loop`,
//! `crate::apple::shared` and `crate::apple_system::mach`.
//!
//! Main parts, in order: `Move`, `Leg` and `Animator`, the table of animators, `register`, the steps an animator
//! takes (`wake`, `go`, `hold_still`, `settle`), and the Objective-C methods.
//!
//! Views get their new values at once, as with the animations of a block; what is shown on the way is the animator's.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::animations::{model_value, open_block, view_curve, view_timing, with_open_blocks, BEGIN_FROM_CURRENT_STATE};
use super::timing_parameters::{make_cubic, make_spring, pace_of, Pace};
use super::view::{
    view_layer, view_set_alpha, view_set_background, view_set_bounds, view_set_center, view_set_transform,
};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::animation::{steer, stop_steering, Curve, Value, ViewTiming};
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::layers;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple::shared::stored_settings::{stored_setting, stored_settings, Setting};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

const INSTANCE_SIZE: usize = 8;
const CURVE_OPTION_SHIFT: usize = 16;

/// `UIViewAnimatingState`.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Stage {
    #[default]
    Inactive = 0,
    Active = 1,
    Stopped = 2,
}

/// `UIViewAnimatingPosition`.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Position {
    End = 0,
    Start = 1,
    Current = 2,
}

/// One value the game's blocks changed.
#[derive(Clone, Copy)]
struct Move {
    view: Id,
    key: &'static str,
    before: Value,
    after: Value,
    /// How far the animator is when this one sets off.
    start: f64,
}

impl Move {
    /// How far this value is when the animator is at `progress`.
    fn share(&self, progress: f64) -> f64 {
        let rest = 1.0 - self.start;
        if rest <= 0.0 {
            return if progress >= 1.0 { 1.0 } else { 0.0 };
        }
        ((progress - self.start) / rest).max(0.0)
    }

    fn at(&self, progress: f64) -> Value {
        let share = self.share(progress);
        Value::lerp(self.before, self.after, share).unwrap_or(if share < 0.5 { self.before } else { self.after })
    }

    fn put(&self, value: Value) {
        match value {
            Value::Number(alpha) => view_set_alpha(self.view, 0, alpha),
            Value::Point(center) => view_set_center(self.view, 0, center),
            Value::Rect(bounds) => view_set_bounds(self.view, 0, bounds),
            Value::Transform(matrix) => view_set_transform(self.view, 0, layers::affine_of(matrix)),
            Value::Color([red, green, blue, alpha]) => {
                let color = super::color(red, green, blue, alpha);
                view_set_background(self.view, 0, color);
                counted::release(color);
            }
            Value::Vector3(_) | Value::Vector4(_) => {}
        }
    }
}

/// The way an animator is on: from one progress to another, from `begun` on.
#[derive(Clone, Copy)]
struct Leg {
    begun: f64,
    duration: f64,
    from: f64,
    to: f64,
    pace: Pace,
}

impl Leg {
    fn progress(&self, now: f64) -> f64 {
        self.from + (self.to - self.from) * self.pace.at((now - self.begun).max(0.0), self.duration)
    }
}

#[derive(Default)]
struct Animator {
    stage: Stage,
    duration: f64,
    delay: f64,
    /// The game's blocks that have not run yet, each with the progress it sets off at.
    blocks: Vec<(usize, f64)>,
    completions: Vec<usize>,
    moves: Vec<Move>,
    /// `None` while it is paused.
    leg: Option<Leg>,
    progress: f64,
    is_reversed: bool,
    /// Counts the legs, so that the end of an old one is not taken for that of the new one.
    legs: u64,
}

impl Animator {
    fn progress(&self) -> f64 {
        let on_its_way = self.leg.map(|leg| leg.progress(run_loop::animation_time()));
        on_its_way.unwrap_or(self.progress)
    }
}

type Table = Option<HashMap<Id, Animator>>;
static ANIMATORS: Mutex<Table> = Mutex::new(None);

fn table() -> MutexGuard<'static, Table> {
    ANIMATORS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Reads or changes an animator; no game code may run in `action`.
fn with<Answer>(this: Id, action: impl FnOnce(&mut Animator) -> Answer) -> Answer {
    action(table().get_or_insert_with(HashMap::new).entry(this).or_default())
}

pub(super) fn register() {
    let class = define_class("UIViewPropertyAnimator", "NSObject", INSTANCE_SIZE);
    class_methods(
        class,
        &[(
            "runningPropertyAnimatorWithDuration:delay:options:animations:completion:",
            running_animator as usize,
        )],
    );
    methods(
        class,
        &[
            ("initWithDuration:timingParameters:", init_with_parameters as usize),
            ("initWithDuration:curve:animations:", init_with_curve as usize),
            (
                "initWithDuration:controlPoint1:controlPoint2:animations:",
                init_with_points as usize,
            ),
            ("initWithDuration:dampingRatio:animations:", init_with_ratio as usize),
            ("addAnimations:", add_animations as usize),
            ("addAnimations:delayFactor:", add_animations_later as usize),
            ("addCompletion:", add_completion as usize),
            ("startAnimation", start as usize),
            ("startAnimationAfterDelay:", start_later as usize),
            ("pauseAnimation", pause as usize),
            ("stopAnimation:", stop as usize),
            ("finishAnimationAtPosition:", finish as usize),
            (
                "continueAnimationWithTimingParameters:durationFactor:",
                continue_with as usize,
            ),
            ("state", state as usize),
            ("isRunning", is_running as usize),
            ("isReversed", is_reversed as usize),
            ("setReversed:", set_reversed as usize),
            ("fractionComplete", fraction as usize),
            ("setFractionComplete:", set_fraction as usize),
            ("duration", duration as usize),
            ("delay", delay as usize),
        ],
    );
    stored_settings(
        class,
        &[
            ("timingParameters", Setting::Object),
            ("isInterruptible", Setting::Flag(true)),
            ("isUserInteractionEnabled", Setting::Flag(true)),
            ("isManualHitTestingEnabled", Setting::Flag(false)),
            ("scrubsLinearly", Setting::Flag(true)),
            ("pausesOnCompletion", Setting::Flag(false)),
        ],
    );
    runtime::on_object_finished(|object| {
        let gone = table().as_mut().and_then(|table| table.remove(&object));
        if let Some(animator) = gone {
            let blocks = animator.blocks.into_iter().map(|(block, _)| block);
            for block in blocks.chain(animator.completions) {
                mach::block_release(block as *mut BlockHeader);
            }
        }
    });
}

fn copied(block: usize) -> usize {
    mach::block_copy(block as *mut BlockHeader) as usize
}

// ----- What an animator does -----

/// Runs the blocks that are waiting and notes what they change.
fn run_blocks(this: Id) {
    let blocks = with(this, |animator| std::mem::take(&mut animator.blocks));
    for (block, start) in blocks {
        open_block(view_timing(0.0, 0.0, BEGIN_FROM_CURRENT_STATE));
        // SAFETY: `copied` made it, and it takes nothing.
        unsafe { mach::call_block(block) };
        let changes = with_open_blocks(Vec::pop).map_or_else(Vec::new, |open| open.changes);
        mach::block_release(block as *mut BlockHeader);
        for (view, key, before) in changes {
            let after = model_value(view, key);
            if after == before {
                continue;
            }
            counted::retain(view);
            with(this, |animator| {
                animator.moves.push(Move {
                    view,
                    key,
                    before,
                    after,
                    start,
                });
            });
        }
    }
}

/// Makes a waiting animator active. It keeps itself until it is done.
fn wake(this: Id) {
    let was_asleep = with(this, |animator| {
        let was_asleep = animator.stage == Stage::Inactive;
        if was_asleep {
            animator.stage = Stage::Active;
            animator.progress = 0.0;
        }
        was_asleep
    });
    if was_asleep {
        counted::retain(this);
    }
    run_blocks(this);
}

/// The last block to change a value is the one that is seen.
fn shown_moves(moves: &[Move]) -> Vec<Move> {
    let mut shown: Vec<Move> = Vec::new();
    for one in moves {
        shown.retain(|other| (other.view, other.key) != (one.view, one.key));
        shown.push(*one);
    }
    shown
}

fn hold_still(this: Id) {
    let (moves, progress) = with(this, |animator| {
        animator.progress = animator.progress();
        animator.leg = None;
        animator.legs += 1;
        (shown_moves(&animator.moves), animator.progress)
    });
    for one in moves {
        let value = one.at(progress);
        steer(view_layer(one.view, 0), one.key, value, value, None);
    }
}

/// Sets off from where the animator is to its end, or to its start when it is reversed.
fn go(this: Id, pace: Pace, seconds: f64, delay: f64) {
    let (moves, leg, number) = with(this, |animator| {
        let from = animator.progress();
        let leg = Leg {
            begun: run_loop::animation_time() + delay,
            duration: pace.duration(seconds).max(0.0),
            from,
            to: if animator.is_reversed { 0.0 } else { 1.0 },
            pace,
        };
        animator.progress = from;
        animator.leg = Some(leg);
        animator.legs += 1;
        (shown_moves(&animator.moves), leg, animator.legs)
    });
    for one in moves {
        // One that sets off later waits for its share of the way.
        let ahead = (one.start - leg.from).max(0.0);
        let wait = if ahead > 0.0 && leg.to > leg.from {
            leg.duration * (ahead / (leg.to - leg.from)).min(1.0)
        } else {
            0.0
        };
        let timing = ViewTiming {
            duration: (leg.duration - wait).max(f64::MIN_POSITIVE),
            delay: delay + wait,
            curve: pace.curve(),
            spring: pace.spring(leg.duration - wait),
            repeat_count: 0.0,
            autoreverses: false,
            asked: leg.begun - delay,
        };
        let layer = view_layer(one.view, 0);
        steer(layer, one.key, one.at(leg.from), one.at(leg.to), Some(timing));
    }
    let ended = Box::new(move || {
        let still_this_leg = table()
            .as_ref()
            .and_then(|table| table.get(&this))
            .is_some_and(|animator| animator.legs == number);
        if still_this_leg {
            arrive(this);
        }
    });
    run_loop::post_after(delay + leg.duration, ended);
}

/// The end of the way.
fn arrive(this: Id) {
    let at_start = with(this, |animator| {
        animator.progress = animator.leg.map_or(animator.progress, |leg| leg.to);
        animator.leg = None;
        animator.progress <= 0.0
    });
    if stored_setting(this, "pausesOnCompletion").is_some_and(|value| value != 0) {
        return;
    }
    let position = if at_start { Position::Start } else { Position::End };
    settle(this, position);
    rest(this, Some(position));
}

/// Lets go of what is shown and leaves every value at `position`.
fn settle(this: Id, position: Position) {
    let (moves, progress, was_stopped) = with(this, |animator| {
        let progress = animator.progress();
        animator.progress = progress;
        animator.leg = None;
        animator.legs += 1;
        (
            std::mem::take(&mut animator.moves),
            progress,
            animator.stage == Stage::Stopped,
        )
    });
    for one in shown_moves(&moves) {
        match position {
            // Stopping has left the values where they were seen.
            Position::End if was_stopped => one.put(one.after),
            Position::Current if was_stopped => {}
            // Already so, unless the game has changed it since.
            Position::End => {}
            Position::Start => one.put(one.before),
            Position::Current => one.put(one.at(progress)),
        }
        stop_steering(view_layer(one.view, 0), one.key);
    }
    moves.into_iter().for_each(|one| counted::release(one.view));
}

/// Makes the animator inactive and tells the game, unless it is not to hear.
fn rest(this: Id, position: Option<Position>) {
    let (was_awake, completions) = with(this, |animator| {
        let was_awake = animator.stage != Stage::Inactive;
        animator.stage = Stage::Inactive;
        animator.progress = 0.0;
        (was_awake, std::mem::take(&mut animator.completions))
    });
    for block in completions {
        if let Some(position) = position {
            let header = block as *const BlockHeader;
            // SAFETY: `copied` made it, and a completion takes the position.
            unsafe {
                let invoke: extern "C" fn(usize, isize) = std::mem::transmute((*header).invoke);
                invoke(block, position as isize);
            }
        }
        mach::block_release(block as *mut BlockHeader);
    }
    if was_awake {
        counted::release(this);
    }
}

// ----- The methods -----

fn set_up(this: Id, seconds: f64, parameters: Id, animations: usize) -> Id {
    property_set_object(this, "timingParameters", parameters);
    with(this, |animator| animator.duration = seconds.max(0.0));
    add_animations_later(this, 0, animations, 0.0);
    this
}

extern "C" fn init_with_parameters(this: Id, _: Sel, seconds: f64, parameters: Id) -> Id {
    set_up(this, seconds, parameters, 0)
}

extern "C" fn init_with_curve(this: Id, _: Sel, seconds: f64, curve: usize, animations: usize) -> Id {
    set_up_owned(this, seconds, make_cubic(view_curve(curve)), animations)
}

extern "C" fn init_with_points(this: Id, _: Sel, seconds: f64, first: Point, second: Point, animations: usize) -> Id {
    let curve = Curve([first.x, first.y, second.x, second.y]);
    set_up_owned(this, seconds, make_cubic(curve), animations)
}

extern "C" fn init_with_ratio(this: Id, _: Sel, seconds: f64, ratio: f64, animations: usize) -> Id {
    set_up_owned(this, seconds, make_spring(ratio), animations)
}

fn set_up_owned(this: Id, seconds: f64, parameters: Id, animations: usize) -> Id {
    set_up(this, seconds, parameters, animations);
    counted::release(parameters);
    this
}

extern "C" fn running_animator(
    class: Class,
    _: Sel,
    seconds: f64,
    delay: f64,
    options: usize,
    animations: usize,
    completion: usize,
) -> Id {
    let made = runtime::alloc_instance(class);
    let curve = make_cubic(view_curve(options >> CURVE_OPTION_SHIFT));
    set_up_owned(made, seconds, curve, animations);
    add_completion(made, 0, completion);
    start_later(made, 0, delay);
    counted::autorelease(made)
}

extern "C" fn add_animations(this: Id, _: Sel, animations: usize) {
    add_animations_later(this, 0, animations, 0.0);
}

/// `factor` is the part of the time that is left after which the changes set off.
extern "C" fn add_animations_later(this: Id, _: Sel, animations: usize, factor: f64) {
    if animations == 0 {
        return;
    }
    let block = copied(animations);
    let is_active = with(this, |animator| {
        let now = if animator.stage == Stage::Active {
            animator.progress().clamp(0.0, 1.0)
        } else {
            0.0
        };
        let start = now + (1.0 - now) * factor.clamp(0.0, 1.0);
        animator.blocks.push((block, start));
        animator.stage == Stage::Active
    });
    if is_active {
        let running = with(this, |animator| animator.leg);
        run_blocks(this);
        match running {
            Some(leg) => {
                let left = leg.begun + leg.duration - run_loop::animation_time();
                go(this, leg.pace, left.max(0.0), 0.0);
            }
            None => hold_still(this),
        }
    }
}

extern "C" fn add_completion(this: Id, _: Sel, completion: usize) {
    if completion != 0 {
        let block = copied(completion);
        with(this, |animator| animator.completions.push(block));
    }
}

extern "C" fn start(this: Id, _: Sel) {
    start_later(this, 0, 0.0);
}

extern "C" fn start_later(this: Id, _: Sel, seconds: f64) {
    match with(this, |animator| (animator.stage, animator.leg.is_some())) {
        (Stage::Inactive, _) => {
            with(this, |animator| animator.delay = seconds.max(0.0));
            wake(this);
            let whole = with(this, |animator| animator.duration);
            go(this, own_pace(this), whole, seconds.max(0.0));
        }
        (Stage::Active, false) => continue_with(this, 0, 0, 0.0),
        _ => {}
    }
}

fn own_pace(this: Id) -> Pace {
    pace_of(stored_setting(this, "timingParameters").unwrap_or(0) as Id)
}

extern "C" fn pause(this: Id, _: Sel) {
    if with(this, |animator| animator.stage) != Stage::Stopped {
        wake(this);
        hold_still(this);
    }
}

/// With a `factor` of 0 it takes the time that was left.
extern "C" fn continue_with(this: Id, _: Sel, parameters: Id, factor: f64) {
    let (stage, seconds) = with(this, |animator| {
        let progress = animator.progress().clamp(0.0, 1.0);
        let left = if animator.is_reversed { progress } else { 1.0 - progress };
        let share = if factor > 0.0 { factor } else { left };
        (animator.stage, animator.duration * share)
    });
    if stage == Stage::Active {
        let pace = if parameters == 0 {
            own_pace(this)
        } else {
            pace_of(parameters)
        };
        go(this, pace, seconds, 0.0);
    }
}

extern "C" fn stop(this: Id, _: Sel, without_finishing: bool) {
    if with(this, |animator| animator.stage) != Stage::Active {
        return;
    }
    if without_finishing {
        settle(this, Position::Current);
        rest(this, None);
    } else {
        // The values stay as they are seen now. What they come from and go to is kept: the game still chooses the end.
        let (moves, progress) = with(this, |animator| {
            let progress = animator.progress();
            animator.leg = None;
            animator.legs += 1;
            animator.progress = 0.0;
            animator.stage = Stage::Stopped;
            (shown_moves(&animator.moves), progress)
        });
        for one in moves {
            one.put(one.at(progress));
            stop_steering(view_layer(one.view, 0), one.key);
        }
    }
}

extern "C" fn finish(this: Id, _: Sel, position: isize) {
    if with(this, |animator| animator.stage) != Stage::Stopped {
        return;
    }
    let position = match position {
        0 => Position::End,
        1 => Position::Start,
        _ => Position::Current,
    };
    settle(this, position);
    rest(this, Some(position));
}

extern "C" fn state(this: Id, _: Sel) -> isize {
    with(this, |animator| animator.stage) as isize
}

extern "C" fn is_running(this: Id, _: Sel) -> bool {
    with(this, |animator| animator.leg.is_some())
}

extern "C" fn is_reversed(this: Id, _: Sel) -> bool {
    with(this, |animator| animator.is_reversed)
}

extern "C" fn set_reversed(this: Id, _: Sel, value: bool) {
    let turned = with(this, |animator| {
        let turned = animator.is_reversed != value;
        animator.is_reversed = value;
        turned && animator.leg.is_some()
    });
    if turned {
        continue_with(this, 0, 0, 0.0);
    }
}

extern "C" fn fraction(this: Id, _: Sel) -> f64 {
    with(this, |animator| animator.progress())
}

extern "C" fn set_fraction(this: Id, _: Sel, value: f64) {
    if with(this, |animator| animator.stage) == Stage::Stopped {
        return;
    }
    wake(this);
    with(this, |animator| {
        animator.leg = None;
        animator.progress = value;
    });
    hold_still(this);
}

extern "C" fn duration(this: Id, _: Sel) -> f64 {
    let whole = with(this, |animator| animator.duration);
    own_pace(this).duration(whole)
}

extern "C" fn delay(this: Id, _: Sel) -> f64 {
    with(this, |animator| animator.delay)
}
