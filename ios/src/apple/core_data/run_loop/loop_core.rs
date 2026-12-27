//! Per-thread run loops (`NSRunLoop` / `CFRunLoop`), work queues, turn commits, and wakeups.
//!
//! Used by `super::{clock, perform, thread, timer, register}`, `crate::apple_system::mach`,
//! `crate::loader::{java_text, run}`, and UIKit modules (`animation`, `gestures`, `typing`, `uikit`).
//!
//! Uses `super::{clock, thread, timer}`, `crate::apple::core_data::{changes, string}`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, `crate::fw::{animation, controls, eagl, pictures, uikit}`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: run-loop constants and statics, `Work` and `Loop` types, public posting
//! and loop-driving functions, `register`, internal turn/mode helpers, and ObjC/CF handlers.

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use super::clock::now;
use super::{
    is_common_mode, mode_name, running, thread, timer, COMMON_MODES, DEFAULT_MODE, INSTANCE_SIZE, STATE_OFFSET,
    TRACKING_MODE,
};
use crate::apple::core_data::core_foundation::{tell_observers, Activity};
use crate::apple::core_data::{changes, collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach;
use crate::loader::symbols::{self, Registry};
use crate::loader::translator_link::waiting;

const MAX_IDLE_WAIT_SECONDS: f64 = 0.25;
/// An end time already past: a run loop given it does one turn and returns.
#[cfg(test)]
pub(super) const ALREADY_OVER: f64 = 0.0;

pub(super) static MAIN_LOOP: Loop = Loop::new();
static MAIN_THREAD: AtomicU64 = AtomicU64::new(0);
static MAIN_RUN_LOOP: OnceLock<Id> = OnceLock::new();

/// Native work run once its time has come.
pub(super) type LaterWork = Box<dyn FnOnce() + Send>;

/// One piece of work waiting on the main loop, and the monotonic time it is due.
pub(super) struct Later {
    pub(super) at: f64,
    pub(super) work: LaterWork,
    /// The thread that asked for it, so a test can bring its own work forward and no one else's.
    #[cfg(test)]
    pub(super) asked_by: std::thread::ThreadId,
}

impl Later {
    pub(super) fn new(at: f64, work: LaterWork) -> Later {
        Later {
            at,
            work,
            #[cfg(test)]
            asked_by: std::thread::current().id(),
        }
    }
}

/// Delayed native work scheduled for the main thread.
pub(super) static MAIN_LATER: Mutex<Vec<Later>> = Mutex::new(Vec::new());

/// Mapping of non-main `NSThread` IDs to their lazily created `NSRunLoop` objects.
static THREAD_RUN_LOOPS: Mutex<Vec<(Id, Id)>> = Mutex::new(Vec::new());

/// Cached `NSString` mode objects for non-exported run-loop modes (pointer-comparable).
static MODE_OBJECTS: Mutex<Vec<(String, Id)>> = Mutex::new(Vec::new());

thread_local! {
    /// Whether a main-queue block is currently executing (`main_q_is_draining` in libdispatch).
    static MAIN_QUEUE_DRAINING: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    /// Test hook invoked on this thread right where a run-loop turn commits.
    pub(super) static AT_COMMIT: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

/// Unit of queued work executed by a thread's [`Loop`].
pub enum Work {
    /// Objective-C block for the main dispatch queue (caller retains its copy).
    Block(usize),
    /// Closure submitted by the dispatch layer (`dispatch_async`/`dispatch_sync`) for the main queue.
    Queue(Box<dyn FnOnce() + Send>),
    /// Internal host callback for the main thread.
    Native(Box<dyn FnOnce() + Send>),
    /// Host callback delivered only in one of the modes its source registered for.
    Source(Vec<String>, Box<dyn FnOnce() + Send>),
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
    queue: Mutex<VecDeque<(u64, Work)>>,
    /// Sequence number of the most recently queued work item.
    queued: AtomicU64,
    pub(super) timers: Mutex<Vec<Id>>,
    wake: Condvar,
    /// Set once its thread has run this loop (the main loop always counts as running).
    ran: AtomicBool,
    /// Set once its thread exits so subsequent work is discarded immediately.
    ended: AtomicBool,
    /// Set by `CFRunLoopStop` to end the innermost run.
    pub(super) stopped: AtomicBool,
    /// How many ports the game added; messages to them wake the loop.
    pub(super) ports: AtomicUsize,
    /// Currently active run-loop mode (`None` when idle outside a run).
    pub(super) mode: Mutex<Option<String>>,
    /// Test-only flag letting a private loop exercise main-loop scroll-tracking mode switching.
    #[cfg(test)]
    test_main: AtomicBool,
}

impl Loop {
    pub(super) const fn new() -> Self {
        Loop {
            queue: Mutex::new(VecDeque::new()),
            queued: AtomicU64::new(0),
            timers: Mutex::new(Vec::new()),
            wake: Condvar::new(),
            ran: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            ports: AtomicUsize::new(0),
            mode: Mutex::new(None),
            #[cfg(test)]
            test_main: AtomicBool::new(false),
        }
    }

    /// Marks this loop as acting like the main loop for isolated scroll-tracking tests.
    #[cfg(test)]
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

    /// Whether no work, timer or port is left.
    pub(super) fn is_idle(&self) -> bool {
        self.queue.lock().unwrap().is_empty()
            && self.timers.lock().unwrap().is_empty()
            && self.ports.load(Ordering::Relaxed) == 0
    }

    pub(super) fn notify(&self) {
        // Lock the queue briefly so a sleeping loop cannot miss the wakeup between check and wait.
        drop(self.queue.lock().unwrap());
        self.wake.notify_all();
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

/// Builds a [`Work::Message`], retaining receiver and argument until it runs or is discarded.
pub(super) fn message(
    target: Id,
    selector: Sel,
    argument: Id,
    done: Option<Arc<(Mutex<bool>, Condvar)>>,
    modes: Option<Vec<String>>,
) -> Work {
    for object in [target, argument] {
        if object != 0 {
            runtime::send(object, "retain", &[]);
        }
    }
    Work::Message {
        target,
        selector,
        argument,
        done,
        modes,
    }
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

/// How a run of a loop came to its end.
pub(super) enum End {
    /// Its time was over, or its loop had nothing left; `handled` says whether it did anything.
    TimedOut { handled: bool },
    /// `CFRunLoopStop` ended it.
    Stopped,
    /// It did one round of work and was asked for no more.
    Handled,
}

/// The same as `run_turns`, going on where `CFRunLoopStop` only ends one of Apple's inner runs.
pub(super) fn run_loop_until(run_loop: &'static Loop, until: Option<f64>, once: bool, mode: &str) -> bool {
    loop {
        match run_turns(run_loop, until, once, mode, None) {
            End::TimedOut { handled } => return handled,
            End::Handled => return true,
            End::Stopped if once => return true,
            End::Stopped => {}
        }
    }
}

/// Runs `run_loop`'s queued work and due timers in `mode` until `until`, a stop, or one handled round (`once`).
///
/// With `leaves_empty`, the loop's own object, it also ends when nothing is left to wait for.
pub(super) fn run_turns(
    run_loop: &'static Loop,
    until: Option<f64>,
    once: bool,
    mode: &str,
    leaves_empty: Option<Id>,
) -> End {
    run_loop.stopped.store(false, Ordering::SeqCst);
    run_loop.ran.store(true, Ordering::Relaxed);
    /// Restores the enclosing run-loop mode when a nested run finishes or unwinds.
    struct Running(&'static Loop, Option<String>);
    impl Drop for Running {
        fn drop(&mut self) {
            *self.0.mode.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = self.1.take();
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
    #[cfg(test)]
    let main = main || run_loop.test_main.load(Ordering::Relaxed);
    let mut running_mode = mode;
    // An app's own calls at fixed points of the turn.
    let tell = |mode: &str, activity: Activity| main_work(main, || tell_observers(mode, activity));
    // A run without any time only looks around: it never comes to wait.
    let never_waits = until.is_some_and(|end| end <= now());
    tell(mode, Activity::Entry);
    loop {
        // Switch default-mode main turns to tracking mode while a scroll view is tracking.
        let turn_mode = if main && mode == DEFAULT_MODE && crate::apple::screens::controls::tracking() {
            TRACKING_MODE
        } else {
            mode
        };
        if turn_mode != running_mode {
            *run_loop.mode.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(turn_mode.to_string());
            running_mode = turn_mode;
        }
        if main {
            main_work(main, crate::apple::graphics::eagl::show_waiting_frame);
        }
        tell(turn_mode, Activity::BeforeTimers);
        tell(turn_mode, Activity::BeforeSources);
        // Main-queue blocks queued from this point onward wait for the next turn after commit.
        let marker = run_loop.queued.load(Ordering::SeqCst);
        loop {
            let ran = main_work(main, || {
                let work = {
                    let mut queue = run_loop.queue.lock().unwrap();
                    queue
                        .iter()
                        .position(|(number, work)| runs_now(*number, work, turn_mode, marker))
                        .and_then(|index| queue.remove(index))
                };
                work.map(|(_, work)| run_work(work)).is_some()
            });
            if !ran {
                break;
            }
            handled = true;
        }
        let (fired, mut next_timer) = main_work(main, || timer::fire_due_timers(run_loop, turn_mode));
        handled |= fired > 0;
        if main {
            let (ran, next_later) = main_work(main, run_due_later);
            handled |= ran;
            next_timer = match (next_timer, next_later) {
                (Some(first), Some(second)) => Some(first.min(second)),
                (first, second) => first.or(second),
            };
        }
        if !never_waits {
            tell(turn_mode, Activity::BeforeWaiting);
        }
        if main {
            // Lay out dirty views and draw marked ones once per turn, matching CA's BeforeWaiting commit.
            main_work(main, crate::apple::screens::views::layout_pass);
            main_work(main, crate::apple::screens::views::display_pass);
        }
        if once && handled {
            counted::pool_drain(pool);
            if main {
                main_work(main, counted::dealloc_pending);
            }
            tell(turn_mode, Activity::Exit);
            return End::Handled;
        }
        let pictures = std::ptr::eq(run_loop, &MAIN_LOOP) && crate::apple::graphics::pictures::active();
        if main && !pictures {
            main_work(main, crate::apple::graphics::animation::commit);
        }
        if pictures {
            crate::apple::graphics::pictures::tick();
        }
        #[cfg(test)]
        if let Some(check) = AT_COMMIT.with(|cell| cell.borrow_mut().take()) {
            check();
        }
        // Drain the autorelease pool after commit so autoreleased objects live through rendering.
        counted::pool_drain(pool);
        if main {
            main_work(main, counted::dealloc_pending);
        }
        let current = now();
        if let Some(end) = until {
            if current >= end {
                tell(turn_mode, Activity::Exit);
                return End::TimedOut { handled };
            }
        }
        if run_loop.stopped.swap(false, Ordering::SeqCst) {
            tell(turn_mode, Activity::Exit);
            return End::Stopped;
        }
        if leaves_empty.is_some_and(|object| running::is_empty(run_loop, object)) {
            tell(turn_mode, Activity::Exit);
            return End::TimedOut { handled };
        }
        let mut wait_until = next_timer.unwrap_or(current + MAX_IDLE_WAIT_SECONDS);
        let marks = changes::elsewhere();
        if pictures {
            wait_until = wait_until.min(current + crate::apple::graphics::pictures::gap());
        }
        if main {
            if let Some(due) = main_work(main, crate::apple::graphics::eagl::show_waiting_frame) {
                wait_until = wait_until.min(due);
            }
        }
        if let Some(end) = until {
            wait_until = wait_until.min(end);
        }
        let guard = run_loop.queue.lock().unwrap();
        let marked = pictures && changes::elsewhere() != marks;
        if !marked
            && !run_loop.stopped.load(Ordering::SeqCst)
            && !guard
                .iter()
                .any(|(number, work)| runs_now(*number, work, turn_mode, u64::MAX))
            && wait_until > current
        {
            let seconds = (wait_until - current).min(MAX_IDLE_WAIT_SECONDS);
            #[cfg(test)]
            crate::apple::shared::test_gate::about_to_block();
            waiting(|| drop(run_loop.wake.wait_timeout(guard, Duration::from_secs_f64(seconds))));
        } else {
            drop(guard);
        }
        tell(turn_mode, Activity::AfterWaiting);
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

fn runs_in(work: &Work, mode: &str) -> bool {
    match work {
        Work::Message { modes: Some(modes), .. } | Work::Source(modes, _) => modes
            .iter()
            .any(|candidate| candidate == mode || (candidate == COMMON_MODES && is_common_mode(mode))),
        Work::Message { modes: None, .. } | Work::Block(_) | Work::Queue(_) => is_common_mode(mode),
        Work::Native(_) => true,
    }
}

/// Reports whether `work` with sequence `number` may execute during a drain marked at `marker`.
fn runs_now(number: u64, work: &Work, mode: &str, marker: u64) -> bool {
    let main_queue = matches!(work, Work::Block(_) | Work::Queue(_));
    runs_in(work, mode) && !(main_queue && (number > marker || MAIN_QUEUE_DRAINING.with(|flag| flag.get())))
}

/// Runs due delayed main-loop work and returns whether any ran plus the next due timestamp.
fn run_due_later() -> (bool, Option<f64>) {
    let due = take_due(&mut MAIN_LATER.lock().unwrap(), now());
    let ran = !due.is_empty();
    for work in due {
        work();
    }
    (
        ran,
        MAIN_LATER.lock().unwrap().iter().map(|later| later.at).reduce(f64::min),
    )
}

/// Takes the delayed work whose time has come by `current`, earliest first.
pub(super) fn take_due(list: &mut Vec<Later>, current: f64) -> Vec<LaterWork> {
    list.sort_by(|first, second| first.at.total_cmp(&second.at));
    let count = list.iter().take_while(|later| later.at <= current).count();
    list.drain(..count).map(|later| later.work).collect()
}

fn run_work(work: Work) {
    match work {
        Work::Block(block) => as_main_queue(|| unsafe { mach::call_block(block) }),
        Work::Queue(work) => as_main_queue(work),
        Work::Native(work) | Work::Source(_, work) => work(),
        Work::Message {
            target,
            selector,
            argument,
            done,
            ..
        } => {
            let name = lock().sel_name(selector);
            runtime::send(target, &name, &[argument]);
            message_over(target, argument, done);
        }
    }
}

/// Runs a main-queue block while marking the main dispatch queue as draining on this thread.
fn as_main_queue(work: impl FnOnce()) {
    struct Draining(bool);
    impl Drop for Draining {
        fn drop(&mut self) {
            MAIN_QUEUE_DRAINING.with(|flag| flag.set(self.0));
        }
    }
    let _draining = Draining(MAIN_QUEUE_DRAINING.with(|flag| flag.replace(true)));
    work();
}

/// Releases retained message operands and signals any caller waiting on `waitUntilDone:YES`.
fn message_over(target: Id, argument: Id, done: Option<Arc<(Mutex<bool>, Condvar)>>) {
    for object in [target, argument] {
        if object != 0 {
            runtime::send(object, "release", &[]);
        }
    }
    if let Some(done) = done {
        *done.0.lock().unwrap() = true;
        done.1.notify_all();
    }
}

fn discard(work: Work) {
    if let Work::Message {
        target, argument, done, ..
    } = work
    {
        message_over(target, argument, done);
    }
}

/// Serializes main-loop work across parallel unit test threads while allowing same-thread nesting.
pub(super) fn main_work<R>(main: bool, work: impl FnOnce() -> R) -> R {
    #[cfg(test)]
    let _turn = main.then(super::main_turn);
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
    let modes = collections::array_from(&[string::make(DEFAULT_MODE)]);
    run_loop_perform_in_modes(this, 0, modes, block);
}

/// Queues a block that waits until the loop runs in one of `modes`.
extern "C" fn run_loop_perform_in_modes(this: Id, _: Sel, modes: Id, block: usize) {
    if block == 0 {
        return;
    }
    // A block operation keeps the block and gives the loop an object it can send a message to.
    let operation = runtime::send(
        runtime::class_named("NSBlockOperation"),
        "blockOperationWithBlock:",
        &[block],
    );
    let modes = collections::array_items(modes).into_iter().map(mode_name).collect();
    post_to_object(this, message(operation, runtime::sel("start"), 0, None, Some(modes)));
}

extern "C" fn cf_run_loop_get_current() -> Id {
    current_run_loop()
}

extern "C" fn cf_run_loop_get_main() -> Id {
    main_run_loop()
}
