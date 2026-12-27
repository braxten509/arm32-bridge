//! Running animation table, transaction commit alignment, wake scheduling, and delegate callbacks.
//!
//! Used by `super::{layer_bridge, query}`, `crate::apple::core_data::run_loop`, `graphics::layers`,
//! and `crate::apple::screens::views`. Uses `super::{curves, objects, program, timing, values, DEFAULT_DURATION}`,
//! `super::super::{drawing, layers, pictures}`, `crate::apple::core_data::{changes, run_loop, string}`,
//! `crate::apple::services::small_classes`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: timing constants and global state (`RUNNING`, `WAKE`, `WHEN_STOPPED`),
//! `Running` and `ViewTiming` types, public lifecycle entry points (`add`, `commit`, `tick`,
//! `reschedule`, `animate_view_change`, `when_stopped`), crate/submodule helpers, and private
//! wake/delegate helpers.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::ThreadId;

use super::super::{drawing, layers, pictures};
use super::curves::{make_curve, Curve};
use super::objects::{anim_set_delegate, hold, number, object, set_number};
use super::program::{program_of, Program};
use super::spring::Spring;
use super::timing::timing_of;
use super::values::{boxed_value, Value};
use super::DEFAULT_DURATION;
use crate::apple::core_data::{changes, collections, run_loop, string};
use crate::apple::services::small_classes;
use crate::apple_objects::runtime::{self, Id};

const WAKE_EPSILON_SECONDS: f64 = 1e-6;
const LATE_COMMIT_LOG_SECONDS: f64 = 0.03;
const MAX_LATE_COMMIT_LOGS: usize = 20;

static RUNNING: Mutex<Vec<Running>> = Mutex::new(Vec::new());
/// Next scheduled animation wake time in animation clock seconds (`INFINITY` when unarmed).
static WAKE: Mutex<f64> = Mutex::new(f64::INFINITY);
/// Callbacks queued for when a copied animation finishes (`true`) or is cancelled (`false`).
static WHEN_STOPPED: Mutex<Vec<(Id, Box<dyn FnOnce(bool) + Send>)>> = Mutex::new(Vec::new());

/// One active or retained animation entry attached to a layer.
pub(super) struct Running {
    pub(super) layer: Id,
    pub(super) key: Option<String>,
    /// Internal copy of the animation passed to `-addAnimation:forKey:`.
    pub(super) animation: Id,
    pub(super) started: bool,
    pub(super) stopped: bool,
    /// Media time and thread recorded when an animation began implicitly on add; shifted on commit.
    pub(super) begun_on_add: Option<(f64, ThreadId)>,
    /// Cached delegate response flags for `animationDidStart:` and `animationDidStop:finished:`.
    pub(super) tells: (bool, bool),
    /// Compiled plain-data program read at add and refreshed at transaction commit.
    pub(super) program: Arc<Program>,
}

/// Animation parameters passed from a `UIView` animation block (`crate::apple::screens::views`).
#[derive(Clone, Copy, Debug)]
pub struct ViewTiming {
    pub duration: f64,
    pub delay: f64,
    pub curve: Curve,
    /// Takes the place of the curve.
    pub spring: Option<Spring>,
    pub repeat_count: f64,
    pub autoreverses: bool,
    /// Media time when the block opened; all animations in the block align together at commit.
    pub asked: f64,
}

/// Copies and attaches `animation` to `layer` under `key`, returning the internal copy.
///
/// Replaces any existing animation with the same key (`"transition"` for `CATransition`), applies
/// transaction defaults for duration/delegate/timing function, and schedules a start tick.
pub fn add(layer: Id, animation: Id, key: Id) -> Id {
    if animation == 0 {
        return 0;
    }
    let transition = layers::is_kind(animation, "CATransition");
    let key = if transition {
        Some("transition".to_string())
    } else if key == 0 {
        None
    } else {
        Some(string::get(key))
    };
    if key.is_some() {
        remove_where(|entry| entry.layer == layer && entry.key == key);
    }
    let copy = runtime::send(animation, "copy", &[]);
    if number(copy, "duration", 0.0) <= 0.0 {
        set_number(copy, "duration", small_classes::animation_duration());
    }
    if number(copy, "duration", 0.0) <= 0.0 {
        let tells = delegate_tells(copy);
        tell_started(copy, tells);
        tell_stopped(copy, true, tells);
        let_go(copy);
        return copy;
    }
    if let Some(key_name) = &key {
        if object(copy, "keyPath") == 0 && layers::is_kind(copy, "CAPropertyAnimation") {
            hold(copy, "keyPath", string::make(key_name));
        }
    }
    if object(copy, "delegate") == 0 {
        let delegate = small_classes::animation_delegate();
        if delegate != 0 {
            anim_set_delegate(copy, 0, delegate);
        }
    }
    let tells = delegate_tells(copy);
    if object(copy, "timingFunction") == 0 {
        let curve = small_classes::animation_timing();
        if curve != 0 {
            hold(copy, "timingFunction", curve);
        }
    }
    let now = run_loop::animation_time();
    let begun_on_add = (number(copy, "beginTime", 0.0) == 0.0).then_some((now, std::thread::current().id()));
    if begun_on_add.is_some() {
        set_number(copy, "beginTime", layers::local_time(layer, now));
    }
    small_classes::animation_added(copy);
    let committed = begun_on_add.map(|_| layers::local_time(layer, now));
    let program = Arc::new(Program {
        committed,
        ..program_of(copy, DEFAULT_DURATION)
    });
    running().push(Running {
        layer,
        key,
        animation: copy,
        started: false,
        stopped: false,
        begun_on_add,
        tells,
        program,
    });
    wake_at(now);
    changes::changed(layer);
    pictures::draw_soon();
    copy
}

/// Commits newly created layers and aligns implicit-begin animations added on this turn to now.
pub fn commit() {
    layers::commit_new();
    commit_at(None, run_loop::animation_time());
}

/// Reports whether the current thread added animations that have not yet committed.
pub fn uncommitted() -> bool {
    let current_thread = std::thread::current().id();
    running()
        .iter()
        .any(|entry| entry.begun_on_add.is_some_and(|(_, thread)| thread == current_thread))
}

/// Delivers due start/stop delegate callbacks, drops completed animations, and arms the next wake.
pub fn tick() {
    tick_at(None, run_loop::animation_time());
}

/// Re-arms the wake timer immediately after a layer's speed, offset, or begin time changes.
pub fn reschedule() {
    if !running().is_empty() {
        wake_at(run_loop::animation_time());
    }
}

/// Starts a `CABasicAnimation` for a `UIView` animation block change from `from` to the new model value.
pub fn animate_view_change(layer: Id, key: &str, from: Value, timing: ViewTiming) -> Id {
    let class = if timing.spring.is_some() {
        "CASpringAnimation"
    } else {
        "CABasicAnimation"
    };
    let animation = runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
    let key = string::make(key);
    hold(animation, "keyPath", key);
    hold(animation, "fromValue", boxed_value(from));
    set_number(animation, "duration", timing.duration);
    set_number(
        animation,
        "beginTime",
        layers::local_time(layer, timing.asked) + timing.delay,
    );
    if timing.delay > 0.0 {
        hold(animation, "fillMode", string::make("backwards"));
    }
    set_number(animation, "repeatCount", timing.repeat_count);
    set_number(animation, "autoreverses", timing.autoreverses as u8 as f64);
    hold(
        animation,
        "timingFunction",
        make_curve(
            runtime::class_named("CAMediaTimingFunction"),
            timing.spring.map_or(timing.curve, |_| Curve::LINEAR),
        ),
    );
    if let Some(spring) = timing.spring {
        spring.set_on(animation);
    }
    let copy = add(layer, animation, key);
    if let Some(entry) = running().iter_mut().find(|entry| entry.animation == copy) {
        entry.begun_on_add = Some((timing.asked, std::thread::current().id()));
    }
    copy
}

/// Moves a view's layer through `values` of `key`, each at its part of the whole time (`times`, 0 to 1).
///
/// `mode` is a `CAAnimationCalculationMode`. Returns the animation started, as `animate_view_change` does.
pub fn animate_view_keys(layer: Id, key: &str, values: &[Value], times: &[f64], mode: &str, timing: ViewTiming) -> Id {
    let class = runtime::class_named("CAKeyframeAnimation");
    let animation = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let key = string::make(key);
    let list = |items: Vec<Id>| collections::array_from(&items);
    hold(animation, "keyPath", key);
    hold(
        animation,
        "values",
        list(values.iter().map(|&value| boxed_value(value)).collect()),
    );
    hold(
        animation,
        "keyTimes",
        list(times.iter().map(|&time| boxed_value(Value::Number(time))).collect()),
    );
    hold(animation, "calculationMode", string::hand_out(mode));
    set_number(animation, "duration", timing.duration);
    let begin = layers::local_time(layer, timing.asked) + timing.delay;
    set_number(animation, "beginTime", begin);
    if timing.delay > 0.0 {
        hold(animation, "fillMode", string::hand_out("backwards"));
    }
    set_number(animation, "repeatCount", timing.repeat_count);
    set_number(animation, "autoreverses", timing.autoreverses as u8 as f64);
    let functions = runtime::class_named("CAMediaTimingFunction");
    hold(animation, "timingFunction", make_curve(functions, timing.curve));
    let copy = add(layer, animation, key);
    if let Some(entry) = running().iter_mut().find(|entry| entry.animation == copy) {
        entry.begun_on_add = Some((timing.asked, std::thread::current().id()));
    }
    copy
}

/// Registers a callback fired on the main thread when the copied `animation` stops or is cancelled.
pub fn when_stopped(animation: Id, then: Box<dyn FnOnce(bool) + Send>) {
    WHEN_STOPPED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push((animation, then));
}

/// Ticks running animations (restricted to `only` when set so tests do not end other layers' work).
pub(crate) fn tick_at(only: Option<Id>, now: f64) {
    let mut started = Vec::new();
    let mut stopped = Vec::new();
    let mut next = f64::INFINITY;
    let mut changed = Vec::new();
    // IOS_DRAW_LOG=1: records each stopped animation's layer, key, and scheduled media-time end.
    let mut seam_ends = Vec::new();
    {
        let mut list = running();
        list.retain_mut(|entry| {
            if only.is_some_and(|layer| layer != entry.layer) {
                return true;
            }
            let timing = timing_of(entry.animation, DEFAULT_DURATION);
            let local = layers::local_time(entry.layer, now);
            let state = timing.state(local);
            if state.started && !entry.started {
                entry.started = true;
                changed.push(entry.layer);
                started.push((entry.animation, entry.tells));
            }
            if state.ended && !entry.stopped {
                entry.stopped = true;
                changed.push(entry.layer);
                let removed = number(entry.animation, "removedOnCompletion", 1.0) != 0.0;
                if drawing::draw_log() {
                    let end = layers::global_time(entry.layer, timing.end()).unwrap_or(f64::NAN);
                    seam_ends.push((
                        entry.animation,
                        entry.layer,
                        entry.key.clone().unwrap_or_else(|| "-".into()),
                        end,
                    ));
                }
                stopped.push((entry.animation, removed, entry.tells));
                if removed {
                    return false;
                }
            }
            let wake = if !entry.started {
                Some(timing.begin)
            } else if !entry.stopped {
                Some(timing.end())
            } else {
                None
            };
            if let Some(local_wake) = wake.filter(|value| value.is_finite()) {
                if let Some(at) = layers::global_time(entry.layer, local_wake) {
                    next = next.min(at);
                }
            }
            true
        });
    }
    for layer in changed {
        changes::changed(layer);
    }
    // Matches Apple's `run_animation_callbacks`: deliver all due starts before stops.
    for (animation, tells) in started {
        tell_started(animation, tells);
    }
    for (animation, removed, tells) in stopped {
        if let Some((_, layer, key, end)) = seam_ends.iter().find(|(item, ..)| *item == animation) {
            crate::log!(
                "seam: stop {layer:x} {key} end {end:.6} ran {:.6}",
                run_loop::media_time()
            );
        }
        tell_stopped(animation, true, tells);
        small_classes::animation_finished(animation);
        stopped_now(animation, true);
        if removed {
            let_go(animation);
        }
    }
    if next.is_finite() {
        wake_at(next);
    }
}

/// Commits implicit-begin animations added on the current thread to timestamp `now`.
pub(crate) fn commit_at(only: Option<Id>, now: f64) {
    let mut late = 0.0f64;
    let mut shifted = Vec::new();
    let mut begun = Vec::new();
    let current_thread = std::thread::current().id();
    for entry in running()
        .iter_mut()
        .filter(|entry| only.is_none_or(|layer| layer == entry.layer))
    {
        let Some((added, _)) = entry.begun_on_add.take_if(|(_, thread)| *thread == current_thread) else {
            continue;
        };
        let shift = layers::local_time(entry.layer, now) - layers::local_time(entry.layer, added);
        if shift > 0.0 {
            set_number(
                entry.animation,
                "beginTime",
                number(entry.animation, "beginTime", 0.0) + shift,
            );
            late = late.max(now - added);
            shifted.push(entry.layer);
        }
        entry.program = Arc::new(Program {
            committed: Some(layers::local_time(entry.layer, now)),
            ..program_of(entry.animation, DEFAULT_DURATION)
        });
        if drawing::draw_log() {
            let begin = layers::global_time(entry.layer, number(entry.animation, "beginTime", 0.0)).unwrap_or(f64::NAN);
            begun.push((entry.layer, entry.key.clone().unwrap_or_else(|| "-".into()), begin));
        }
    }
    for (layer, key, begin) in begun {
        crate::log!("seam: begin {layer:x} {key} at {begin:.6} committed {now:.6}");
        if key == "transform" {
            pictures::seam_layer_began(layer, now);
        }
    }
    for layer in shifted {
        changes::changed(layer);
    }
    if late > LATE_COMMIT_LOG_SECONDS {
        static LOGGED: AtomicUsize = AtomicUsize::new(0);
        if LOGGED.fetch_add(1, Ordering::Relaxed) < MAX_LATE_COMMIT_LOGS {
            crate::log!(
                "animations begin at the end of their turn, {:.0} ms after they were added",
                late * 1000.0
            );
        }
    }
}

/// Rearms the scheduled wake timer when the animation clock lead shifts (`run_loop::set_animation_lead`).
pub(crate) fn lead_changed() {
    rearm(&WAKE, run_loop::post_after);
}

pub(super) fn running() -> MutexGuard<'static, Vec<Running>> {
    RUNNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Removes matching animations and posts `animationDidStop:finished:(NO)` for any still active.
pub(super) fn remove_where(matches: impl Fn(&Running) -> bool) {
    let mut gone = Vec::new();
    running().retain(|entry| {
        if matches(entry) {
            gone.push((entry.layer, entry.animation, entry.stopped, entry.tells));
            false
        } else {
            true
        }
    });
    for &(layer, _, _, _) in &gone {
        changes::changed(layer);
    }
    for (_, animation, stopped, tells) in gone {
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            if !stopped {
                tell_stopped(animation, false, tells);
                small_classes::animation_finished(animation);
                stopped_now(animation, false);
            }
            let_go(animation);
        })));
    }
}

/// Takes all animations off these layers and tells at once, before anything is drawn, that they didn't finish.
pub fn call_off(layers: &[Id]) {
    let mut gone = Vec::new();
    running().retain(|entry| {
        let is_meant = layers.contains(&entry.layer);
        if is_meant {
            gone.push((entry.layer, entry.animation, entry.stopped, entry.tells));
        }
        !is_meant
    });
    for (layer, animation, stopped, tells) in gone {
        changes::changed(layer);
        if !stopped {
            tell_stopped(animation, false, tells);
            small_classes::animation_finished(animation);
            stopped_now(animation, false);
        }
        let_go(animation);
    }
}

/// Arms `wake` for animation timestamp `at` if sooner than the current wake, posting the real-time delay.
pub(super) fn arm(wake: &Mutex<f64>, at: f64, post: impl FnOnce(f64, Box<dyn FnOnce() + Send>)) {
    let mut set = wake.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if at < *set - WAKE_EPSILON_SECONDS {
        *set = at;
        drop(set);
        post(
            (at - run_loop::animation_time()).max(0.0),
            Box::new(|| {
                *WAKE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = f64::INFINITY;
                tick();
            }),
        );
    }
}

pub(super) fn rearm(wake: &Mutex<f64>, post: impl FnOnce(f64, Box<dyn FnOnce() + Send>)) {
    // Any earlier timer simply ticks once extra when it fires.
    let at = std::mem::replace(
        &mut *wake.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        f64::INFINITY,
    );
    if at.is_finite() {
        arm(wake, at, post);
    }
}

fn delegate_tells(animation: Id) -> (bool, bool) {
    let delegate = object(animation, "delegate");
    (
        delegate != 0 && runtime::responds(delegate, "animationDidStart:"),
        delegate != 0 && runtime::responds(delegate, "animationDidStop:finished:"),
    )
}

fn tell_started(animation: Id, tells: (bool, bool)) {
    let delegate = object(animation, "delegate");
    if delegate != 0 && tells.0 {
        runtime::send(delegate, "animationDidStart:", &[animation]);
    }
}

fn tell_stopped(animation: Id, finished: bool, tells: (bool, bool)) {
    let delegate = object(animation, "delegate");
    if delegate != 0 && tells.1 {
        runtime::send(delegate, "animationDidStop:finished:", &[animation, finished as usize]);
    }
}

/// Releases the strong delegate reference once a layer drops its animation copy.
fn let_go(animation: Id) {
    anim_set_delegate(animation, 0, 0);
}

fn wake_at(at: f64) {
    arm(&WAKE, at, run_loop::post_after);
}

fn stopped_now(animation: Id, finished: bool) {
    let due: Vec<_> = {
        let mut waiting = WHEN_STOPPED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (due, rest) = std::mem::take(&mut *waiting)
            .into_iter()
            .partition(|(item, _)| *item == animation);
        *waiting = rest;
        due
    };
    for (_, then) in due {
        then(finished);
    }
}
