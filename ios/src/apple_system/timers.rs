//! Dispatch timer settings, `dispatch_suspend`/`resume`/`activate`, `dispatch_walltime`, and Mach semaphores.
//!
//! Used by `super::register`, and by `super::source_monitors` for the timer thread. Uses
//! `super::sources` for source state and delivery, `super::mach` for queues, channels and deadlines,
//! and `crate::loader::symbols` for registration.
//!
//! Each timer source has a sleeper thread that counts late firings together; the sources module
//! hands them to the event handler without overlap.
//!
//! Main parts, in order: the timer thread, `dispatch_source_set_timer`, `dispatch_suspend` /
//! `dispatch_resume` / `dispatch_activate` / `dispatch_walltime`, Mach `semaphore_*` calls,
//! `register`, and unit tests.

use super::mach;
#[cfg(test)]
use super::mach::BlockHeader;
use super::mach::MachTimespec;
use super::sources::{self, Kind, Source};
#[cfg(test)]
use super::sources::{
    dispatch_source_cancel, dispatch_source_create, dispatch_source_get_data, dispatch_source_set_cancel_handler,
    dispatch_source_set_event_handler, dispatch_source_testcancel,
};
#[cfg(test)]
use crate::loader::symbols::leak;
use crate::loader::symbols::Registry;
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const KERN_SUCCESS: i32 = 0;
const KERN_INVALID_ARGUMENT: i32 = 4;
const KERN_TERMINATED: i32 = 37;
const KERN_INVALID_VALUE: i32 = 18;
const KERN_OPERATION_TIMED_OUT: i32 = 49;
const NANOSECONDS_PER_SECOND: u32 = 1_000_000_000;
#[cfg(test)]
const BLOCK_IS_GLOBAL: i32 = 1 << 28;

/// What the game passes as DISPATCH_SOURCE_TYPE_TIMER (&_dispatch_source_type_timer).
#[cfg(test)]
fn timer_type() -> usize {
    sources::type_object(Kind::Timer)
}

/// Counts a timer source's firings until it is cancelled.
pub(super) fn timer_thread(source: &'static Source) {
    let mut state = source.state.lock().unwrap();
    loop {
        if state.cancelled {
            return;
        }
        let Some(at) = state.next.filter(|_| state.runnable()) else {
            state = source.wake.wait(state).unwrap();
            continue;
        };
        let now = mach::now_nanos();
        if now < at {
            state = source
                .wake
                .wait_timeout(state, std::time::Duration::from_nanos(at - now))
                .unwrap()
                .0;
            continue;
        }
        // Firings missed meanwhile are counted, and the next one is the first still ahead.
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
        sources::merge(source, &mut state, fired);
        sources::schedule(source, &mut state);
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

struct Semaphore {
    count: Mutex<(i64, bool)>,
    /// How many threads wait; changed only while `count` is locked.
    waiting: AtomicI64,
    wake: Condvar,
}

static SEMAPHORES: Mutex<Option<(u32, HashMap<u32, Arc<Semaphore>>)>> = Mutex::new(None);

fn semaphore(port: u32) -> Option<Arc<Semaphore>> {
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
    let mut table = SEMAPHORES.lock().unwrap();
    let (next, table) = table.get_or_insert_with(|| (0x1_0003, HashMap::new()));
    let port = *next;
    *next += 0x100;
    table.insert(
        port,
        Arc::new(Semaphore {
            count: Mutex::new((i64::from(value), false)),
            waiting: AtomicI64::new(0),
            wake: Condvar::new(),
        }),
    );
    unsafe { *out = port };
    KERN_SUCCESS
}

/// Destroying wakes every waiter with KERN_TERMINATED, as on Apple.
extern "C" fn semaphore_destroy(_task: u32, port: u32) -> i32 {
    let removed = SEMAPHORES
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|(_, table)| table.remove(&port));
    let Some(semaphore) = removed else {
        return KERN_INVALID_ARGUMENT;
    };
    semaphore.count.lock().unwrap().1 = true;
    semaphore.wake.notify_all();
    KERN_SUCCESS
}

extern "C" fn semaphore_signal(port: u32) -> i32 {
    let Some(semaphore) = semaphore(port) else {
        return KERN_INVALID_ARGUMENT;
    };
    semaphore.count.lock().unwrap().0 += 1;
    semaphore.wake.notify_one();
    KERN_SUCCESS
}

/// Wakes every thread that waits now. The count stays as it is when none does.
extern "C" fn semaphore_signal_all(port: u32) -> i32 {
    let Some(semaphore) = semaphore(port) else {
        return KERN_INVALID_ARGUMENT;
    };
    let mut count = semaphore.count.lock().unwrap();
    count.0 = count.0.max(semaphore.waiting.load(Ordering::SeqCst));
    drop(count);
    semaphore.wake.notify_all();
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
    let deadline = Instant::now() + Duration::new(u64::from(span.seconds), nanoseconds);
    let mut count = semaphore.count.lock().unwrap();
    semaphore.waiting.fetch_add(1, Ordering::SeqCst);
    while count.0 <= 0 && !count.1 {
        let Some(left) = deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
        else {
            semaphore.waiting.fetch_sub(1, Ordering::SeqCst);
            return KERN_OPERATION_TIMED_OUT;
        };
        count = semaphore.wake.wait_timeout(count, left).unwrap().0;
    }
    semaphore.waiting.fetch_sub(1, Ordering::SeqCst);
    if count.1 {
        return KERN_TERMINATED;
    }
    count.0 -= 1;
    KERN_SUCCESS
}

extern "C" fn semaphore_wait(port: u32) -> i32 {
    let Some(semaphore) = semaphore(port) else {
        return KERN_INVALID_ARGUMENT;
    };
    let mut count = semaphore.count.lock().unwrap();
    semaphore.waiting.fetch_add(1, Ordering::SeqCst);
    while count.0 <= 0 && !count.1 {
        count = semaphore.wake.wait(count).unwrap();
    }
    semaphore.waiting.fetch_sub(1, Ordering::SeqCst);
    if count.1 {
        return KERN_TERMINATED;
    }
    count.0 -= 1;
    KERN_SUCCESS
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    static FIRED: AtomicUsize = AtomicUsize::new(0);
    static INSIDE: AtomicUsize = AtomicUsize::new(0);
    static OVERLAPPED: AtomicUsize = AtomicUsize::new(0);
    static MOST_DATA: AtomicU64 = AtomicU64::new(0);
    static SOURCE: AtomicUsize = AtomicUsize::new(0);
    static CANCELS: AtomicUsize = AtomicUsize::new(0);
    static RELEASE: AtomicBool = AtomicBool::new(false);

    extern "C" fn tick(_block: usize) {
        if INSIDE.fetch_add(1, Ordering::SeqCst) > 0 {
            OVERLAPPED.fetch_add(1, Ordering::SeqCst);
        }
        MOST_DATA.fetch_max(
            dispatch_source_get_data(SOURCE.load(Ordering::SeqCst)),
            Ordering::SeqCst,
        );
        std::thread::sleep(std::time::Duration::from_millis(15));
        FIRED.fetch_add(1, Ordering::SeqCst);
        INSIDE.fetch_sub(1, Ordering::SeqCst);
    }

    extern "C" fn hold_queue(_block: usize) {
        while !RELEASE.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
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

    fn sleep(ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }

    /// A 5 ms timer whose handler takes 15 ms on a serial queue: it waits for
    /// resume; a handler already sent waits while the source is suspended;
    /// late firings merge (get_data counts them); it never overlaps itself;
    /// after cancel it stops and the cancel handler runs once.
    #[test]
    fn timer_sources_fire_after_resume_without_overlap() {
        let queue = mach::dispatch_queue_create(0, 0);
        let source = dispatch_source_create(timer_type(), 0, 0, queue);
        SOURCE.store(source, Ordering::SeqCst);
        dispatch_source_set_event_handler(source, global_block(tick as usize));
        dispatch_source_set_cancel_handler(source, global_block(cancelled as usize));
        dispatch_source_set_timer(source, 0, 5_000_000, 0);
        sleep(40);
        assert_eq!(FIRED.load(Ordering::SeqCst), 0, "fired before dispatch_resume");
        // The queue is busy, so the first handler waits in it; then the source is suspended.
        mach::dispatch_async(queue, global_block(hold_queue as usize));
        dispatch_resume(source);
        sleep(30);
        dispatch_suspend(source);
        RELEASE.store(true, Ordering::SeqCst);
        sleep(50);
        assert_eq!(
            FIRED.load(Ordering::SeqCst),
            0,
            "a handler sent before dispatch_suspend ran while suspended"
        );
        dispatch_resume(source);
        sleep(200);
        let fired = FIRED.load(Ordering::SeqCst);
        assert!((4..=14).contains(&fired), "fired {fired} times in 200 ms");
        assert!(
            MOST_DATA.load(Ordering::SeqCst) > 1,
            "late firings weren't counted together"
        );
        assert_eq!(OVERLAPPED.load(Ordering::SeqCst), 0, "handler ran twice at once");
        dispatch_source_cancel(source);
        sleep(60);
        assert_eq!(dispatch_source_testcancel(source), 1);
        assert_eq!(CANCELS.load(Ordering::SeqCst), 1, "cancel handler didn't run once");
        let after_cancel = FIRED.load(Ordering::SeqCst);
        sleep(60);
        assert_eq!(FIRED.load(Ordering::SeqCst), after_cancel, "fired after cancel");
    }

    /// Setting a new handler lets go of the old one (libdispatch releases it).
    #[test]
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
