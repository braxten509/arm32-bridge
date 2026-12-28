//! The order of a queue's work.
//!
//! Command buffers run in the order they were enqueued or committed, and one that waits for an event
//! is held back and run once it has come.
//!
//! Used by `super::super::{commands, events}` and `super::fourth`. Uses `commands` (running),
//! `events` (values), `shared` and `core_data`.
//!
//! Main parts, in order: the held buffers, `enqueue` and `submit`, `run_ready`, waiting for one to
//! finish, and the error that tells what each encoder did.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};

use super::super::{alloc_tracked, commands, events};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::{counted, properties};
use crate::apple_objects::runtime::{self, Id};

/// One thing a queue has to do, in order.
enum Work {
    Buffer(Id, Vec<(Id, u64)>),
    Job(Vec<(Id, u64)>, Box<dyn FnOnce() + Send>),
}

impl Work {
    fn ready(&self) -> bool {
        let (Self::Buffer(_, waits) | Self::Job(waits, _)) = self;
        waits.iter().all(|&(event, value)| events::reached(event, value))
    }

    fn run(self) {
        match self {
            Self::Buffer(buffer, waits) => {
                run_buffer(buffer);
                waits.into_iter().for_each(|(event, _)| counted::release(event));
                counted::release(buffer);
            }
            Self::Job(waits, job) => {
                job();
                waits.into_iter().for_each(|(event, _)| counted::release(event));
            }
        }
    }
}

/// A command buffer's place in its queue, taken when it is enqueued or else committed.
struct Place {
    buffer: Id,
    /// What each of its pieces waits for; `None` until it is committed.
    waits: Option<Vec<Vec<(Id, u64)>>>,
}

#[derive(Default)]
struct Scheduler {
    /// By queue, the buffers with a place that have not been handed on. Each is held by a reference.
    lines: HashMap<Id, VecDeque<Place>>,
    held: HashMap<Id, VecDeque<Work>>,
    /// Queues currently running a command buffer or queue job.
    busy: HashSet<Id>,
}

static SCHEDULER: Mutex<Option<Scheduler>> = Mutex::new(None);
/// The buffers being run, and the thread that runs each.
static RUNNING: Mutex<Vec<(Id, ThreadId)>> = Mutex::new(Vec::new());
static FINISHED: Mutex<()> = Mutex::new(());
static FINISHED_SIGNAL: Condvar = Condvar::new();

fn scheduler() -> MutexGuard<'static, Option<Scheduler>> {
    SCHEDULER.lock().unwrap_or_else(PoisonError::into_inner)
}

fn running() -> MutexGuard<'static, Vec<(Id, ThreadId)>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Clears a queue's busy mark when its current unit of work finishes.
struct BusyGuard(Id);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        if let Some(state) = scheduler().as_mut() {
            state.busy.remove(&self.0);
        }
    }
}

/// Runs a committed buffer and then wakes those who wait for it.
fn run_buffer(buffer: Id) {
    running().push((buffer, thread::current().id()));
    commands::run_committed(buffer);
    running().retain(|&(own, _)| own != buffer);
    finished();
}

/// Tries to claim `queue` right away when nothing is running or waiting on it.
fn try_claim(queue: Id, ready: bool) -> Option<BusyGuard> {
    if !ready {
        return None;
    }
    let mut guard = scheduler();
    let state = guard.get_or_insert_with(Scheduler::default);
    let empty = state.held.get(&queue).is_none_or(VecDeque::is_empty);
    if !empty || state.busy.contains(&queue) {
        return None;
    }
    state.busy.insert(queue);
    Some(BusyGuard(queue))
}

fn push(queue: Id, work: Work) {
    {
        let mut guard = scheduler();
        let state = guard.get_or_insert_with(Scheduler::default);
        state.held.entry(queue).or_default().push_back(work);
    }
    run_ready();
}

/// Gives a buffer the next place in its queue's order, if it has none yet.
pub(in crate::apple::graphics::metal) fn enqueue(queue: Id, buffer: Id) {
    let mut guard = scheduler();
    let line = guard
        .get_or_insert_with(Scheduler::default)
        .lines
        .entry(queue)
        .or_default();
    if line.iter().all(|place| place.buffer != buffer) {
        line.push_back(Place {
            buffer: counted::retain(buffer),
            waits: None,
        });
    }
}

/// Takes a committed buffer's pieces, each to run once the queue is free and the events in `waits` for
/// it have come; takes the caller's references to those events. Nothing runs before every buffer
/// with an earlier place is committed too, so this may hand on others' buffers, or none. Answers
/// those it handed on that an event holds back, each with a reference for the caller.
pub(in crate::apple::graphics::metal) fn submit(queue: Id, buffer: Id, waits: Vec<Vec<(Id, u64)>>) -> Vec<Id> {
    enqueue(queue, buffer);
    let mut held_back = Vec::new();
    let mut handed_on = Vec::new();
    {
        let mut guard = scheduler();
        let state = guard.get_or_insert_with(Scheduler::default);
        let line = state.lines.entry(queue).or_default();
        if let Some(place) = line.iter_mut().find(|place| place.buffer == buffer) {
            place.waits = Some(waits);
        }
        while line.front().is_some_and(|place| place.waits.is_some()) {
            let Some(Place { buffer, waits }) = line.pop_front() else {
                break;
            };
            // All at once, so that no other buffer of the queue comes between the pieces.
            let pieces = waits.into_iter().flatten();
            let held = state.held.entry(queue).or_default();
            held.extend(pieces.map(|waits| Work::Buffer(counted::retain(buffer), waits)));
            if held.iter().any(|work| !work.ready()) {
                held_back.push(counted::retain(buffer));
            }
            handed_on.push(buffer);
        }
        if line.is_empty() {
            state.lines.remove(&queue);
        }
    }
    run_ready();
    // Outside the lock: letting go of a buffer's last reference frees it.
    handed_on.into_iter().for_each(counted::release);
    held_back
}

/// Runs a job of a queue's own (not a command buffer) in the queue's order.
pub(in crate::apple::graphics::metal) fn submit_job(queue: Id, waits: Vec<(Id, u64)>, job: Box<dyn FnOnce() + Send>) {
    let ready = waits.iter().all(|&(event, value)| events::reached(event, value));
    if let Some(claim) = try_claim(queue, ready) {
        job();
        drop(claim);
        run_ready();
        return;
    }
    let waits = waits
        .into_iter()
        .map(|(event, value)| (counted::retain(event), value))
        .collect();
    push(queue, Work::Job(waits, job));
}

/// Runs every held piece of work whose queue is free and whose events have come.
pub(in crate::apple::graphics::metal) fn run_ready() {
    loop {
        let next = {
            let mut guard = scheduler();
            guard.as_mut().and_then(|state| {
                let (&queue, _) = state
                    .held
                    .iter()
                    .find(|(&queue, list)| !state.busy.contains(&queue) && list.front().is_some_and(Work::ready))?;
                let work = state.held.get_mut(&queue)?.pop_front()?;
                if state.held.get(&queue).is_some_and(VecDeque::is_empty) {
                    state.held.remove(&queue);
                }
                state.busy.insert(queue);
                Some((BusyGuard(queue), work))
            })
        };
        let Some((claim, work)) = next else { break };
        work.run();
        drop(claim);
    }
}

/// Wakes those who wait for a buffer to finish.
pub(in crate::apple::graphics::metal) fn finished() {
    drop(FINISHED.lock().unwrap_or_else(PoisonError::into_inner));
    FINISHED_SIGNAL.notify_all();
}

/// Blocks until `done` answers yes; `finished` wakes those waiting.
pub(super) fn wait_until(done: impl Fn() -> bool) {
    let guard = FINISHED.lock().unwrap_or_else(PoisonError::into_inner);
    drop(FINISHED_SIGNAL.wait_while(guard, |_: &mut ()| !done()));
}

/// Blocks until a committed buffer has run, be it held back or run by another thread right now.
pub(in crate::apple::graphics::metal) fn wait_for(buffer: Id) {
    // Its own thread would wait for itself.
    if running().contains(&(buffer, thread::current().id())) {
        return;
    }
    wait_until(|| commands::handed_over(buffer) && !running().iter().any(|&(own, _)| own == buffer));
}

/// Blocks until a committed buffer counts as scheduled.
pub(in crate::apple::graphics::metal) fn wait_scheduled(buffer: Id) {
    if running().contains(&(buffer, thread::current().id())) {
        return;
    }
    wait_until(|| commands::is_scheduled(buffer));
}

/// An error whose user info lists what each encoder of the buffer was.
pub(in crate::apple::graphics::metal) fn error_with_encoders(
    domain: &str,
    code: isize,
    description: &str,
    encoders: &[String],
) -> Id {
    let infos: Vec<Id> = encoders
        .iter()
        .map(|label| {
            let info = alloc_tracked("MTLCommandBufferEncoderInfo");
            let text = string::make(label);
            properties::property_set_object(info, "label", text);
            counted::release(text);
            let signposts = collections::array_from(&[]);
            properties::property_set_object(info, "debugSignposts", signposts);
            counted::release(signposts);
            counted::autorelease(info)
        })
        .collect();
    let keys = [
        string::hand_out("NSLocalizedDescription"),
        string::hand_out("MTLCommandBufferEncoderInfoErrorKey"),
    ];
    let user_info = collections::dictionary_from(&[
        (keys[0], string::hand_out(description)),
        (keys[1], collections::array_autoreleased(&infos)),
    ]);
    runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[string::hand_out(domain), code as usize, user_info],
    )
}
