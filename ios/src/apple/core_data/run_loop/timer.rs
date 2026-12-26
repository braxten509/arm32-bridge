//! `NSTimer` and `CADisplayLink` scheduling, mode filtering, target retention, and vsync pacing.
//!
//! Used by `super::{loop_core, perform, register, loop_tests, timer_tests}`,
//! `crate::apple::shared::counted`, `crate::loader::report`, and `crate::apple::graphics::vsync`. Uses
//! `super::{clock, loop_core}`, `crate::apple::services::extras`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::apple::graphics::vsync`.
//!
//! Main parts, in order: timer constants and counters, `TimerState` and `Timer` types, public
//! inspection functions, `register`, internal timer-firing engine, and `NSTimer`/`CADisplayLink`
//! Objective-C method handlers.

use std::sync::atomic::{AtomicPtr, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::clock::now;
use super::loop_core::{all_loops, current_loop, is_main_thread, loop_of, Loop};
use super::{is_common_mode, mode_name, runtime_send_f64, COMMON_MODES, DEFAULT_MODE, INSTANCE_SIZE, STATE_OFFSET};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

/// Minimum interval Apple's `NSTimer` clamps `<= 0.0` seconds to (0.1 ms).
const MIN_TIMER_INTERVAL_SECONDS: f64 = 0.0001;
const DEFAULT_REFRESH_HZ: f64 = 60.0;

static TIMERS_FIRED: AtomicUsize = AtomicUsize::new(0);

/// Count of zero-delay timers and delayed performs scheduled on the main thread.
static AT_ONCE: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
thread_local! {
    /// The part of `AT_ONCE` asked for on this thread, which no other test can change.
    static AT_ONCE_HERE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

// ----- timers (NSTimer and CADisplayLink): { isa, *mut Timer } -----

/// `CAFrameRateRange`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FrameRates {
    minimum: f32,
    maximum: f32,
    preferred: f32,
}

/// Internal state shared by `NSTimer` and `CADisplayLink` instances.
pub struct TimerState {
    pub fire_at: f64,
    pub interval: f64,
    pub repeats: bool,
    pub target: Id,
    pub selector: Sel,
    pub user_info: Id,
    pub valid: bool,
    /// Run loop firing this timer once scheduled.
    pub owner: Option<&'static Loop>,
    pub paused: bool,
    /// `performSelector:withObject:afterDelay:` passes its argument instead of the timer object.
    pub pass_argument: bool,
    /// `CADisplayLink`: frame interval requested by the game.
    pub frames: isize,
    /// `CADisplayLink`: the least, most and best frames a second the game asked for (0: any).
    pub rates: FrameRates,
    /// Whether this timer is a `CADisplayLink` synchronized to the vsync grid.
    pub display_link: bool,
    display_timing: DisplayTiming,
    /// Run-loop modes in which this timer is allowed to fire.
    pub modes: Vec<String>,
    /// Whether target and user info are still retained (released once in [`let_go`]).
    pub holds: bool,
    /// Set while the callback is executing so nested run-loop turns do not re-enter it.
    pub firing: bool,
}

#[derive(Clone, Copy, Default)]
struct DisplayTiming {
    timestamp: f64,
    target: f64,
    duration: f64,
}

impl DisplayTiming {
    fn on_grid(origin: f64, step: f64, current: f64, interval: f64) -> Self {
        use crate::apple::graphics::vsync::{last_on_grid, next_on_grid};

        Self {
            timestamp: last_on_grid(origin, step, current),
            target: next_on_grid(origin, step, current + (interval - step).max(0.0)),
            duration: step,
        }
    }
}

/// Heap-allocated mutex wrapper stored inside an `NSTimer` or `CADisplayLink` object.
pub struct Timer(Mutex<TimerState>);

/// Counts valid scheduled timers and display links holding `object` as target or user info.
pub fn timers_holding(object: Id) -> usize {
    all_loops()
        .into_iter()
        .map(|run_loop| {
            let list = run_loop.timers.lock().unwrap().clone();
            list.into_iter()
                .filter(|&item| {
                    let state = timer(item);
                    state.valid && (state.target == object || state.user_info == object)
                })
                .count()
        })
        .sum()
}

/// Returns how many zero-delay timers or delayed performs have been requested on the main thread.
pub fn asked_at_once() -> u64 {
    AT_ONCE.load(Ordering::Relaxed)
}

/// Returns [`asked_at_once`]'s count of the requests made on this thread alone.
#[cfg(test)]
pub(super) fn asked_at_once_here() -> u64 {
    AT_ONCE_HERE.with(|count| count.get())
}

/// Returns the total number of timer callbacks fired so far (for diagnostics).
pub fn timers_fired() -> usize {
    TIMERS_FIRED.load(Ordering::Relaxed)
}

/// Returns the display refresh period in seconds (`IOS_REFRESH_HZ`, `IOS_SCREEN_HZ`, or 60 Hz).
pub(crate) fn refresh_seconds() -> f64 {
    static SECONDS: OnceLock<f64> = OnceLock::new();
    *SECONDS.get_or_init(|| {
        let hertz = refresh_hz(
            std::env::var("IOS_REFRESH_HZ").ok().as_deref(),
            std::env::var("IOS_SCREEN_HZ").ok().as_deref(),
        );
        crate::log!("graphics: display link at {hertz} Hz");
        1.0 / hertz
    })
}

/// Registers `NSTimer` and `CADisplayLink`.
pub(super) fn register() {
    let timer_class = define_class("NSTimer", "NSObject", INSTANCE_SIZE);
    class_methods(
        timer_class,
        &[
            (
                "scheduledTimerWithTimeInterval:target:selector:userInfo:repeats:",
                timer_scheduled as usize,
            ),
            (
                "timerWithTimeInterval:target:selector:userInfo:repeats:",
                timer_unscheduled as usize,
            ),
        ],
    );
    methods(
        timer_class,
        &[
            ("invalidate", timer_invalidate as usize),
            ("isValid", timer_is_valid as usize),
            ("userInfo", timer_user_info as usize),
            ("timeInterval", timer_interval as usize),
            ("fire", timer_fire as usize),
            (
                "initWithFireDate:interval:target:selector:userInfo:repeats:",
                timer_init_with_fire_date as usize,
            ),
            ("fireDate", timer_fire_date as usize),
            ("setFireDate:", timer_set_fire_date as usize),
        ],
    );
    super::timer_blocks::register(timer_class);

    let link = define_class("CADisplayLink", "NSObject", INSTANCE_SIZE);
    class_methods(
        link,
        &[("displayLinkWithTarget:selector:", display_link_with_target as usize)],
    );
    methods(
        link,
        &[
            ("addToRunLoop:forMode:", display_link_add_to_run_loop as usize),
            ("removeFromRunLoop:forMode:", display_link_remove as usize),
            ("invalidate", timer_invalidate as usize),
            ("setFrameInterval:", display_link_set_frame_interval as usize),
            ("frameInterval", display_link_frame_interval as usize),
            ("setPreferredFramesPerSecond:", display_link_set_preferred_fps as usize),
            ("preferredFramesPerSecond", display_link_preferred_fps as usize),
            ("setPreferredFrameRateRange:", display_link_set_rates as usize),
            ("preferredFrameRateRange", display_link_rates as usize),
            ("setPaused:", display_link_set_paused as usize),
            ("isPaused", display_link_paused as usize),
            ("timestamp", display_link_timestamp as usize),
            ("targetTimestamp", display_link_target_timestamp as usize),
            ("duration", display_link_duration as usize),
        ],
    );
}

pub(super) fn timer(object: Id) -> MutexGuard<'static, TimerState> {
    let slot = unsafe { &*((object + STATE_OFFSET) as *const AtomicPtr<Timer>) };
    let mut state = slot.load(Ordering::Acquire);
    if state.is_null() {
        // Placeholder timer made via plain `alloc`/`init` behaves like an invalidated timer.
        let blank = TimerState {
            fire_at: f64::INFINITY,
            interval: 0.0,
            repeats: false,
            target: 0,
            selector: 0,
            user_info: 0,
            valid: false,
            owner: None,
            paused: false,
            pass_argument: false,
            frames: 1,
            rates: FrameRates::default(),
            display_link: false,
            display_timing: DisplayTiming::default(),
            modes: Vec::new(),
            holds: false,
            firing: false,
        };
        let made = Box::into_raw(Box::new(Timer(Mutex::new(blank))));
        state = match slot.compare_exchange(std::ptr::null_mut(), made, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => made,
            Err(other) => {
                drop(unsafe { Box::from_raw(made) });
                other
            }
        };
    }
    unsafe { (*state).0.lock().unwrap() }
}

/// Invalidates `state` and hands back its retained `(target, user_info)` once for release.
pub(super) fn let_go(state: &mut TimerState) -> Option<(Id, Id)> {
    state.valid = false;
    std::mem::take(&mut state.holds).then_some((state.target, state.user_info))
}

/// Releases objects returned by [`let_go`] outside the timer lock.
pub(super) fn release_held(held: Option<(Id, Id)>) {
    for object in held.map(|(target, info)| [target, info]).into_iter().flatten() {
        if object != 0 {
            runtime::send(object, "release", &[]);
        }
    }
}

/// Invalidates every timer in `timers` and releases their retained targets (used on thread exit).
pub(super) fn invalidate_all(timers: Vec<Id>) {
    for object in timers {
        let held = let_go(&mut timer(object));
        release_held(held);
    }
}

pub(super) fn make_timer(class: Class, interval: f64, target: Id, selector: Sel, user_info: Id, repeats: bool) -> Id {
    let object = runtime::alloc_instance(class);
    hold(target, user_info);
    if interval <= 0.0 && is_main_thread() {
        AT_ONCE.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        AT_ONCE_HERE.with(|count| count.set(count.get() + 1));
    }
    let interval = if interval <= 0.0 {
        MIN_TIMER_INTERVAL_SECONDS
    } else {
        interval
    };
    let state = TimerState {
        fire_at: now() + interval,
        interval,
        repeats,
        target,
        selector,
        user_info,
        valid: true,
        owner: None,
        paused: false,
        pass_argument: false,
        frames: 1,
        rates: FrameRates::default(),
        display_link: false,
        display_timing: DisplayTiming::default(),
        modes: Vec::new(),
        holds: true,
        firing: false,
    };
    unsafe { *((object + STATE_OFFSET) as *mut *const Timer) = Box::into_raw(Box::new(Timer(Mutex::new(state)))) };
    object
}

/// Schedules `object` onto `run_loop` in `mode` (a timer belongs to at most one run loop).
pub(super) fn schedule(object: Id, run_loop: &'static Loop, mode: &str) {
    {
        let mut state = timer(object);
        if !state.valid || state.owner.is_some_and(|owner| !std::ptr::eq(owner, run_loop)) {
            return;
        }
        if !state.modes.iter().any(|existing| existing == mode) {
            state.modes.push(mode.to_string());
        }
        if state.owner.is_some() {
            drop(state);
            run_loop.notify();
            return;
        }
        state.owner = Some(run_loop);
    }
    run_loop.timers.lock().unwrap().push(object);
    run_loop.notify();
}

/// Fires due timers on `run_loop` for `mode` in fire-date order; returns count and next deadline.
pub(super) fn fire_due_timers(run_loop: &'static Loop, mode: &str) -> (usize, Option<f64>) {
    let due: Vec<Id> = {
        let mut list = run_loop.timers.lock().unwrap();
        list.retain(|&item| timer(item).valid);
        let current = now();
        let mut due: Vec<(f64, Id)> = list
            .iter()
            .filter_map(|&item| {
                let state = timer(item);
                (!state.paused && !state.firing && state.fire_at <= current && timer_runs_in(&state.modes, mode))
                    .then_some((state.fire_at, item))
            })
            .collect();
        due.sort_by(|first, second| first.0.total_cmp(&second.0));
        due.into_iter().map(|(_, item)| item).collect()
    };
    let mut fired = 0;
    for object in due {
        // Re-check validity because an earlier timer callback may have stopped or paused this one.
        let (target, selector, argument, last, was_due) = {
            let mut state = timer(object);
            let current = now();
            if !state.valid || state.paused || state.firing || state.fire_at > current {
                continue;
            }
            let was_due = state.fire_at;
            if state.repeats {
                state.firing = true;
                if state.display_link {
                    let (origin, step) = crate::apple::graphics::vsync::grid();
                    state.display_timing = DisplayTiming::on_grid(origin, step, current, state.interval);
                    state.fire_at = state.display_timing.target;
                }
            } else {
                state.valid = false;
            }
            let argument = if state.pass_argument { state.user_info } else { object };
            (state.target, state.selector, argument, !state.repeats, was_due)
        };
        fired += 1;
        TIMERS_FIRED.fetch_add(1, Ordering::Relaxed);
        let name = lock().sel_name(selector);
        // Retain target and argument across the callout so self-invalidation cannot free them early.
        hold(target, argument);
        runtime::send(target, &name, &[argument]);
        {
            let mut state = timer(object);
            if state.firing {
                state.firing = false;
                if !state.display_link && state.fire_at <= was_due {
                    let current = now();
                    state.fire_at = if current < was_due {
                        was_due
                    } else {
                        crate::apple::graphics::vsync::next_on_grid(was_due, state.interval, current)
                    };
                }
            }
        }
        release_held(Some((target, argument)));
        if last {
            let held = let_go(&mut timer(object));
            release_held(held);
        }
    }
    let list = run_loop.timers.lock().unwrap();
    let next = list
        .iter()
        .filter_map(|&item| {
            let state = timer(item);
            (state.valid && !state.paused && !state.firing && timer_runs_in(&state.modes, mode))
                .then_some(state.fire_at)
        })
        .reduce(f64::min);
    (fired, next)
}

/// Resolves the display link rate from test override, screen refresh rate, or 60 Hz default.
pub(super) fn refresh_hz(test_switch: Option<&str>, screen: Option<&str>) -> f64 {
    let valid = |text: Option<&str>| {
        text.and_then(|value| value.trim().parse::<f64>().ok())
            .filter(|&hertz| hertz >= 1.0)
    };
    valid(test_switch).or(valid(screen)).unwrap_or(DEFAULT_REFRESH_HZ)
}

/// Computes display link interval, unlocking frame rates unless `IOS_FRAME_INTERVAL=1` is set.
pub(super) fn link_interval(refresh: f64, frames: isize, keep_game_choice: bool) -> f64 {
    if keep_game_choice {
        refresh * frames.max(1) as f64
    } else {
        refresh
    }
}

pub(super) extern "C" fn timer_scheduled(
    class: Class,
    _: Sel,
    interval: f64,
    target: Id,
    selector: Sel,
    info: Id,
    repeats: u8,
) -> Id {
    let object = make_timer(class, interval, target, selector, info, repeats != 0);
    schedule(object, current_loop(), DEFAULT_MODE);
    object
}

pub(super) extern "C" fn timer_unscheduled(
    class: Class,
    _: Sel,
    interval: f64,
    target: Id,
    selector: Sel,
    info: Id,
    repeats: u8,
) -> Id {
    make_timer(class, interval, target, selector, info, repeats != 0)
}

pub(super) extern "C" fn display_link_with_target(class: Class, _: Sel, target: Id, selector: Sel) -> Id {
    let link = make_timer(class, refresh_seconds(), target, selector, 0, true);
    let mut state = timer(link);
    state.display_link = true;
    let (origin, step) = crate::apple::graphics::vsync::grid();
    state.fire_at = crate::apple::graphics::vsync::next_on_grid(origin, step, now());
    drop(state);
    link
}

pub(super) extern "C" fn display_link_add_to_run_loop(this: Id, _: Sel, run_loop: Id, mode: Id) {
    schedule(this, loop_of(run_loop), &mode_name(mode));
}

/// Removes a display link from `mode` on `run_loop` without invalidating it.
pub(super) extern "C" fn display_link_remove(this: Id, _: Sel, run_loop: Id, mode: Id) {
    let mode = mode_name(mode);
    let from = loop_of(run_loop);
    let owner = {
        let mut state = timer(this);
        if !state.owner.is_some_and(|owner| std::ptr::eq(owner, from)) {
            return;
        }
        state.modes.retain(|existing| *existing != mode);
        if state.modes.is_empty() {
            state.owner.take()
        } else {
            None
        }
    };
    if let Some(run_loop) = owner {
        run_loop.timers.lock().unwrap().retain(|&item| item != this);
    }
}

fn timer_runs_in(modes: &[String], mode: &str) -> bool {
    modes
        .iter()
        .any(|candidate| candidate == mode || (candidate == COMMON_MODES && is_common_mode(mode)))
}

fn hold(target: Id, user_info: Id) {
    for object in [target, user_info] {
        if object != 0 {
            runtime::send(object, "retain", &[]);
        }
    }
}

fn keep_frame_interval() -> bool {
    static KEEP: OnceLock<bool> = OnceLock::new();
    *KEEP.get_or_init(|| std::env::var("IOS_FRAME_INTERVAL").is_ok_and(|value| value == "1"))
}

/// Initializes an allocated `NSTimer` with an explicit first fire date (not scheduled yet).
pub(super) extern "C" fn timer_init_with_fire_date(
    this: Id,
    _: Sel,
    date: Id,
    interval: f64,
    target: Id,
    selector: Sel,
    info: Id,
    repeats: u8,
) -> Id {
    hold(target, info);
    let wait = if date == 0 {
        0.0
    } else {
        runtime_send_f64(date, "timeIntervalSinceNow")
    };
    let state = TimerState {
        fire_at: now() + wait.max(0.0),
        interval: if interval <= 0.0 {
            MIN_TIMER_INTERVAL_SECONDS
        } else {
            interval
        },
        repeats: repeats != 0,
        target,
        selector,
        user_info: info,
        valid: true,
        owner: None,
        paused: false,
        pass_argument: false,
        frames: 1,
        rates: FrameRates::default(),
        display_link: false,
        display_timing: DisplayTiming::default(),
        modes: Vec::new(),
        holds: true,
        firing: false,
    };
    let made = Box::into_raw(Box::new(Timer(Mutex::new(state))));
    let slot = unsafe { &*((this + STATE_OFFSET) as *const AtomicPtr<Timer>) };
    let old = slot.swap(made, Ordering::AcqRel);
    if !old.is_null() {
        let old = unsafe { Box::from_raw(old) };
        let held = {
            let mut state = old.0.lock().unwrap();
            let_go(&mut state)
        };
        release_held(held);
    }
    this
}

extern "C" fn timer_fire_date(this: Id, _: Sel) -> Id {
    let at = timer(this).fire_at;
    extras::date(extras::now_since_2001() + (at - now()))
}

/// Updates the timer's next fire date and wakes its owning run loop if scheduled.
extern "C" fn timer_set_fire_date(this: Id, _: Sel, date: Id) {
    let wait = if date == 0 {
        0.0
    } else {
        runtime_send_f64(date, "timeIntervalSinceNow")
    };
    let owner = {
        let mut state = timer(this);
        state.fire_at = now() + wait.max(0.0);
        state.owner
    };
    if let Some(run_loop) = owner {
        run_loop.notify();
    }
}

extern "C" fn timer_invalidate(this: Id, _: Sel) {
    let held = let_go(&mut timer(this));
    release_held(held);
}

extern "C" fn timer_is_valid(this: Id, _: Sel) -> bool {
    timer(this).valid
}

extern "C" fn timer_user_info(this: Id, _: Sel) -> Id {
    timer(this).user_info
}

extern "C" fn timer_interval(this: Id, _: Sel) -> f64 {
    timer(this).interval
}

extern "C" fn timer_fire(this: Id, _: Sel) {
    let (target, selector, last) = {
        let mut state = timer(this);
        if !state.valid {
            return;
        }
        if !state.repeats {
            state.valid = false;
        }
        (state.target, state.selector, !state.repeats)
    };
    let name = lock().sel_name(selector);
    hold(target, this);
    runtime::send(target, &name, &[this]);
    release_held(Some((target, this)));
    if last {
        let held = let_go(&mut timer(this));
        release_held(held);
    }
}

extern "C" fn display_link_set_frame_interval(this: Id, _: Sel, frames: isize) {
    let mut state = timer(this);
    state.frames = frames.max(1);
    state.interval = link_interval(refresh_seconds(), frames, keep_frame_interval());
}

extern "C" fn display_link_frame_interval(this: Id, _: Sel) -> isize {
    timer(this).frames
}

extern "C" fn display_link_set_preferred_fps(this: Id, _: Sel, frames_per_second: isize) {
    timer(this).rates.preferred = frames_per_second as f32;
    if frames_per_second > 0 && keep_frame_interval() {
        timer(this).interval = (1.0 / frames_per_second as f64).max(refresh_seconds());
    }
}

extern "C" fn display_link_preferred_fps(this: Id, _: Sel) -> isize {
    timer(this).rates.preferred as isize
}

extern "C" fn display_link_set_rates(this: Id, selector: Sel, rates: FrameRates) {
    let wanted = if rates.preferred > 0.0 {
        rates.preferred
    } else {
        rates.maximum
    };
    display_link_set_preferred_fps(this, selector, wanted as isize);
    timer(this).rates = rates;
}

extern "C" fn display_link_rates(this: Id, _: Sel) -> FrameRates {
    timer(this).rates
}

extern "C" fn display_link_set_paused(this: Id, _: Sel, paused: u8) {
    timer(this).paused = paused != 0;
}

extern "C" fn display_link_paused(this: Id, _: Sel) -> bool {
    timer(this).paused
}

/// Timestamp of the refresh that delivered the latest callback.
extern "C" fn display_link_timestamp(this: Id, _: Sel) -> f64 {
    timer(this).display_timing.timestamp
}

/// The next refresh this link is scheduled to use.
extern "C" fn display_link_target_timestamp(this: Id, _: Sel) -> f64 {
    timer(this).display_timing.target
}

extern "C" fn display_link_duration(this: Id, _: Sel) -> f64 {
    timer(this).display_timing.duration
}
