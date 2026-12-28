//! `NSTimer` scheduling and the timer engine `CADisplayLink` shares: modes, holds and firing.
//!
//! Used by `super::{display_link, loop_core, perform, register, loop_tests, timer_tests}`,
//! `crate::apple::shared::counted`, and `crate::loader::report`.
//!
//! Uses `super::{clock, display_link, loop_core}`, `crate::apple::services::extras`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and
//! `crate::apple::graphics::vsync`.
//!
//! A timer or link is freed once nothing holds or names it; each run-loop mode holds it once.
//!
//! Main parts, in order: timer constants and counters, `TimerState` and `Timer` types, public
//! inspection functions, `register`, internal timer-firing engine, and `NSTimer`'s Objective-C
//! method handlers.

use std::sync::atomic::{AtomicPtr, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::clock::now;
#[cfg(feature = "own_tests")]
pub(super) use super::display_link::{
    display_link_add_to_run_loop, display_link_remove, display_link_with_target, link_interval, refresh_hz,
};
pub(super) use super::display_link::{DisplayTiming, FrameRates};
use super::loop_core::{all_loops, current_loop, is_main_thread, Loop};
use super::timer_bridge::{invalidate_timer, release_cf_if_invalid, CfTimer};
use super::{runtime_send_f64, COMMON_MODES, DEFAULT_MODE, INSTANCE_SIZE, STATE_OFFSET};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// Minimum interval Apple's `NSTimer` clamps `<= 0.0` seconds to (0.1 ms).
const MIN_TIMER_INTERVAL_SECONDS: f64 = 0.0001;

static TIMERS_FIRED: AtomicUsize = AtomicUsize::new(0);

/// Count of zero-delay timers and delayed performs scheduled on the main thread.
static AT_ONCE: AtomicU64 = AtomicU64::new(0);
#[cfg(feature = "own_tests")]
thread_local! {
    /// The part of `AT_ONCE` asked for on this thread, which no other test can change.
    static AT_ONCE_HERE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

// ----- timers (NSTimer and CADisplayLink): { isa, *mut Timer } -----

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
    pub(super) display_timing: DisplayTiming,
    /// Run-loop modes in which this timer is allowed to fire.
    pub modes: Vec<String>,
    /// Whether target and user info are still retained (released once in [`let_go`]).
    pub holds: bool,
    /// Set while the callback is executing so nested run-loop turns do not re-enter it.
    pub firing: bool,
    /// Scheduling tolerance shared between `NSTimer` and `CFRunLoopTimer`.
    pub tolerance: f64,
    /// CoreFoundation callout/block/context when created as a `CFRunLoopTimer`.
    pub cf: Option<CfTimer>,
}

/// Heap-allocated mutex wrapper stored inside an `NSTimer` or `CADisplayLink` object.
pub struct Timer(pub(super) Mutex<TimerState>);

/// Counts valid scheduled timers and display links holding `object` as target or user info.
pub fn timers_holding(object: Id) -> usize {
    all_loops()
        .into_iter()
        .map(|run_loop| {
            // The list stays locked: a timer leaves it before its holds are let go.
            let list = run_loop.timers.lock().unwrap();
            list.iter()
                .filter(|&&item| {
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
#[cfg(feature = "own_tests")]
pub(super) fn asked_at_once_here() -> u64 {
    AT_ONCE_HERE.with(|count| count.get())
}

/// Returns the total number of timer callbacks fired so far (for diagnostics).
pub fn timers_fired() -> usize {
    TIMERS_FIRED.load(Ordering::Relaxed)
}

/// Registers `NSTimer` and, through `display_link`, `CADisplayLink`.
pub(super) fn register() {
    let timer_class = define_class("NSTimer", "NSObject", INSTANCE_SIZE);
    sweeper::sweep_class(timer_class, free_state);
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

    super::display_link::register();
}

/// Takes the state out of a timer that is being freed.
pub(super) fn take_state(object: Id) -> Option<Box<Timer>> {
    // SAFETY: the word is the timer's own, and nobody holds or names the object any more.
    let slot = unsafe { &*((object + STATE_OFFSET) as *const AtomicPtr<Timer>) };
    let pointer = slot.swap(std::ptr::null_mut(), Ordering::AcqRel);
    // SAFETY: made by `Box::into_raw` and taken out of the object above.
    (!pointer.is_null()).then(|| unsafe { Box::from_raw(pointer) })
}

pub(super) fn free_state(object: Id) {
    drop(take_state(object));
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
            tolerance: 0.0,
            cf: None,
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

/// Reports whether `run_loop` has at least one valid timer scheduled in `mode`.
pub(super) fn has_timer_in_mode(run_loop: &Loop, mode: &str) -> bool {
    let timers = run_loop.timers.lock().unwrap();
    timers.iter().any(|&object| {
        let state = timer(object);
        state.valid && timer_runs_in_loop(run_loop, &state.modes, mode)
    })
}

/// Invalidates every timer in `timers` and releases their retained targets (used on thread exit).
pub(super) fn invalidate_all(timers: Vec<Id>) {
    for object in timers {
        invalidate_timer(object);
    }
}

pub(super) fn make_timer(class: Class, interval: f64, target: Id, selector: Sel, user_info: Id, repeats: bool) -> Id {
    let object = runtime::alloc_instance(class);
    hold(target, user_info);
    if interval <= 0.0 && is_main_thread() {
        AT_ONCE.fetch_add(1, Ordering::Relaxed);
        #[cfg(feature = "own_tests")]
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
        tolerance: 0.0,
        cf: None,
    };
    unsafe { *((object + STATE_OFFSET) as *mut *const Timer) = Box::into_raw(Box::new(Timer(Mutex::new(state)))) };
    object
}

/// Runs `change` with the timer's run-loop list and state both locked, so that membership and
/// ownership change together. The list's lock always comes before the state's.
pub(super) fn with_membership<R>(object: Id, change: impl FnOnce(Option<&mut Vec<Id>>, &mut TimerState) -> R) -> R {
    let address = |owner: Option<&'static Loop>| owner.map(|run_loop| run_loop as *const Loop);
    loop {
        let owner = timer(object).owner;
        let mut list = owner.map(|run_loop| run_loop.timers.lock().unwrap());
        let mut state = timer(object);
        // Another thread may have moved it in between: then lock again.
        if address(state.owner) == address(owner) {
            return change(list.as_deref_mut(), &mut state);
        }
    }
}

/// Schedules `object` onto `run_loop` in `mode` (a timer belongs to at most one run loop).
pub(super) fn schedule(object: Id, run_loop: &'static Loop, mode: &str) {
    // Held before the mode is noted, and outside the locks: the app may count its timers itself.
    counted::retain(object);
    let added = {
        let mut list = run_loop.timers.lock().unwrap();
        let mut state = timer(object);
        let accepted = state.valid
            && state.owner.is_none_or(|owner| std::ptr::eq(owner, run_loop))
            && !state.modes.iter().any(|existing| existing == mode);
        if accepted {
            state.modes.push(mode.to_string());
            if state.owner.is_none() {
                state.owner = Some(run_loop);
                list.push(object);
            }
        }
        accepted
    };
    if added {
        run_loop.notify();
    } else {
        counted::release(object);
    }
}

enum FireAction {
    Objc {
        target: Id,
        selector: Sel,
        argument: Id,
        user_info: Id,
    },
    CfCallout {
        callout: extern "C" fn(Id, usize),
        info: usize,
    },
    CfBlock {
        block: usize,
    },
    None,
}

fn invoke_action(object: Id, action: FireAction) {
    counted::retain(object);
    match action {
        FireAction::Objc {
            target,
            selector,
            argument,
            user_info,
        } => {
            let name = lock().sel_name(selector);
            runtime::send(target, &name, &[argument]);
            release_held(Some((target, user_info)));
        }
        FireAction::CfCallout { callout, info } => callout(object, info),
        FireAction::CfBlock { block } => {
            let copied = block_copy(block as *mut BlockHeader) as usize;
            let header = copied as *const BlockHeader;
            let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
            invoke(copied, object);
            block_release(copied as *mut BlockHeader);
        }
        FireAction::None => {}
    }
    counted::release(object);
}

fn action_of(object: Id, state: &TimerState) -> FireAction {
    if let Some(cf) = state.cf {
        if let Some(callout) = cf.callout {
            FireAction::CfCallout { callout, info: cf.info }
        } else if cf.block != 0 {
            FireAction::CfBlock { block: cf.block }
        } else {
            FireAction::None
        }
    } else {
        // Held while the state is still locked: an invalidation lets go of the timer's own hold
        // at any moment. `invoke_action` gives this one up when the call is over.
        hold(state.target, state.user_info);
        FireAction::Objc {
            target: state.target,
            selector: state.selector,
            argument: if state.pass_argument { state.user_info } else { object },
            user_info: state.user_info,
        }
    }
}

/// Fires `object` if it is still due: an earlier callback may have stopped or paused it, or taken
/// it out of the mode.
fn fire_one(run_loop: &'static Loop, mode: &str, object: Id) -> bool {
    let (action, last, was_due) = {
        let mut state = timer(object);
        let current = now();
        let here = state.owner.is_some_and(|owner| std::ptr::eq(owner, run_loop))
            && timer_runs_in_loop(run_loop, &state.modes, mode);
        if !here || !state.valid || state.paused || state.firing || state.fire_at > current {
            return false;
        }
        let was_due = state.fire_at;
        state.firing = true;
        if state.repeats {
            if state.display_link {
                let (origin, step) = crate::apple::graphics::vsync::grid();
                state.display_timing = DisplayTiming::on_grid(origin, step, current, state.interval);
                state.fire_at = state.display_timing.target;
            }
        } else {
            state.valid = false;
        }
        (action_of(object, &state), !state.repeats, was_due)
    };
    TIMERS_FIRED.fetch_add(1, Ordering::Relaxed);
    invoke_action(object, action);
    {
        let mut state = timer(object);
        state.firing = false;
        if state.valid && state.repeats && !state.display_link && state.fire_at <= was_due {
            let current = now();
            state.fire_at = if current < was_due {
                was_due
            } else {
                crate::apple::graphics::vsync::next_on_grid(was_due, state.interval, current)
            };
        }
    }
    if last {
        invalidate_timer(object);
    } else {
        release_cf_if_invalid(object);
    }
    true
}

/// Fires due timers on `run_loop` for `mode` in fire-date order; returns how many fired.
pub(super) fn fire_due_timers(run_loop: &'static Loop, mode: &str) -> usize {
    let due: Vec<Id> = {
        let mut list = run_loop.timers.lock().unwrap();
        list.retain(|&item| timer(item).valid);
        let current = now();
        let mut due: Vec<(f64, isize, Id)> = list
            .iter()
            .filter_map(|&item| {
                let state = timer(item);
                (!state.paused
                    && !state.firing
                    && state.fire_at <= current
                    && timer_runs_in_loop(run_loop, &state.modes, mode))
                .then_some((state.fire_at, state.cf.map_or(0, |cf| cf.order), item))
            })
            .collect();
        due.sort_by(|first, second| first.0.total_cmp(&second.0).then_with(|| first.1.cmp(&second.1)));
        // Held until their turn is over: an earlier callback may invalidate and release a later one.
        // `NSObject`'s own count, so that no code of the app runs while the list is locked.
        due.into_iter().map(|(_, _, item)| counted::root_retain(item)).collect()
    };
    let mut fired = 0;
    for object in due {
        fired += usize::from(fire_one(run_loop, mode, object));
        counted::root_release(object);
    }
    fired
}

/// When the next timer of `run_loop` that may fire in `mode` is due.
pub(super) fn next_fire(run_loop: &'static Loop, mode: &str) -> Option<f64> {
    let list = run_loop.timers.lock().unwrap();
    list.iter()
        .filter_map(|&item| {
            let state = timer(item);
            (state.valid && !state.paused && !state.firing && timer_runs_in_loop(run_loop, &state.modes, mode))
                .then_some(state.fire_at)
        })
        .reduce(f64::min)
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
    counted::autorelease(object)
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
    counted::autorelease(make_timer(class, interval, target, selector, info, repeats != 0))
}

pub(super) fn timer_runs_in_loop(run_loop: &Loop, modes: &[String], mode: &str) -> bool {
    modes
        .iter()
        .any(|candidate| candidate == mode || (candidate == COMMON_MODES && run_loop.has_common_mode(mode)))
}

fn hold(target: Id, user_info: Id) {
    for object in [target, user_info] {
        if object != 0 {
            runtime::send(object, "retain", &[]);
        }
    }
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
        tolerance: 0.0,
        cf: None,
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

pub(super) extern "C" fn timer_invalidate(this: Id, _: Sel) {
    invalidate_timer(this);
}

extern "C" fn timer_is_valid(this: Id, _: Sel) -> bool {
    timer(this).valid
}

/// Invalidating lets go of the user info, so nothing is left to answer afterwards (Apple's
/// crashes there); during the timer's own callback it is still held, and answered.
extern "C" fn timer_user_info(this: Id, _: Sel) -> Id {
    let state = timer(this);
    if state.holds || state.firing {
        state.user_info
    } else {
        0
    }
}

extern "C" fn timer_interval(this: Id, _: Sel) -> f64 {
    let state = timer(this);
    if state.repeats {
        state.interval
    } else {
        0.0
    }
}

extern "C" fn timer_fire(this: Id, _: Sel) {
    let (action, last) = {
        let mut state = timer(this);
        if !state.valid {
            return;
        }
        state.firing = true;
        if !state.repeats {
            state.valid = false;
        }
        (action_of(this, &state), !state.repeats)
    };
    invoke_action(this, action);
    timer(this).firing = false;
    if last {
        invalidate_timer(this);
    } else {
        release_cf_if_invalid(this);
    }
}
