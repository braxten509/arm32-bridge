//! Command buffers that wait for an event: held back in their queue's order and run once it has come.
//!
//! Used by `super::super::{commands, events}` and `super::fourth`. Uses `commands` (running),
//! `events` (values), `shared` and `core_data`.
//!
//! Main parts, in order: the held buffers, `submit`, `run_ready`, waiting for one to finish, and the
//! error that tells what each encoder did.

use std::collections::{HashMap, VecDeque};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};

use super::super::{alloc_tracked, commands, constants, events};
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

static HELD: Mutex<Option<HashMap<Id, VecDeque<Work>>>> = Mutex::new(None);
/// The buffers being run, and the thread that runs each.
static RUNNING: Mutex<Vec<(Id, ThreadId)>> = Mutex::new(Vec::new());
static FINISHED: Mutex<()> = Mutex::new(());
static FINISHED_SIGNAL: Condvar = Condvar::new();

fn held() -> MutexGuard<'static, Option<HashMap<Id, VecDeque<Work>>>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

fn running() -> MutexGuard<'static, Vec<(Id, ThreadId)>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs a committed buffer and then wakes those who wait for it.
fn run_buffer(buffer: Id) {
    running().push((buffer, thread::current().id()));
    commands::run_committed(buffer);
    running().retain(|&(own, _)| own != buffer);
    finished();
}

/// Whether the queue has work that must run before anything given now.
fn is_behind(queue: Id) -> bool {
    held()
        .as_ref()
        .and_then(|all| all.get(&queue))
        .is_some_and(|list| !list.is_empty())
}

fn push(queue: Id, work: Work) {
    held()
        .get_or_insert_with(HashMap::new)
        .entry(queue)
        .or_default()
        .push_back(work);
    run_ready();
}

/// Runs a committed buffer now, or once the events it waits for have come.
pub(in crate::apple::graphics::metal) fn submit(queue: Id, buffer: Id, waits: Vec<(Id, u64)>) {
    let ready = waits.iter().all(|&(event, value)| events::reached(event, value));
    if ready && !is_behind(queue) {
        run_buffer(buffer);
        return;
    }
    let waits = waits
        .into_iter()
        .map(|(event, value)| (counted::retain(event), value))
        .collect();
    push(queue, Work::Buffer(counted::retain(buffer), waits));
}

/// Runs a job of a queue's own (not a command buffer) in the queue's order.
pub(in crate::apple::graphics::metal) fn submit_job(queue: Id, waits: Vec<(Id, u64)>, job: Box<dyn FnOnce() + Send>) {
    let ready = waits.iter().all(|&(event, value)| events::reached(event, value));
    if ready && !is_behind(queue) {
        job();
        return;
    }
    let waits = waits
        .into_iter()
        .map(|(event, value)| (counted::retain(event), value))
        .collect();
    push(queue, Work::Job(waits, job));
}

/// Runs every held piece of work whose events have come.
pub(in crate::apple::graphics::metal) fn run_ready() {
    loop {
        let next = held().as_mut().and_then(|all| {
            let list = all.values_mut().find(|list| list.front().is_some_and(Work::ready))?;
            list.pop_front()
        });
        let Some(work) = next else { break };
        work.run();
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
    let unfinished = constants::COMMAND_STATUS_COMMITTED..constants::COMMAND_STATUS_COMPLETED;
    wait_until(|| {
        !unfinished.contains(&commands::status_of(buffer)) && !running().iter().any(|&(own, _)| own == buffer)
    });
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
