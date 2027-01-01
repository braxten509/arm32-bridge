//! Where an `NSURLConnection` tells its news: on which run loops and modes, or on which queue.
//!
//! Guarantees one in-flight callback per connection (even when scheduled on a concurrent
//! `NSOperationQueue`), bounds queued streaming chunks with backpressure, and wakes blocked
//! producers immediately when the connection cancels or finishes.
//!
//! Used by `super::connection`. Uses `super::session_control::TaskGate`,
//! `crate::apple::core_data::run_loop`, and operation queues.
//!
//! Main parts, in order: `Held`, `Destination` and the table of connections, starting and finishing,
//! the game's own scheduling methods, and single-drain `deliver` / `deliver_bounded`.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use super::session_control::TaskGate;
use crate::apple::core_data::{run_loop, string};
use crate::apple::services::network::support::allocate_closure_block;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_release, BlockHeader};

type Work = Box<dyn FnOnce() + Send>;
type Table = HashMap<Id, State>;

/// Bounds unread streamed chunks queued for one `NSURLConnection` (~1 MB at 64 KB each).
const MAX_PENDING_WORK: usize = 16;

pub(super) struct Held(pub(super) Id);

impl Held {
    pub(super) fn new(object: Id) -> Self {
        counted::retain(object);
        Self(object)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        counted::release(self.0);
    }
}

#[derive(Clone)]
enum Destination {
    Operation(Arc<Held>),
    RunLoop(Id, String),
}

struct State {
    destinations: Vec<Destination>,
    explicitly_scheduled: bool,
    started: bool,
    scheduled: bool,
    running: bool,
    pending: VecDeque<Work>,
    gate: Arc<TaskGate>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            destinations: Vec::new(),
            explicitly_scheduled: false,
            started: false,
            scheduled: false,
            running: false,
            pending: VecDeque::new(),
            gate: TaskGate::new(),
        }
    }
}

static CONNECTIONS: Mutex<Option<Table>> = Mutex::new(None);
static DRAINED: Condvar = Condvar::new();

fn table() -> MutexGuard<'static, Option<Table>> {
    CONNECTIONS.lock().unwrap_or_else(|closed| closed.into_inner())
}

fn edit<T>(connection: Id, change: impl FnOnce(&mut State) -> T) -> T {
    change(table().get_or_insert_with(HashMap::new).entry(connection).or_default())
}

pub(super) fn start(connection: Id) -> bool {
    let current = runtime::send(runtime::class_named("NSRunLoop"), "currentRunLoop", &[]);
    edit(connection, |state| {
        if state.started {
            return false;
        }
        state.started = true;
        if !state.explicitly_scheduled {
            state
                .destinations
                .push(Destination::RunLoop(current, "kCFRunLoopDefaultMode".into()));
        }
        true
    })
}

/// Returns the connection's cancellation gate so live transfers can wake immediately on cancel.
pub(super) fn gate(connection: Id) -> Arc<TaskGate> {
    edit(connection, |state| state.gate.clone())
}

pub(super) fn finish(connection: Id) {
    let old = table().as_mut().and_then(|all| all.remove(&connection));
    if let Some(state) = &old {
        state.gate.cancel(false);
    }
    DRAINED.notify_all();
    drop(old);
}

pub(super) extern "C" fn add(connection: Id, _: Sel, target: Id, mode: Id) {
    let mode = string::get(mode);
    let destination = Destination::RunLoop(target, mode);
    let should_post = edit(connection, |state| {
        state.explicitly_scheduled = true;
        if !state.destinations.iter().any(|route| same(route, &destination)) {
            state.destinations.push(destination.clone());
        }
        if !state.pending.is_empty() && !state.running {
            state.scheduled = true;
            true
        } else {
            false
        }
    });
    if should_post {
        post(connection, destination);
    }
}

pub(super) extern "C" fn remove(connection: Id, _: Sel, target: Id, mode: Id) {
    let destination = Destination::RunLoop(target, string::get(mode));
    edit(connection, |state| {
        state.destinations.retain(|route| !same(route, &destination))
    });
}

pub(super) extern "C" fn set_queue(connection: Id, _: Sel, queue: Id) {
    let replacement = if queue == 0 {
        None
    } else {
        Some(Destination::Operation(Arc::new(Held::new(queue))))
    };
    let (previous, should_post) = edit(connection, |state| {
        state.explicitly_scheduled = replacement.is_some();
        let destinations = replacement.iter().cloned().collect();
        let previous = std::mem::replace(&mut state.destinations, destinations);
        let should_post = replacement.is_some() && !state.pending.is_empty() && !state.running;
        if should_post {
            state.scheduled = true;
        }
        (previous, should_post)
    });
    drop(previous);
    if let Some(destination) = replacement.filter(|_| should_post) {
        post(connection, destination);
    }
}

fn same(first: &Destination, second: &Destination) -> bool {
    match (first, second) {
        (Destination::Operation(first), Destination::Operation(second)) => Arc::ptr_eq(first, second),
        (Destination::RunLoop(first, mode), Destination::RunLoop(second, other)) => first == second && mode == other,
        _ => false,
    }
}

pub(super) fn deliver(connection: Id, work: impl FnOnce() + Send + 'static) {
    let destinations = {
        let mut locked = table();
        let Some(state) = locked.as_mut().and_then(|all| all.get_mut(&connection)) else {
            return;
        };
        state.pending.push_back(Box::new(work));
        take_drain_destinations(state)
    };
    for destination in destinations {
        post(connection, destination);
    }
}

/// Enqueues one chunk callback with bounded backpressure; returns `false` if cancelled/finished.
pub(super) fn deliver_bounded(connection: Id, work: impl FnOnce() + Send + 'static) -> bool {
    let mut locked = table();
    loop {
        let Some(state) = locked.as_mut().and_then(|all| all.get_mut(&connection)) else {
            return false;
        };
        if state.pending.len() < MAX_PENDING_WORK {
            state.pending.push_back(Box::new(work));
            let destinations = take_drain_destinations(state);
            drop(locked);
            for destination in destinations {
                post(connection, destination);
            }
            return true;
        }
        locked = DRAINED.wait(locked).unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

fn take_drain_destinations(state: &mut State) -> Vec<Destination> {
    if state.running || state.scheduled || state.destinations.is_empty() {
        return Vec::new();
    }
    state.scheduled = true;
    state.destinations.clone()
}

fn post(connection: Id, destination: Destination) {
    let object = Held::new(connection);
    let route = destination.clone();
    let work = move || {
        let next = {
            let mut locked = table();
            let Some(state) = locked.as_mut().and_then(|all| all.get_mut(&object.0)) else {
                drop(locked);
                drop(object);
                return;
            };
            if state.running || !state.destinations.iter().any(|other| same(other, &route)) {
                drop(locked);
                drop(object);
                return;
            }
            match state.pending.pop_front() {
                Some(work) => {
                    state.scheduled = false;
                    state.running = true;
                    DRAINED.notify_all();
                    Some(work)
                }
                None => {
                    state.scheduled = false;
                    None
                }
            }
        };
        if let Some(work) = next {
            work();
            let follow_up = {
                let mut locked = table();
                if let Some(state) = locked.as_mut().and_then(|all| all.get_mut(&object.0)) {
                    state.running = false;
                    if !state.pending.is_empty() {
                        take_drain_destinations(state)
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                }
            };
            for destination in follow_up {
                post(object.0, destination);
            }
        }
        drop(object);
    };
    match destination {
        Destination::Operation(queue) => on_queue(queue.0, work),
        Destination::RunLoop(target, mode) => {
            run_loop::post_to_object(target, run_loop::Work::Source(vec![mode], Box::new(work)))
        }
    }
}

pub(super) fn on_queue(queue: Id, work: impl FnOnce() + Send + 'static) {
    if queue == 0 {
        run_loop::post(run_loop::Work::Queue(Box::new(work)));
    } else {
        let block = allocate_closure_block(Box::new(work));
        if block != 0 {
            runtime::send(queue, "addOperationWithBlock:", &[block]);
            block_release(block as *mut BlockHeader);
        }
    }
}
