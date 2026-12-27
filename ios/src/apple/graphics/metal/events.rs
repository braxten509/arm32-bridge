//! `MTLEvent` and `MTLSharedEvent`: numbers the graphics chip and the game tell each other with.
//!
//! Games learn from a shared event that the chip has reached a point: by asking for its value, by
//! waiting for it, or through a block a listener calls on its own queue. Values only ever rise.
//!
//! Used by `super::{commands, device, mod}`. Uses `super::alloc_tracked`, `crate::apple::shared`
//! (`counted`, `done_blocks`, `object`, `properties`) and `crate::apple_system::mach` (queues, blocks).
//!
//! Main parts, in order: `register`, the makers, `signal`, the methods of an event, and those of a
//! listener. A command buffer that waits for an event is held back by `newer::waiting`.

use std::collections::HashMap;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::{alloc_tracked, define_metal_class, newer::waiting};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, dispatch_queue_create, BlockHeader};

const LISTENER: &str = "MTLSharedEventListener";
const HANDLE: &str = "MTLSharedEventHandle";
const QUEUE_KEY: &str = "eventQueue";
const EVENT_KEY: &str = "handleEvent";
const OBJECT_SIZE: usize = 8;

/// A block that comes once the event has reached `value`.
struct Note {
    value: u64,
    queue: Id,
    block: usize,
}

#[derive(Default)]
struct Shared {
    value: u64,
    notes: Vec<Note>,
}

type Events = Option<HashMap<Id, Shared>>;

static EVENTS: Mutex<Events> = Mutex::new(None);
static RISEN: Condvar = Condvar::new();

define_property!(event_device, set_event_device, "device", id, 0);
define_property!(event_label, set_event_label, "label", copy, 0);

pub(super) fn register() {
    let event = define_metal_class("MTLEvent", "NSObject", &["MTLEvent"]);
    methods(
        event,
        &[
            ("device", event_device as usize),
            ("label", event_label as usize),
            ("setLabel:", set_event_label as usize),
        ],
    );
    let shared_event = define_metal_class("MTLSharedEvent", "MTLEvent", &["MTLSharedEvent"]);
    methods(
        shared_event,
        &[
            ("signaledValue", signaled_value as usize),
            ("setSignaledValue:", set_signaled_value as usize),
            ("notifyListener:atValue:block:", notify_listener as usize),
            ("waitUntilSignaledValue:timeoutMS:", wait_until_signaled as usize),
            ("newSharedEventHandle", new_handle as usize),
        ],
    );
    let listener = define_class(LISTENER, "NSObject", OBJECT_SIZE);
    class_methods(listener, &[("sharedListener", shared_listener as usize)]);
    methods(
        listener,
        &[
            ("init", listener_init as usize),
            ("initWithDispatchQueue:", listener_init_with_queue as usize),
            ("dispatchQueue", listener_queue as usize),
        ],
    );
    methods(
        define_class(HANDLE, "NSObject", OBJECT_SIZE),
        &[("label", handle_label as usize)],
    );
}

pub(super) fn make_event(device: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLEvent"));
    set_event_device(object, 0, device);
    keep_value(object);
    object
}

/// Gives a new event its value, and forgets it when the event ends.
fn keep_value(object: Id) {
    events()
        .get_or_insert_with(HashMap::new)
        .insert(object, Shared::default());
    counted::track(object, |dead| {
        let gone = events().as_mut().and_then(|all| all.remove(&dead));
        gone.into_iter().flat_map(|event| event.notes).for_each(forget);
    });
}

/// Whether an event is at `value` or beyond; anything that is no event counts as there.
pub(super) fn reached(event: Id, value: u64) -> bool {
    events()
        .as_ref()
        .and_then(|all| all.get(&event))
        .is_none_or(|shared| shared.value >= value)
}

pub(super) fn make_shared_event(device: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLSharedEvent"));
    set_event_device(object, 0, device);
    keep_value(object);
    object
}

/// The event a handle stands for, with a reference for the caller.
pub(super) fn event_of_handle(handle: Id) -> Id {
    match property_get(handle, EVENT_KEY).unwrap_or(0) as Id {
        0 => 0,
        event => counted::retain(event),
    }
}

/// Raises `event` to `value`, wakes those who wait for it and has its blocks called.
pub(super) fn signal(event: Id, value: u64) {
    let due = {
        let mut events = events();
        let Some(shared) = events.as_mut().and_then(|all| all.get_mut(&event)) else {
            return;
        };
        shared.value = shared.value.max(value);
        take_due(shared)
    };
    RISEN.notify_all();
    due.into_iter().for_each(|note| call(event, note));
    waiting::run_ready();
}

fn take_due(shared: &mut Shared) -> Vec<Note> {
    let reached = shared.value;
    let (mut due, left): (Vec<Note>, Vec<Note>) = std::mem::take(&mut shared.notes)
        .into_iter()
        .partition(|note| note.value <= reached);
    shared.notes = left;
    due.sort_by_key(|note| note.value);
    due
}

fn call(event: Id, note: Note) {
    counted::retain(event);
    let queue = note.queue;
    done_blocks::run(queue, move || {
        let invoke = unsafe { (*(note.block as *const BlockHeader)).invoke };
        let invoke: extern "C" fn(usize, Id, u64) = unsafe { std::mem::transmute(invoke) };
        invoke(note.block, event, note.value);
        forget(note);
        counted::release(event);
    });
}

fn forget(note: Note) {
    block_release(note.block as *mut BlockHeader);
    if note.queue != 0 {
        counted::release(note.queue);
    }
}

fn events() -> MutexGuard<'static, Events> {
    EVENTS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn value_of(events: &Events, event: Id) -> u64 {
    events
        .as_ref()
        .and_then(|all| all.get(&event))
        .map_or(0, |shared| shared.value)
}

// ----- Events -----

extern "C" fn signaled_value(this: Id, _: Sel) -> u64 {
    value_of(&events(), this)
}

extern "C" fn set_signaled_value(this: Id, _: Sel, value: u64) {
    signal(this, value);
}

extern "C" fn notify_listener(this: Id, _: Sel, listener: Id, value: u64, block: usize) {
    let block = block_copy(block as *mut BlockHeader) as usize;
    if block == 0 {
        return;
    }
    let queue = listener_queue(listener, 0);
    if queue != 0 {
        counted::retain(queue);
    }
    let note = Note { value, queue, block };
    let late = match events().as_mut().and_then(|all| all.get_mut(&this)) {
        Some(shared) if shared.value < value => {
            shared.notes.push(note);
            None
        }
        _ => Some(note),
    };
    if let Some(note) = late {
        call(this, note);
    }
}

extern "C" fn wait_until_signaled(this: Id, _: Sel, value: u64, milliseconds: u64) -> bool {
    let limit = Duration::from_millis(milliseconds);
    let (events, _) = RISEN
        .wait_timeout_while(events(), limit, |events| value_of(events, this) < value)
        .unwrap_or_else(PoisonError::into_inner);
    value_of(&events, this) >= value
}

extern "C" fn new_handle(this: Id, _: Sel) -> Id {
    let handle = alloc_tracked(HANDLE);
    property_set_object(handle, EVENT_KEY, this);
    handle
}

extern "C" fn handle_label(this: Id, _: Sel) -> Id {
    match property_get(this, EVENT_KEY).unwrap_or(0) as Id {
        0 => 0,
        event => event_label(event, 0),
    }
}

// ----- Listeners -----

extern "C" fn listener_init(this: Id, selector: Sel) -> Id {
    let queue = dispatch_queue_create(c"com.apple.Metal.SharedEventListener".as_ptr() as usize, 0);
    let made = listener_init_with_queue(this, selector, queue);
    counted::release(queue);
    made
}

extern "C" fn listener_init_with_queue(this: Id, _: Sel, queue: Id) -> Id {
    if this != 0 {
        if !counted::is_tracked(this) {
            counted::track(this, |_| {});
        }
        property_set_object(this, QUEUE_KEY, queue);
    }
    this
}

extern "C" fn listener_queue(this: Id, _: Sel) -> Id {
    property_get(this, QUEUE_KEY).unwrap_or(0) as Id
}

extern "C" fn shared_listener(class: Class, _: Sel) -> Id {
    static ONE: std::sync::OnceLock<Id> = std::sync::OnceLock::new();
    *ONE.get_or_init(|| runtime::send(runtime::send(class, "alloc", &[]), "init", &[]))
}
