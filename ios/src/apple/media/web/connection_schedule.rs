//! Where an `NSURLConnection` tells its news: on which run loops and modes, or on which queue.
//!
//! Used by `super::connection`. Uses `crate::apple::core_data::run_loop` and operation queues.
//!
//! Main parts, in order: `Held` (keeps an object), `Destination` and the table of connections, starting
//! and finishing, the game's own scheduling methods, and `deliver`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::apple::core_data::{run_loop, string};
use crate::apple::services::network::support::allocate_closure_block;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_release, BlockHeader};

type Work = Box<dyn FnOnce() + Send>;
type Table = HashMap<Id, State>;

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

#[derive(Default)]
struct State {
    destinations: Vec<Destination>,
    explicitly_scheduled: bool,
    started: bool,
    pending: Option<Work>,
}

static CONNECTIONS: Mutex<Option<Table>> = Mutex::new(None);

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

pub(super) fn finish(connection: Id) {
    let old = table().as_mut().and_then(|all| all.remove(&connection));
    drop(old);
}

pub(super) extern "C" fn add(connection: Id, _: Sel, target: Id, mode: Id) {
    let mode = string::get(mode);
    let destination = Destination::RunLoop(target, mode);
    let ready = edit(connection, |state| {
        state.explicitly_scheduled = true;
        if !state.destinations.iter().any(|route| same(route, &destination)) {
            state.destinations.push(destination.clone());
        }
        state.pending.is_some()
    });
    if ready {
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
    let (previous, ready) = edit(connection, |state| {
        state.explicitly_scheduled = replacement.is_some();
        let destinations = replacement.iter().cloned().collect();
        (
            std::mem::replace(&mut state.destinations, destinations),
            state.pending.is_some(),
        )
    });
    drop(previous);
    if let Some(destination) = replacement.filter(|_| ready) {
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
        state.pending = Some(Box::new(work));
        state.destinations.clone()
    };
    for destination in destinations {
        post(connection, destination);
    }
}

fn post(connection: Id, destination: Destination) {
    let object = Held::new(connection);
    let route = destination.clone();
    let work = move || {
        let work = table().as_mut().and_then(|all| {
            let state = all.get_mut(&object.0)?;
            state
                .destinations
                .iter()
                .any(|other| same(other, &route))
                .then(|| state.pending.take())
                .flatten()
        });
        if let Some(work) = work {
            work();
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
