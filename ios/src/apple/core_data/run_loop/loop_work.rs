//! The work waiting for a run loop: delayed work, queued messages and blocks, and running them.
//!
//! Used by `super::loop_core` and its callers through it. Uses `super::loop_core` (`Work`),
//! `super::{clock, timer}`, `super::is_common_mode`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: `Later` and `MAIN_LATER`, building a message, which modes and turns a
//! piece of work may run in, the parts of a turn and running them, running or discarding one piece.

use std::cell::Cell;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};

use super::clock::now;
use super::loop_core::{main_work, Loop, Work};
use super::{is_common_mode, timer, COMMON_MODES};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::apple_system::mach;

thread_local! {
    /// Whether a main-queue block is currently executing (`main_q_is_draining` in libdispatch).
    static MAIN_QUEUE_DRAINING: Cell<bool> = const { Cell::new(false) };
}

/// Native work run once its time has come.
pub(super) type LaterWork = Box<dyn FnOnce() + Send>;

/// One piece of work waiting on the main loop, and the monotonic time it is due.
pub(super) struct Later {
    pub(super) at: f64,
    pub(super) work: LaterWork,
    /// The thread that asked for it, so a test can bring its own work forward and no one else's.
    #[cfg(feature = "own_tests")]
    pub(super) asked_by: std::thread::ThreadId,
}

impl Later {
    pub(super) fn new(at: f64, work: LaterWork) -> Later {
        Later {
            at,
            work,
            #[cfg(feature = "own_tests")]
            asked_by: std::thread::current().id(),
        }
    }
}

/// Delayed native work scheduled for the main thread.
pub(super) static MAIN_LATER: Mutex<Vec<Later>> = Mutex::new(Vec::new());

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

/// Whether `work` is for `mode`.
pub(super) fn runs_in(work: &Work, mode: &str) -> bool {
    match work {
        Work::Message { modes: Some(modes), .. } | Work::Source(modes, _) => modes
            .iter()
            .any(|candidate| candidate == mode || (candidate == COMMON_MODES && is_common_mode(mode))),
        Work::Message { modes: None, .. } | Work::Block(_) | Work::Queue(_) => is_common_mode(mode),
        Work::Native(_) | Work::Signal(..) => true,
    }
}

/// Whether `work` is a signal whose source was invalidated since: nothing to wait for.
pub(super) fn is_cancelled(work: &Work) -> bool {
    matches!(work, Work::Signal(live, _) if !live.load(Ordering::SeqCst))
}

/// Reports whether `work` with sequence `number` may execute during a drain marked at `marker`.
pub(super) fn runs_now(number: u64, work: &Work, mode: &str, marker: u64) -> bool {
    let main_queue = matches!(work, Work::Block(_) | Work::Queue(_));
    runs_in(work, mode) && !(main_queue && (number > marker || MAIN_QUEUE_DRAINING.with(|flag| flag.get())))
}

/// Which queued work one step of a turn runs.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Part {
    /// Signalled sources, messages and loop blocks, right after "before sources".
    Sources,
    /// What wakes a loop: main-queue blocks and the bridge's own work, right after "after waiting".
    Woken,
    /// Both at once, for a run that never waits.
    Everything,
}

impl Part {
    fn has(self, work: &Work) -> bool {
        let wakes = matches!(work, Work::Block(_) | Work::Queue(_) | Work::Native(_));
        match self {
            Part::Sources => !wakes,
            Part::Woken => wakes,
            Part::Everything => true,
        }
    }
}

/// Runs the queued work of `part` in `mode`; answers whether any of it counts as handled.
///
/// Main-queue blocks queued meanwhile wait for the next turn, after the commit.
pub(super) fn run_queued(run_loop: &'static Loop, mode: &str, main: bool, part: Part) -> bool {
    let marker = run_loop.queued.load(Ordering::SeqCst);
    let mut handled = false;
    loop {
        // Whether work was found, and whether it counts as handled.
        let ran = main_work(main, || {
            let work = {
                let mut queue = run_loop.queue.lock().unwrap();
                queue
                    .iter()
                    .position(|(number, work)| part.has(work) && runs_now(*number, work, mode, marker))
                    .and_then(|index| queue.remove(index))
            };
            work.map(|(_, work)| run_work(work))
        });
        let Some(counts) = ran else {
            return handled;
        };
        handled |= counts;
    }
}

/// Runs the queued work of `part`, then the due timers and, on the main loop, the due delayed work.
pub(super) fn run_woken(run_loop: &'static Loop, mode: &str, main: bool, part: Part) -> bool {
    let mut handled = run_queued(run_loop, mode, main, part);
    handled |= main_work(main, || timer::fire_due_timers(run_loop, mode)) > 0;
    if main {
        handled |= main_work(main, run_due_later);
    }
    handled
}

/// When the next timer in `mode` or, on the main loop, the next delayed work is due.
pub(super) fn next_due(run_loop: &'static Loop, mode: &str, main: bool) -> Option<f64> {
    let next_timer = timer::next_fire(run_loop, mode);
    let next_later = if main {
        MAIN_LATER.lock().unwrap().iter().map(|later| later.at).reduce(f64::min)
    } else {
        None
    };
    next_timer.into_iter().chain(next_later).reduce(f64::min)
}

/// Runs the delayed main-loop work whose time has come and answers whether there was any.
fn run_due_later() -> bool {
    let due = take_due(&mut MAIN_LATER.lock().unwrap(), now());
    let ran = !due.is_empty();
    for work in due {
        work();
    }
    ran
}

/// Takes the delayed work whose time has come by `current`, earliest first.
pub(super) fn take_due(list: &mut Vec<Later>, current: f64) -> Vec<LaterWork> {
    list.sort_by(|first, second| first.at.total_cmp(&second.at));
    let count = list.iter().take_while(|later| later.at <= current).count();
    list.drain(..count).map(|later| later.work).collect()
}

/// Does one queued piece of work; answers whether it counts as handled.
pub(super) fn run_work(work: Work) -> bool {
    match work {
        Work::Signal(_, perform) => return perform(),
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
    true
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

/// Drops `work` unrun, letting go of what it holds.
pub(super) fn discard(work: Work) {
    if let Work::Message {
        target, argument, done, ..
    } = work
    {
        message_over(target, argument, done);
    }
}
