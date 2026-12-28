//! Dispatch timer settings, `dispatch_suspend`/`resume`/`activate`, `dispatch_walltime`, and Mach semaphores.
//!
//! Used by `super::register`, and by `super::source_monitors` for the timer thread. Uses
//! `super::sources` for source state and delivery, `super::mach` for queues, channels and deadlines,
//! `super::near::Quiet` to hold signals back, `super::suspend` to sleep without a lock, and `crate::loader::symbols` for registration.
//!
//! Each timer source has a sleeper thread that counts late firings together; the sources module
//! hands them to the event handler without overlap.
//!
//! Main parts, in order: the timer thread, `dispatch_source_set_timer`, `dispatch_suspend` /
//! `dispatch_resume` / `dispatch_activate` / `dispatch_walltime`, Mach `semaphore_*` calls,
//! `register`, and unit tests.

use super::mach;
#[cfg(feature = "own_tests")]
use super::mach::BlockHeader;
use super::mach::MachTimespec;
use super::near::Quiet;
use super::sources::{self, Kind, Source, SourceState};
#[cfg(feature = "own_tests")]
use super::sources::{
    dispatch_source_cancel, dispatch_source_create, dispatch_source_get_data, dispatch_source_set_cancel_handler,
    dispatch_source_set_event_handler, dispatch_source_testcancel,
};
use super::suspend::{wait_while, wake_some};
#[cfg(feature = "own_tests")]
use crate::loader::symbols::leak;
use crate::loader::symbols::Registry;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const KERN_SUCCESS: i32 = 0;
const KERN_INVALID_ARGUMENT: i32 = 4;
const KERN_TERMINATED: i32 = 37;
const KERN_INVALID_VALUE: i32 = 18;
const KERN_OPERATION_TIMED_OUT: i32 = 49;
const NANOSECONDS_PER_SECOND: u32 = 1_000_000_000;
#[cfg(feature = "own_tests")]
const BLOCK_IS_GLOBAL: i32 = 1 << 28;

/// What the game passes as DISPATCH_SOURCE_TYPE_TIMER (&_dispatch_source_type_timer).
#[cfg(feature = "own_tests")]
fn timer_type() -> usize {
    sources::type_object(Kind::Timer)
}

/// What a timer source's thread does next.
enum Next {
    Stop,
    /// Sleep until the source changes.
    Change,
    /// Sleep until this monotonic time, or until the source changes.
    Time(u64),
}

/// Counts a timer source's firings until it is cancelled.
pub(super) fn timer_thread(source: &'static Source) {
    let mut state = source.state.lock().unwrap();
    loop {
        let now = mach::now_nanos();
        state = match advance(source, &mut state, now) {
            Next::Stop => return,
            Next::Change => source.wake.wait(state).unwrap(),
            Next::Time(at) => {
                let left = std::time::Duration::from_nanos(at - now);
                source.wake.wait_timeout(state, left).unwrap().0
            }
        };
    }
}

/// Counts the firings due at `now` and says what the timer thread waits for next.
///
/// Firings missed meanwhile are counted, and the next one is the first still ahead.
fn advance(source: &'static Source, state: &mut SourceState, now: u64) -> Next {
    loop {
        if state.cancelled {
            return Next::Stop;
        }
        let Some(at) = state.next.filter(|_| state.runnable()) else {
            return Next::Change;
        };
        if now < at {
            return Next::Time(at);
        }
        let fired = match state.interval {
            Some(every) => {
                let missed = (now - at) / every;
                state.next = Some(at + every * (missed + 1));
                missed + 1
            }
            None => {
                state.next = None;
                1
            }
        };
        sources::merge(source, state, fired);
        sources::schedule(source, state);
    }
}

/// interval ~0: fires once; 0 counts as 1 nanosecond (Apple's rule).
extern "C" fn dispatch_source_set_timer(object: usize, start: u64, interval: u64, _leeway: u64) {
    let Some(source) = sources::source_of(object).filter(|source| source.kind == Kind::Timer) else {
        crate::log!("dispatch_source_set_timer: not one of our timer sources");
        return;
    };
    let mut state = source.state.lock().unwrap();
    state.next = mach::deadline_nanos(start);
    state.interval = match interval {
        u64::MAX => None,
        0 => Some(1),
        every => Some(every.min(i64::MAX as u64)),
    };
    // A new timer setting drops firings not yet handled (libdispatch does the same).
    state.pending = None;
    sources::changed(source, &state);
}

extern "C" fn dispatch_suspend(object: usize) {
    if let Some(source) = sources::source_of(object) {
        sources::suspend(source);
    } else if !mach::suspend_channel(object) && !mach::suspend_game_queue(object) {
        crate::log!("dispatch_suspend: the main or a global queue (ignored, as on Apple)");
    }
}

extern "C" fn dispatch_resume(object: usize) {
    if let Some(source) = sources::source_of(object) {
        sources::resume(source);
    } else if !mach::resume_channel(object) && !mach::resume_game_queue(object) {
        crate::log!("dispatch_resume: nothing was suspended (ignored)");
    }
}

/// Starts a source or an initially inactive queue; anything already active is left alone.
extern "C" fn dispatch_activate(object: usize) {
    match sources::source_of(object) {
        Some(source) => sources::activate(source),
        None => mach::activate_queue(object),
    }
}

/// dispatch_walltime: a timespec (or now) plus nanoseconds, as a wall-clock time.
extern "C" fn dispatch_walltime(when: *const libc::timespec, delta: i64) -> u64 {
    let nanos = match unsafe { when.as_ref() } {
        Some(timespec) => timespec.tv_sec as u64 * 1_000_000_000 + timespec.tv_nsec as u64,
        None => mach::wall_nanos(),
    };
    mach::wall_time(nanos, delta)
}

// ----- Mach semaphores (semaphore_t is a port number) -----

/// Works without locks: a thread that `thread_suspend` stops while it waits, or just as it wakes, must
/// not keep the semaphore from the thread that stopped it (.NET's memory cleaner uses semaphores itself).
struct Semaphore {
    /// The count in the high half, how many threads wait in the low half.
    state: AtomicU64,
    ended: AtomicBool,
    /// Moves on with every signal; waiting threads sleep on it.
    turn: AtomicU32,
}

const ONE_COUNT: u64 = 1 << 32;

fn waiting_of(state: u64) -> u64 {
    state % ONE_COUNT
}

fn count_of(state: u64) -> u64 {
    state / ONE_COUNT
}

impl Semaphore {
    /// Changes the state after a signal and wakes `threads` of those that wait.
    fn signal(&self, change: impl Fn(u64) -> u64, threads: i32) {
        let _ = self
            .state
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |state| Some(change(state)));
        self.turn.fetch_add(1, Ordering::SeqCst);
        wake_some(&self.turn, threads);
    }

    /// Waits for a signal, until `deadline` if there is one.
    fn wait(&self, deadline: Option<Instant>) -> i32 {
        self.state.fetch_add(1, Ordering::SeqCst);
        loop {
            let turn = self.turn.load(Ordering::SeqCst);
            if self.ended.load(Ordering::SeqCst) {
                return self.leave(KERN_TERMINATED);
            }
            let take = |state| (count_of(state) > 0).then(|| state - ONE_COUNT - 1);
            if self
                .state
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, take)
                .is_ok()
            {
                return KERN_SUCCESS;
            }
            let left = deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()));
            if left.is_some_and(|left| left.is_zero()) {
                return self.leave(KERN_OPERATION_TIMED_OUT);
            }
            let left = left.map(|left| libc::timespec {
                tv_sec: left.as_secs() as _,
                tv_nsec: left.subsec_nanos() as _,
            });
            wait_while(&self.turn, turn, left.as_ref());
        }
    }

    fn leave(&self, answer: i32) -> i32 {
        self.state.fetch_sub(1, Ordering::SeqCst);
        answer
    }
}

static SEMAPHORES: Mutex<Option<(u32, HashMap<u32, Arc<Semaphore>>)>> = Mutex::new(None);

/// A thread stopped by `thread_suspend` must not hold the table: the stop's signal waits until it is free.
fn semaphore(port: u32) -> Option<Arc<Semaphore>> {
    let _quiet = Quiet::new();
    SEMAPHORES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|(_, table)| table.get(&port).cloned())
}

extern "C" fn semaphore_create(_task: u32, out: *mut u32, _policy: i32, value: i32) -> i32 {
    if out.is_null() || value < 0 {
        return KERN_INVALID_ARGUMENT;
    }
    let _quiet = Quiet::new();
    let mut table = SEMAPHORES.lock().unwrap();
    let (next, table) = table.get_or_insert_with(|| (0x1_0003, HashMap::new()));
    let port = *next;
    *next += 0x100;
    table.insert(
        port,
        Arc::new(Semaphore {
            state: AtomicU64::new(value as u64 * ONE_COUNT),
            ended: AtomicBool::new(false),
            turn: AtomicU32::new(0),
        }),
    );
    unsafe { *out = port };
    KERN_SUCCESS
}

/// Destroying wakes every waiter with KERN_TERMINATED, as on Apple.
extern "C" fn semaphore_destroy(_task: u32, port: u32) -> i32 {
    let _quiet = Quiet::new();
    let removed = SEMAPHORES
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|(_, table)| table.remove(&port));
    let Some(semaphore) = removed else {
        return KERN_INVALID_ARGUMENT;
    };
    semaphore.ended.store(true, Ordering::SeqCst);
    semaphore.signal(|state| state, i32::MAX);
    KERN_SUCCESS
}

extern "C" fn semaphore_signal(port: u32) -> i32 {
    let Some(semaphore) = semaphore(port) else {
        return KERN_INVALID_ARGUMENT;
    };
    semaphore.signal(|state| state + ONE_COUNT, 1);
    KERN_SUCCESS
}

/// Wakes every thread that waits now. The count stays as it is when none does.
extern "C" fn semaphore_signal_all(port: u32) -> i32 {
    let Some(semaphore) = semaphore(port) else {
        return KERN_INVALID_ARGUMENT;
    };
    let one_each = |state| count_of(state).max(waiting_of(state)) * ONE_COUNT + waiting_of(state);
    semaphore.signal(one_each, i32::MAX);
    KERN_SUCCESS
}

/// Waits at most `span` (measured from now).
extern "C" fn semaphore_timedwait(port: u32, span: MachTimespec) -> i32 {
    let Some(semaphore) = semaphore(port) else {
        return KERN_INVALID_ARGUMENT;
    };
    let Ok(nanoseconds) = u32::try_from(span.nanoseconds) else {
        return KERN_INVALID_VALUE;
    };
    if nanoseconds >= NANOSECONDS_PER_SECOND {
        return KERN_INVALID_VALUE;
    }
    semaphore.wait(Some(
        Instant::now() + Duration::new(u64::from(span.seconds), nanoseconds),
    ))
}

/// Signals one semaphore, then waits for another.
extern "C" fn semaphore_wait_signal(waited: u32, signalled: u32) -> i32 {
    match semaphore_signal(signalled) {
        KERN_SUCCESS => semaphore_wait(waited),
        error => error,
    }
}

extern "C" fn semaphore_timedwait_signal(waited: u32, signalled: u32, span: MachTimespec) -> i32 {
    match semaphore_signal(signalled) {
        KERN_SUCCESS => semaphore_timedwait(waited, span),
        error => error,
    }
}

extern "C" fn semaphore_wait(port: u32) -> i32 {
    match semaphore(port) {
        Some(semaphore) => semaphore.wait(None),
        None => KERN_INVALID_ARGUMENT,
    }
}

pub fn register(registry: &mut Registry) {
    sources::register(registry);
    registry.function("dispatch_source_set_timer", dispatch_source_set_timer as usize);
    registry.function("dispatch_suspend", dispatch_suspend as usize);
    registry.function("dispatch_resume", dispatch_resume as usize);
    registry.function("dispatch_activate", dispatch_activate as usize);
    registry.function("dispatch_walltime", dispatch_walltime as usize);
    registry.function("semaphore_create", semaphore_create as usize);
    registry.function("semaphore_destroy", semaphore_destroy as usize);
    registry.function("semaphore_signal", semaphore_signal as usize);
    registry.function("semaphore_signal_all", semaphore_signal_all as usize);
    registry.function("semaphore_wait", semaphore_wait as usize);
    registry.function("semaphore_timedwait", semaphore_timedwait as usize);
    registry.function("semaphore_wait_signal", semaphore_wait_signal as usize);
    registry.function("semaphore_timedwait_signal", semaphore_timedwait_signal as usize);
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;
    use crate::apple::shared::test_gate::Gate;
    use crate::apple_system::mach::test_blocks::running;
    use std::sync::atomic::AtomicUsize;

    /// The timer's interval in the test below.
    const EVERY: u64 = 5_000_000;
    /// Far enough ahead that the timer's own thread never gets there while the test runs.
    const FAR_AHEAD: u64 = 3600 * NANOSECONDS_PER_SECOND as u64;

    static FIRED: AtomicUsize = AtomicUsize::new(0);
    static INSIDE: AtomicUsize = AtomicUsize::new(0);
    static OVERLAPPED: AtomicUsize = AtomicUsize::new(0);
    static MOST_DATA: AtomicU64 = AtomicU64::new(0);
    static SOURCE: AtomicUsize = AtomicUsize::new(0);
    static CANCELS: AtomicUsize = AtomicUsize::new(0);
    static ENTERED: Gate = Gate::new();
    static FINISH: Gate = Gate::new();
    static RELEASE: Gate = Gate::new();

    extern "C" fn tick(_block: usize) {
        if INSIDE.fetch_add(1, Ordering::SeqCst) > 0 {
            OVERLAPPED.fetch_add(1, Ordering::SeqCst);
        }
        MOST_DATA.fetch_max(
            dispatch_source_get_data(SOURCE.load(Ordering::SeqCst)),
            Ordering::SeqCst,
        );
        FIRED.fetch_add(1, Ordering::SeqCst);
        ENTERED.open();
        FINISH.wait();
        INSIDE.fetch_sub(1, Ordering::SeqCst);
    }

    extern "C" fn hold_queue(_block: usize) {
        RELEASE.wait();
    }

    extern "C" fn cancelled(_block: usize) {
        CANCELS.fetch_add(1, Ordering::SeqCst);
    }

    fn global_block(invoke: usize) -> usize {
        leak(BlockHeader {
            isa: 0,
            flags: BLOCK_IS_GLOBAL,
            reserved: 0,
            invoke,
            descriptor: std::ptr::null(),
        })
    }

    /// Waits until everything sent to the serial queue so far has run.
    fn drain(queue: usize) {
        let ran: &'static Gate = Box::leak(Box::default());
        mach::dispatch_async(queue, running(move || ran.open()));
        ran.wait();
    }

    /// A 5 ms timer with a slow handler: it waits for resume; a handler already
    /// sent waits while the source is suspended; late firings merge (get_data
    /// counts them); it never overlaps itself; after cancel it stops and the
    /// cancel handler runs once.
    #[own_test]
    fn timer_sources_fire_after_resume_without_overlap() {
        let queue = mach::dispatch_queue_create(0, 0);
        let source = dispatch_source_create(timer_type(), 0, 0, queue);
        SOURCE.store(source, Ordering::SeqCst);
        dispatch_source_set_event_handler(source, global_block(tick as usize));
        dispatch_source_set_cancel_handler(source, global_block(cancelled as usize));
        let start = mach::now_nanos() + FAR_AHEAD;
        dispatch_source_set_timer(source, start, EVERY, 0);
        // As the timer's thread would, once `start` plus some intervals has come.
        let pass = |intervals: u64| {
            let timer = sources::source_of(source).unwrap();
            advance(timer, &mut timer.state.lock().unwrap(), start + intervals * EVERY);
        };
        pass(0);
        drain(queue);
        assert_eq!(FIRED.load(Ordering::SeqCst), 0, "fired before dispatch_resume");
        // The queue is busy, so the first handler waits in it; then the source is suspended.
        mach::dispatch_async(queue, global_block(hold_queue as usize));
        dispatch_resume(source);
        pass(0);
        dispatch_suspend(source);
        RELEASE.open();
        drain(queue);
        assert_eq!(
            FIRED.load(Ordering::SeqCst),
            0,
            "a handler sent before dispatch_suspend ran while suspended"
        );
        dispatch_resume(source);
        ENTERED.wait();
        // Three more intervals pass while the handler is still running.
        (1..=3).for_each(pass);
        FINISH.open();
        ENTERED.wait_for_opens(2);
        drain(queue);
        assert_eq!(FIRED.load(Ordering::SeqCst), 2, "the late firings came as one call");
        assert!(
            MOST_DATA.load(Ordering::SeqCst) > 1,
            "late firings weren't counted together"
        );
        assert_eq!(OVERLAPPED.load(Ordering::SeqCst), 0, "handler ran twice at once");
        dispatch_source_cancel(source);
        drain(queue);
        assert_eq!(dispatch_source_testcancel(source), 1);
        assert_eq!(CANCELS.load(Ordering::SeqCst), 1, "cancel handler didn't run once");
        pass(10);
        drain(queue);
        assert_eq!(FIRED.load(Ordering::SeqCst), 2, "fired after cancel");

        // The timer's own thread fires a time that has come.
        static OWN_THREAD_FIRED: Gate = Gate::new();
        let once = dispatch_source_create(timer_type(), 0, 0, queue);
        dispatch_source_set_event_handler(once, running(|| OWN_THREAD_FIRED.open()));
        dispatch_source_set_timer(once, 0, u64::MAX, 0);
        dispatch_resume(once);
        OWN_THREAD_FIRED.wait();
        dispatch_source_cancel(once);
    }

    /// Setting a new handler lets go of the old one (libdispatch releases it).
    #[own_test]
    fn replaced_handler_is_released() {
        use crate::apple_system::mach::test_blocks::{counting, Counts};
        let counts: &'static Counts = Box::leak(Box::default());
        let source = dispatch_source_create(timer_type(), 0, 0, mach::dispatch_queue_create(0, 0));
        dispatch_source_set_event_handler(source, counting(counts));
        dispatch_source_set_cancel_handler(source, counting(counts));
        dispatch_source_set_event_handler(source, global_block(tick as usize));
        dispatch_source_set_cancel_handler(source, 0);
        assert_eq!(counts.get(), (2, 2));
    }
}
