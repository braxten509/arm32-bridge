//! Per-thread run loops (`NSRunLoop` / `CFRunLoop`), their queues, turn commits, and wakeups.
//!
//! Used by `super::{clock, perform, thread, timer, register}`, `crate::apple_system::mach`,
//! `crate::loader::{java_text, run}`, and UIKit modules (`animation`, `gestures`, `typing`, `uikit`).
//!
//! Uses `super::{clock, loop_work, thread, timer}`, `crate::apple::core_data::{changes, string}`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, `crate::fw::{animation, controls, eagl, pictures, uikit}`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: run-loop constants and statics, `Work` and `Loop` types, public posting
//! and loop-driving functions, `register`, internal turn/mode helpers, and ObjC/CF handlers.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use super::clock::now;
#[cfg(feature = "own_tests")]
pub(super) use super::loop_work::take_due;
use super::loop_work::{discard, is_cancelled, next_due, run_queued, run_woken, runs_in, runs_now, Part};
pub(super) use super::loop_work::{message, Later, MAIN_LATER};
use super::{
    is_common_mode, mode_name, running, thread, timer, COMMON_MODES, DEFAULT_MODE, INSTANCE_SIZE, STATE_OFFSET,
    TRACKING_MODE,
};
use crate::apple::core_data::core_foundation::{tell_before_waiting, tell_observers, Activity};
use crate::apple::core_data::{changes, collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, BlockHeader};
#[cfg(feature = "own_tests")]
use crate::apple_system::threads::lasting::Lasting;
use crate::doors::base as doors;
use crate::loader::symbols::{self, Registry};
use crate::loader::waiting::waiting;

const MAX_IDLE_WAIT_SECONDS: f64 = 0.25;
/// An end time already past: a run loop given it does one turn and returns.
#[cfg(feature = "own_tests")]
pub(super) const ALREADY_OVER: f64 = 0.0;

pub(super) static MAIN_LOOP: Loop = Loop::new();
static MAIN_THREAD: AtomicU64 = AtomicU64::new(0);
static MAIN_RUN_LOOP: OnceLock<Id> = OnceLock::new();

/// Mapping of non-main `NSThread` IDs to their lazily created `NSRunLoop` objects.
static THREAD_RUN_LOOPS: Mutex<Vec<(Id, Id)>> = Mutex::new(Vec::new());

/// Cached `NSString` mode objects for non-exported run-loop modes (pointer-comparable).
static MODE_OBJECTS: Mutex<Vec<(String, Id)>> = Mutex::new(Vec::new());

/// Test hook a thread is asked for right where its run-loop turn commits.
#[cfg(feature = "own_tests")]
pub(super) static AT_COMMIT: Lasting<std::cell::RefCell<Option<Box<dyn FnOnce()>>>> = Lasting::new();

/// Unit of queued work executed by a thread's [`Loop`].
pub enum Work {
    /// Objective-C block for the main dispatch queue (caller retains its copy).
    Block(usize),
    /// Mode-aware block queued by `CFRunLoopPerformBlock` / `NSRunLoop -performBlock:`.
    PerformBlock(Vec<String>, usize),
    /// Closure submitted by the dispatch layer (`dispatch_async`/`dispatch_sync`) for the main queue.
    Queue(Box<dyn FnOnce() + Send>),
    /// Internal host callback for the main thread.
    Native(Box<dyn FnOnce() + Send>),
    /// Host callback delivered only in one of the modes its source registered for.
    Source(Vec<String>, Box<dyn FnOnce() + Send>),
    /// A signalled `CFRunLoopSource` (version 0 or Mach-port version 1).
    ///
    /// `live` is cleared when the source is removed or invalidated; `perform` reports whether it ran.
    Signal {
        live: Arc<AtomicBool>,
        modes: Option<Vec<String>>,
        version1: bool,
        perform: Box<dyn FnOnce() -> bool + Send>,
    },
    /// Objective-C message scheduled in specific run-loop modes (`None` means common modes).
    Message {
        target: Id,
        selector: Sel,
        argument: Id,
        done: Option<Arc<(Mutex<bool>, Condvar)>>,
        modes: Option<Vec<String>>,
    },
}

/// Per-thread run loop holding queued work, scheduled timers, active mode, and wakeup condvar.
pub struct Loop {
    /// Queued work paired with a monotonically increasing sequence number.
    pub(super) queue: Mutex<VecDeque<(u64, Work)>>,
    /// Sequence number of the most recently queued work item.
    pub(super) queued: AtomicU64,
    pub(super) timers: Mutex<Vec<Id>>,
    wake: Condvar,
    /// Bumped under `queue` in `notify()` so wakes arriving while reading deadlines are never lost.
    wake_count: AtomicU64,
    /// Set by explicit `CFRunLoopWakeUp`; stays pending until a wait consumes it.
    wake_requested: AtomicBool,
    /// Set once its thread has run this loop (the main loop always counts as running).
    ran: AtomicBool,
    /// Set once its thread exits so subsequent work is discarded immediately.
    ended: AtomicBool,
    /// Per-run stop flags (innermost run last), set by `CFRunLoopStop`.
    stops: Mutex<Vec<bool>>,
    /// Count of active `true` entries in `stops` for a lock-free fast path.
    stop_signals: AtomicUsize,
    /// Ports added via `-[NSRunLoop addPort:forMode:]`, paired with their mode name.
    ports: Mutex<Vec<(Id, String)>>,
    /// Currently active run-loop mode (`None` when idle outside a run).
    pub(super) mode: Mutex<Option<String>>,
    /// Extra modes added via `CFRunLoopAddCommonMode`.
    common_modes: Mutex<Vec<String>>,
    /// Test-only flag letting a private loop exercise main-loop scroll-tracking mode switching.
    #[cfg(feature = "own_tests")]
    test_main: AtomicBool,
}

impl Loop {
    pub(super) const fn new() -> Self {
        Loop {
            queue: Mutex::new(VecDeque::new()),
            queued: AtomicU64::new(0),
            timers: Mutex::new(Vec::new()),
            wake: Condvar::new(),
            wake_count: AtomicU64::new(0),
            wake_requested: AtomicBool::new(false),
            ran: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            stops: Mutex::new(Vec::new()),
            stop_signals: AtomicUsize::new(0),
            ports: Mutex::new(Vec::new()),
            mode: Mutex::new(None),
            common_modes: Mutex::new(Vec::new()),
            #[cfg(feature = "own_tests")]
            test_main: AtomicBool::new(false),
        }
    }

    /// Reports whether `mode` belongs to this loop's common modes.
    pub(super) fn has_common_mode(&self, mode: &str) -> bool {
        is_common_mode(mode)
            || self
                .common_modes
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .iter()
                .any(|entry| entry == mode)
    }

    /// Marks this loop as acting like the main loop for isolated scroll-tracking tests.
    #[cfg(feature = "own_tests")]
    pub(super) fn mark_main_for_test(&'static self) {
        self.test_main.store(true, Ordering::Relaxed);
    }

    /// Enqueues `work`, or discards it immediately if this loop's owning thread has ended.
    pub(super) fn push(&self, work: Work) {
        let mut queue = self.queue.lock().unwrap();
        if self.ended.load(Ordering::Relaxed) {
            drop(queue);
            return discard(work);
        }
        let number = self.queued.fetch_add(1, Ordering::SeqCst) + 1;
        queue.push_back((number, work));
        drop(queue);
        self.wake.notify_all();
    }

    /// Reports whether posted work will run (true for the main loop or any loop run at least once).
    pub fn runs(&self) -> bool {
        std::ptr::eq(self, &MAIN_LOOP) || self.ran.load(Ordering::Relaxed)
    }

    /// Records a port added to `mode` on this loop.
    pub(super) fn add_port(&self, port: Id, mode: String) {
        self.ports
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push((port, mode));
    }

    /// Removes one matching `(port, mode)` entry; reports whether one was present.
    pub(super) fn remove_port(&self, port: Id, mode: &str) -> bool {
        let mut ports = self.ports.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(index) = ports
            .iter()
            .position(|(saved_port, saved_mode)| *saved_port == port && saved_mode == mode)
        {
            ports.remove(index);
            true
        } else {
            false
        }
    }

    /// Reports whether this loop has at least one port registered for `mode`.
    pub(super) fn has_port_in_mode(&self, mode: &str) -> bool {
        let common = self.has_common_mode(mode);
        self.ports
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .any(|(_, saved_mode)| saved_mode == mode || (common && saved_mode == COMMON_MODES))
    }

    /// Whether any queued work can run in `mode`.
    pub(super) fn has_queued_in_mode(&self, mode: &str) -> bool {
        self.queue
            .lock()
            .unwrap()
            .iter()
            .any(|(_, work)| !is_cancelled(work) && runs_in(self, work, mode))
    }

    pub(super) fn notify(&self) {
        // Lock the queue and bump `wake_count` under it so a loop reading deadlines cannot miss us.
        let guard = self.queue.lock().unwrap();
        self.wake_count.fetch_add(1, Ordering::SeqCst);
        drop(guard);
        self.wake.notify_all();
    }

    /// Records an explicit `CFRunLoopWakeUp` request until the next wait check consumes it.
    pub(super) fn wake_up(&self) {
        let guard = self.queue.lock().unwrap();
        self.wake_requested.store(true, Ordering::SeqCst);
        drop(guard);
        self.wake.notify_all();
    }

    /// Marks the innermost active run of this loop stopped and wakes it; ignored if idle.
    pub(super) fn stop(&self) {
        {
            let mut stops = self.stops.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(top) = stops.last_mut() {
                if !*top {
                    *top = true;
                    self.stop_signals.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
        self.notify();
    }

    /// Reports whether the run at nesting depth `level` has been stopped.
    fn is_stopped(&self, level: usize) -> bool {
        if self.stop_signals.load(Ordering::Acquire) == 0 {
            return false;
        }
        self.stops
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(level)
            .copied()
            .unwrap_or(false)
    }
}

/// Records the calling pthread as the application's main thread.
pub fn mark_main_thread() {
    MAIN_THREAD.store(unsafe { libc::pthread_self() } as u64, Ordering::Relaxed);
}

/// The main thread's pthread identifier, 0 before one was recorded.
pub fn main_thread_id() -> u64 {
    MAIN_THREAD.load(Ordering::Relaxed)
}

/// Reports whether the calling thread is the main thread (or if no main thread was marked yet).
pub fn is_main_thread() -> bool {
    let main = MAIN_THREAD.load(Ordering::Relaxed);
    main == 0 || main == unsafe { libc::pthread_self() } as u64
}

/// Reports whether `thread` matches the recorded main pthread identifier.
pub fn is_main_thread_id(thread: u64) -> bool {
    MAIN_THREAD.load(Ordering::Relaxed) == thread
}

/// Wakes the main thread's run loop from idle waiting so it runs another turn.
pub fn wake_main() {
    MAIN_LOOP.notify();
}

/// Records an explicit wake-up on a run-loop object (`0` targets the main loop) without queuing work.
pub fn wake_object(run_loop: Id) {
    if run_loop == 0 || run_loop == main_run_loop() {
        MAIN_LOOP.wake_up();
    } else {
        loop_of(run_loop).wake_up();
    }
}

/// Queues `work` onto the main thread's run loop.
pub fn post(work: Work) {
    MAIN_LOOP.push(work);
}

/// Queues host work for the main thread's run loop to execute after `seconds` have elapsed.
pub fn post_after(seconds: f64, work: Box<dyn FnOnce() + Send>) {
    MAIN_LATER
        .lock()
        .unwrap()
        .push(Later::new(now() + seconds.max(0.0), work));
    MAIN_LOOP.notify();
}

/// Returns the calling thread's [`Loop`].
pub fn this_threads_loop() -> &'static Loop {
    current_loop()
}

/// Queues `work` onto `run_loop`.
pub fn post_to(run_loop: &'static Loop, work: Work) {
    run_loop.push(work);
}

/// Queues `work` onto an Objective-C/CoreFoundation run-loop object (`0` targets the main loop).
pub fn post_to_object(run_loop: Id, work: Work) {
    if run_loop == 0 || run_loop == main_run_loop() {
        return post(work);
    }
    let target = unsafe { &**((run_loop + STATE_OFFSET) as *const *const Loop) };
    target.push(work);
}

/// Runs the main thread's run loop until `until` (or indefinitely if `None`).
pub fn run_main_loop(until: Option<f64>) {
    run_loop_until(&MAIN_LOOP, until, false, DEFAULT_MODE);
}

/// Registers `NSRunLoop` and `CFRunLoop*` functions.
pub(super) fn register(registry: &mut Registry) {
    let run_loop = define_class("NSRunLoop", "NSObject", INSTANCE_SIZE);
    class_methods(
        run_loop,
        &[
            ("currentRunLoop", run_loop_current as usize),
            ("mainRunLoop", run_loop_main as usize),
        ],
    );
    methods(
        run_loop,
        &[
            ("addTimer:forMode:", run_loop_add_timer as usize),
            ("currentMode", run_loop_current_mode as usize),
            ("getCFRunLoop", run_loop_get_cf as usize),
            ("performBlock:", run_loop_perform_block as usize),
            ("performInModes:block:", run_loop_perform_in_modes as usize),
        ],
    );
    registry.function("CFRunLoopGetCurrent", cf_run_loop_get_current as usize);
    registry.function("CFRunLoopGetMain", cf_run_loop_get_main as usize);
    running::register(run_loop, registry);
}

/// Returns the main loop plus every thread run loop created so far.
pub(super) fn all_loops() -> Vec<&'static Loop> {
    let mut loops: Vec<&'static Loop> = vec![&MAIN_LOOP];
    loops.extend(
        THREAD_RUN_LOOPS
            .lock()
            .unwrap()
            .iter()
            .map(|&(_, run_loop)| loop_of(run_loop)),
    );
    loops
}

/// Marks a finishing thread's run loop ended, discarding queued work and invalidating its timers.
///
/// If the thread never created a run loop, one is created and marked ended immediately under the
/// run-loop table lock so any late `performSelector:onThread:` calls discard cleanly.
pub(super) fn end_thread_loop(thread_object: Id) {
    let run_loop = loop_of(run_loop_of_thread(thread_object));
    let remaining: Vec<Work> = {
        let mut queue = run_loop.queue.lock().unwrap();
        run_loop.ended.store(true, Ordering::Relaxed);
        queue.drain(..).map(|(_, work)| work).collect()
    };
    remaining.into_iter().for_each(discard);
    let timers = std::mem::take(&mut *run_loop.timers.lock().unwrap());
    timer::invalidate_all(timers);
}

pub(super) fn run_loop_of_thread(thread_object: Id) -> Id {
    if thread_object == 0 || thread_object == thread::thread_main(0, 0) {
        return main_run_loop();
    }
    let mut loops = THREAD_RUN_LOOPS.lock().unwrap();
    if let Some(&(_, object)) = loops.iter().find(|(entry, _)| *entry == thread_object) {
        return object;
    }
    // Leaked intentionally because game code may hold references to the run loop indefinitely.
    let made: &'static Loop = Box::leak(Box::new(Loop::new()));
    let object = run_loop_object(made);
    loops.push((thread_object, object));
    object
}

pub(super) fn run_loop_object(run_loop: &'static Loop) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSRunLoop"));
    unsafe { *((object + STATE_OFFSET) as *mut *const Loop) = run_loop };
    object
}

pub(super) fn loop_of(object: Id) -> &'static Loop {
    if object == 0 {
        return current_loop();
    }
    unsafe { &**((object + STATE_OFFSET) as *const *const Loop) }
}

pub(super) fn current_loop() -> &'static Loop {
    loop_of(current_run_loop())
}

/// Registers `mode` as a common mode on `run_loop_id`.
pub(in crate::apple::core_data) fn add_common_mode(run_loop_id: Id, mode: &str) {
    if run_loop_id == 0 {
        return;
    }
    let mut list = loop_of(run_loop_id)
        .common_modes
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !list.iter().any(|entry| entry == mode) {
        list.push(mode.to_string());
    }
}

/// Reports whether `mode` is in `run_loop_id`'s common modes.
pub(in crate::apple::core_data) fn is_loop_common_mode(run_loop_id: Id, mode: &str) -> bool {
    if run_loop_id == 0 {
        is_common_mode(mode)
    } else {
        loop_of(run_loop_id).has_common_mode(mode)
    }
}

/// How a run of a loop came to its end.
pub(super) enum End {
    /// Its time was over; `handled` says whether it did anything.
    TimedOut { handled: bool },
    /// Its loop, or the mode it ran, had nothing left to wait for.
    Emptied { handled: bool },
    /// `CFRunLoopStop` ended it.
    Stopped,
    /// It did one round of work and was asked for no more.
    Handled,
}

/// The same as `run_turns`, going on where `CFRunLoopStop` only ends one of Apple's inner runs.
pub(super) fn run_loop_until(run_loop: &'static Loop, until: Option<f64>, once: bool, mode: &str) -> bool {
    loop {
        match run_turns(run_loop, until, once, mode, None) {
            End::TimedOut { handled } | End::Emptied { handled } => return handled,
            End::Handled => return true,
            End::Stopped if once => return true,
            End::Stopped => {}
        }
    }
}

/// Runs `run_loop`'s queued work and due timers in `mode` until `until`, a stop, or one handled round (`once`).
///
/// With `leaves_empty`, the loop's own object, it also ends when nothing is left to wait for: in the
/// whole loop for a common mode, else in `mode` alone.
pub(super) fn run_turns(
    run_loop: &'static Loop,
    until: Option<f64>,
    once: bool,
    mode: &str,
    leaves_empty: Option<Id>,
) -> End {
    let stop_level = {
        let mut stops = run_loop.stops.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let level = stops.len();
        stops.push(false);
        level
    };
    run_loop.ran.store(true, Ordering::Relaxed);
    /// Restores the enclosing run-loop mode and pops this run's stop flag on exit or unwind.
    struct Running(&'static Loop, Option<String>);
    impl Drop for Running {
        fn drop(&mut self) {
            *self.0.mode.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = self.1.take();
            let was_stopped = self
                .0
                .stops
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .pop()
                == Some(true);
            if was_stopped {
                self.0.stop_signals.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }
    let _running = Running(
        run_loop,
        run_loop
            .mode
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .replace(mode.to_string()),
    );
    let mut handled = false;
    // Each turn of the loop drains its own autorelease pool after the commit, matching UIKit.
    let pool = counted::pool_mark();
    let main = std::ptr::eq(run_loop, &MAIN_LOOP);
    #[cfg(feature = "own_tests")]
    let main = main || run_loop.test_main.load(Ordering::Relaxed);
    let mut running_mode = mode;
    // An app's own calls at fixed points of the turn.
    let tell = |mode: &str, activity: Activity| main_work(main, || tell_observers(mode, activity));
    // A run without any time only looks around: it never comes to wait.
    let never_waits = until.is_some_and(|end| end <= now());
    tell(mode, Activity::Entry);
    loop {
        // Switch default-mode main turns to tracking mode while a scroll view is tracking.
        let turn_mode = if main && mode == DEFAULT_MODE && doors::scroll_tracking() {
            TRACKING_MODE
        } else {
            mode
        };
        if turn_mode != running_mode {
            *run_loop.mode.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(turn_mode.to_string());
            running_mode = turn_mode;
        }
        if main {
            main_work(main, doors::show_waiting_frame);
        }
        tell(turn_mode, Activity::BeforeTimers);
        tell(turn_mode, Activity::BeforeSources);
        // Only a run that never waits has its timers and main-queue blocks here; else they follow the wait.
        // Core Animation commits layout and display at BeforeWaiting order 2_000_000 (0x1e8480),
        // so observers below it run before layout/display and higher ones (e.g. winit's CFIndex::MAX) after.
        if never_waits {
            handled |= run_woken(run_loop, turn_mode, main, Part::Everything, once);
        } else {
            handled |= run_queued(run_loop, turn_mode, main, Part::Sources, once);
            main_work(main, || tell_before_waiting(turn_mode, false));
        }
        if main {
            // Lay out dirty views and draw marked ones once per turn, matching CA's BeforeWaiting commit.
            main_work(main, doors::layout_pass);
            main_work(main, doors::display_pass);
        }
        if once && handled {
            // The run ends here, so the observers behind the commit hear of the turn now.
            if !never_waits {
                main_work(main, || tell_before_waiting(turn_mode, true));
            }
            counted::pool_drain(pool);
            if main {
                main_work(main, counted::dealloc_pending);
            }
            tell(turn_mode, Activity::Exit);
            return End::Handled;
        }
        let pictures = std::ptr::eq(run_loop, &MAIN_LOOP) && doors::pictures_active();
        if main && !pictures {
            main_work(main, doors::display_pass);
            main_work(main, doors::commit_animations);
        }
        if pictures {
            doors::draw_pictures();
        }
        #[cfg(feature = "own_tests")]
        if let Some(check) = AT_COMMIT.with(|cell| cell.borrow_mut().take()) {
            check();
        }
        if !never_waits {
            main_work(main, || tell_before_waiting(turn_mode, true));
        }
        // Drain the autorelease pool after commit so autoreleased objects live through rendering.
        counted::pool_drain(pool);
        if main {
            main_work(main, counted::dealloc_pending);
        }
        let current = now();
        if never_waits {
            tell(turn_mode, Activity::Exit);
            return End::TimedOut { handled };
        }
        if run_loop.is_stopped(stop_level) {
            tell(turn_mode, Activity::Exit);
            return End::Stopped;
        }
        if leaves_empty.is_some_and(|object| running::has_nothing_left(run_loop, object, mode)) {
            tell(turn_mode, Activity::Exit);
            return End::Emptied { handled };
        }
        let wake_before = run_loop.wake_count.load(Ordering::SeqCst);
        let mut wait_until = next_due(run_loop, turn_mode, main).unwrap_or(current + MAX_IDLE_WAIT_SECONDS);
        let marks = changes::elsewhere();
        if pictures {
            wait_until = wait_until.min(current + doors::pictures_gap());
        }
        if main {
            if let Some(due) = main_work(main, doors::show_waiting_frame) {
                wait_until = wait_until.min(due);
            }
        }
        if let Some(end) = until {
            wait_until = wait_until.min(end);
        }
        let guard = run_loop.queue.lock().unwrap();
        let explicit_wake = run_loop.wake_requested.swap(false, Ordering::SeqCst);
        let woken = explicit_wake || run_loop.wake_count.load(Ordering::SeqCst) != wake_before;
        let marked = pictures && changes::elsewhere() != marks;
        if !woken
            && !marked
            && !run_loop.is_stopped(stop_level)
            && !guard
                .iter()
                .any(|(number, work)| runs_now(run_loop, *number, work, turn_mode, u64::MAX))
            && wait_until > current
        {
            let seconds = (wait_until - current).min(MAX_IDLE_WAIT_SECONDS);
            #[cfg(feature = "own_tests")]
            crate::apple::shared::test_gate::about_to_block();
            waiting(|| {
                let (guard, _) = run_loop
                    .wake
                    .wait_timeout(guard, Duration::from_secs_f64(seconds))
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                run_loop.wake_requested.store(false, Ordering::SeqCst);
                drop(guard);
            });
        } else {
            drop(guard);
        }
        tell(turn_mode, Activity::AfterWaiting);
        handled |= run_woken(run_loop, turn_mode, main, Part::Woken, once);
        let end = if once && handled {
            End::Handled
        } else if until.is_some_and(|end| now() >= end) {
            End::TimedOut { handled }
        } else if run_loop.is_stopped(stop_level) {
            End::Stopped
        } else if leaves_empty.is_some_and(|object| running::has_nothing_left(run_loop, object, mode)) {
            End::Emptied { handled }
        } else {
            continue;
        };
        // The next run may be far off, so what the work changed is laid out and let go of here.
        if main {
            main_work(main, doors::layout_pass);
            main_work(main, doors::display_pass);
        }
        counted::pool_drain(pool);
        if main {
            main_work(main, counted::dealloc_pending);
        }
        tell(turn_mode, Activity::Exit);
        return end;
    }
}

pub(super) extern "C" fn run_loop_current_mode(this: Id, _: Sel) -> Id {
    let mode = loop_of(this)
        .mode
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    mode.as_deref().map_or(0, mode_object)
}

pub(super) extern "C" fn run_loop_add_timer(this: Id, _: Sel, timer_object: Id, mode: Id) {
    timer::schedule(timer_object, loop_of(this), &mode_name(mode));
}

/// Serializes main-loop work across parallel unit test threads while allowing same-thread nesting.
pub(super) fn main_work<R>(main: bool, work: impl FnOnce() -> R) -> R {
    #[cfg(feature = "own_tests")]
    let _turn = (main && crate::own_tests::running()).then(super::main_turn);
    let _ = main;
    work()
}

fn main_run_loop() -> Id {
    *MAIN_RUN_LOOP.get_or_init(|| run_loop_object(&MAIN_LOOP))
}

pub(in crate::apple::core_data) fn current_run_loop() -> Id {
    run_loop_of_thread(thread::thread_current(0, 0))
}

/// Returns the pointer-stable `NSString` constant for run-loop mode `name`.
fn mode_object(name: &str) -> Id {
    let symbol = if name == DEFAULT_MODE {
        "NSDefaultRunLoopMode"
    } else {
        name
    };
    if let Some((address, _)) = symbols::lookup(symbol) {
        return unsafe { *(address as *const Id) };
    }
    let mut objects = MODE_OBJECTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&(_, object)) = objects.iter().find(|(text, _)| text == name) {
        return object;
    }
    let object = string::make(name);
    objects.push((name.to_string(), object));
    object
}

extern "C" fn run_loop_current(_: Class, _: Sel) -> Id {
    current_run_loop()
}

extern "C" fn run_loop_main(_: Class, _: Sel) -> Id {
    main_run_loop()
}

extern "C" fn run_loop_get_cf(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn run_loop_perform_block(this: Id, _: Sel, block: usize) {
    let modes = collections::array_from(&[string::hand_out(DEFAULT_MODE)]);
    run_loop_perform_in_modes(this, 0, modes, block);
}

/// Queues a block that waits until the loop runs in one of `modes`.
extern "C" fn run_loop_perform_in_modes(this: Id, _: Sel, modes: Id, block: usize) {
    if block == 0 {
        return;
    }
    let modes: Vec<String> = collections::array_items(modes).into_iter().map(mode_name).collect();
    if modes.is_empty() {
        return;
    }
    let copied = block_copy(block as *mut BlockHeader) as usize;
    post_to_object(this, Work::PerformBlock(modes, copied));
}

extern "C" fn cf_run_loop_get_current() -> Id {
    current_run_loop()
}

extern "C" fn cf_run_loop_get_main() -> Id {
    main_run_loop()
}
