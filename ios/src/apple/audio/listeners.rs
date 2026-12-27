//! Listeners to audio unit settings: controls that hear when a parameter or property changes.
//!
//! Used by `crate::apple::register`. Uses the run loop, `dispatch_async_f` and the AudioUnit
//! parameter calls by name, and `crate::apple_system::mach` for blocks.
//!
//! Main parts, in order: the C records, a listener, `register`, making and removing listeners,
//! what they listen to, and telling them.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::run_loop;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::{self, Registry};

/// `kAudioUnitErr_InvalidParameter`.
const WRONG_PARAMETER: i32 = -10878;
/// `kAUParameterListener_AnyParameter`.
const ANY_PARAMETER: u32 = 0xFFFF_FFFF;
/// `AudioUnitEventType`: a parameter's value, a gesture's start or end, a property.
const VALUE_CHANGE: u32 = 0;
const PROPERTY_CHANGE: u32 = 3;

/// `AudioUnitParameter` and, with the same layout, `AudioUnitProperty`.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    unit: usize,
    number: u32,
    scope: u32,
    element: u32,
}

/// `AudioUnitEvent`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Event {
    kind: u32,
    target: Target,
}

type ParameterProc = extern "C" fn(usize, usize, *const Target, f32);
type EventProc = extern "C" fn(usize, usize, *const Event, u64, f32);

/// How a listener is told: a C function or a block, for parameters or for events.
#[derive(Clone, Copy)]
enum Ear {
    Parameter(ParameterProc, usize),
    ParameterBlock(usize),
    Events(EventProc, usize),
    EventBlock(usize),
}

/// Where a listener is told.
#[derive(Clone, Copy)]
enum Place {
    /// A run loop; zero is the main one.
    Loop(Id),
    Queue(usize),
}

struct Listener {
    ear: Ear,
    place: Place,
    /// What it listens to, and the object it named for each.
    wanted: Vec<(u32, Target, usize)>,
}

static LISTENERS: Mutex<Option<HashMap<usize, Listener>>> = Mutex::new(None);

fn listeners() -> MutexGuard<'static, Option<HashMap<usize, Listener>>> {
    LISTENERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Registers the listener functions.
pub fn register(registry: &mut Registry) {
    for (name, function) in [
        ("AUListenerCreate", create_parameter as usize),
        ("AUListenerCreateWithDispatchQueue", create_parameter_block as usize),
        ("AUEventListenerCreate", create_event as usize),
        ("AUEventListenerCreateWithDispatchQueue", create_event_block as usize),
        ("AUListenerDispose", dispose as usize),
        ("AUListenerAddParameter", add_parameter as usize),
        ("AUListenerRemoveParameter", remove_parameter as usize),
        ("AUEventListenerAddEventType", add_event as usize),
        ("AUEventListenerRemoveEventType", remove_event as usize),
        ("AUParameterListenerNotify", parameter_notify as usize),
        ("AUEventListenerNotify", event_notify as usize),
        ("AUParameterSet", parameter_set as usize),
    ] {
        registry.function(name, function);
    }
}

unsafe fn add_listener(ear: Ear, place: Place, out: *mut usize) -> i32 {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0x4155_0000);
    if out.is_null() {
        return WRONG_PARAMETER;
    }
    let token = NEXT.fetch_add(16, std::sync::atomic::Ordering::Relaxed);
    let listener = Listener {
        ear,
        place,
        wanted: Vec::new(),
    };
    listeners().get_or_insert_with(HashMap::new).insert(token, listener);
    *out = token;
    0
}

unsafe extern "C" fn create_parameter(
    function: Option<ParameterProc>,
    context: usize,
    loop_of: Id,
    _mode: Id,
    _interval: f32,
    out: *mut usize,
) -> i32 {
    match function {
        Some(function) => add_listener(Ear::Parameter(function, context), Place::Loop(loop_of), out),
        None => WRONG_PARAMETER,
    }
}

unsafe extern "C" fn create_event(
    function: Option<EventProc>,
    context: usize,
    loop_of: Id,
    _mode: Id,
    _interval: f32,
    _granularity: f32,
    out: *mut usize,
) -> i32 {
    match function {
        Some(function) => add_listener(Ear::Events(function, context), Place::Loop(loop_of), out),
        None => WRONG_PARAMETER,
    }
}

unsafe fn create_with_block(out: *mut usize, queue: usize, block: usize, ear: fn(usize) -> Ear) -> i32 {
    let copied = block_copy(block as *mut BlockHeader) as usize;
    if copied == 0 {
        return WRONG_PARAMETER;
    }
    let status = add_listener(ear(copied), Place::Queue(queue), out);
    if status != 0 {
        block_release(copied as *mut BlockHeader);
    }
    status
}

unsafe extern "C" fn create_parameter_block(out: *mut usize, _interval: f32, queue: usize, block: usize) -> i32 {
    create_with_block(out, queue, block, Ear::ParameterBlock)
}

unsafe extern "C" fn create_event_block(
    out: *mut usize,
    _interval: f32,
    _granularity: f32,
    queue: usize,
    block: usize,
) -> i32 {
    create_with_block(out, queue, block, Ear::EventBlock)
}

extern "C" fn dispose(listener: usize) -> i32 {
    let gone = listeners().as_mut().and_then(|all| all.remove(&listener));
    match gone {
        Some(Listener {
            ear: Ear::ParameterBlock(block) | Ear::EventBlock(block),
            ..
        }) => {
            block_release(block as *mut BlockHeader);
            0
        }
        Some(_) => 0,
        None => WRONG_PARAMETER,
    }
}

/// Changes what `listener` listens to.
fn listen(listener: usize, work: impl FnOnce(&mut Vec<(u32, Target, usize)>)) -> i32 {
    match listeners().as_mut().and_then(|all| all.get_mut(&listener)) {
        Some(found) => {
            work(&mut found.wanted);
            0
        }
        None => WRONG_PARAMETER,
    }
}

unsafe extern "C" fn add_parameter(listener: usize, object: usize, parameter: *const Target) -> i32 {
    let Some(&target) = parameter.as_ref() else {
        return WRONG_PARAMETER;
    };
    listen(listener, |wanted| wanted.push((VALUE_CHANGE, target, object)))
}

unsafe extern "C" fn remove_parameter(listener: usize, object: usize, parameter: *const Target) -> i32 {
    let Some(&target) = parameter.as_ref() else {
        return WRONG_PARAMETER;
    };
    listen(listener, |wanted| {
        wanted.retain(|&(kind, found, named)| !(kind == VALUE_CHANGE && found == target && named == object));
    })
}

unsafe extern "C" fn add_event(listener: usize, object: usize, event: *const Event) -> i32 {
    let Some(&event) = event.as_ref().filter(|event| event.kind <= PROPERTY_CHANGE) else {
        return WRONG_PARAMETER;
    };
    listen(listener, |wanted| wanted.push((event.kind, event.target, object)))
}

unsafe extern "C" fn remove_event(listener: usize, object: usize, event: *const Event) -> i32 {
    let Some(&event) = event.as_ref() else {
        return WRONG_PARAMETER;
    };
    listen(listener, |wanted| {
        wanted.retain(|&(kind, found, named)| !(kind == event.kind && found == event.target && named == object));
    })
}

/// Runs `work` where the listener asked to be told.
fn send_to(place: Place, work: Box<dyn FnOnce() + Send>) {
    match place {
        Place::Loop(0) => run_loop::post(run_loop::Work::Native(work)),
        Place::Loop(found) => run_loop::post_to_object(found, run_loop::Work::Native(work)),
        Place::Queue(queue) => {
            let Some((address, _)) = symbols::lookup("dispatch_async_f") else {
                return;
            };
            type Job = Box<dyn FnOnce() + Send>;
            extern "C" fn run(context: usize) {
                let job = unsafe { Box::from_raw(context as *mut Job) };
                job();
            }
            let send: extern "C" fn(usize, usize, extern "C" fn(usize)) = unsafe { std::mem::transmute(address) };
            send(queue, Box::into_raw(Box::new(work)) as usize, run);
        }
    }
}

/// Tells every listener to this kind of change of `target`, except the one that made it.
fn tell(sender: usize, kind: u32, target: Target, value: f32) {
    let heard: Vec<(Ear, Place, usize)> = listeners()
        .iter()
        .flatten()
        .filter(|&(&token, _)| token != sender)
        .filter_map(|(_, listener)| {
            let matches = |&&(wanted_kind, wanted, _): &&(u32, Target, usize)| {
                wanted_kind == kind
                    && wanted.unit == target.unit
                    && (wanted.number == ANY_PARAMETER || wanted == target)
            };
            let &(_, _, object) = listener.wanted.iter().find(matches)?;
            // Held until the call has run, as the listener may be disposed of meanwhile.
            let ear = match listener.ear {
                Ear::ParameterBlock(block) => Ear::ParameterBlock(block_copy(block as *mut BlockHeader) as usize),
                Ear::EventBlock(block) => Ear::EventBlock(block_copy(block as *mut BlockHeader) as usize),
                other => other,
            };
            Some((ear, listener.place, object))
        })
        .collect();
    for (ear, place, object) in heard {
        send_to(
            place,
            Box::new(move || call(ear, object, Event { kind, target }, value)),
        );
    }
}

fn call(ear: Ear, object: usize, event: Event, value: f32) {
    let now = crate::apple_system::mach::now_nanos();
    match ear {
        Ear::Parameter(function, context) => function(context, object, &event.target, value),
        Ear::Events(function, context) => function(context, object, &event, now, value),
        Ear::ParameterBlock(block) => {
            let header = block as *const BlockHeader;
            let run: extern "C" fn(usize, usize, *const Target, f32) = unsafe { std::mem::transmute((*header).invoke) };
            run(block, object, &event.target, value);
            block_release(block as *mut BlockHeader);
        }
        Ear::EventBlock(block) => {
            let header = block as *const BlockHeader;
            let run: extern "C" fn(usize, usize, *const Event, u64, f32) =
                unsafe { std::mem::transmute((*header).invoke) };
            run(block, object, &event, now, value);
            block_release(block as *mut BlockHeader);
        }
    }
}

/// The parameter's present value, asked of the unit.
fn value_of(target: Target) -> f32 {
    let mut value = 0.0;
    if let Some((address, _)) = symbols::lookup("AudioUnitGetParameter") {
        let get: extern "C" fn(usize, u32, u32, u32, *mut f32) -> i32 = unsafe { std::mem::transmute(address) };
        get(target.unit, target.number, target.scope, target.element, &mut value);
    }
    value
}

unsafe extern "C" fn parameter_notify(sender: usize, _object: usize, parameter: *const Target) -> i32 {
    let Some(&target) = parameter.as_ref() else {
        return WRONG_PARAMETER;
    };
    tell(sender, VALUE_CHANGE, target, value_of(target));
    0
}

unsafe extern "C" fn event_notify(sender: usize, _object: usize, event: *const Event) -> i32 {
    let Some(&event) = event.as_ref() else {
        return WRONG_PARAMETER;
    };
    let value = if event.kind == VALUE_CHANGE {
        value_of(event.target)
    } else {
        0.0
    };
    tell(sender, event.kind, event.target, value);
    0
}

/// Sets the unit's parameter and tells the other listeners.
unsafe extern "C" fn parameter_set(
    sender: usize,
    _object: usize,
    parameter: *const Target,
    value: f32,
    frames: u32,
) -> i32 {
    let (Some(&target), Some((address, _))) = (parameter.as_ref(), symbols::lookup("AudioUnitSetParameter")) else {
        return WRONG_PARAMETER;
    };
    let set: extern "C" fn(usize, u32, u32, u32, f32, u32) -> i32 = std::mem::transmute(address);
    let status = set(target.unit, target.number, target.scope, target.element, value, frames);
    if status == 0 {
        tell(sender, VALUE_CHANGE, target, value);
    }
    status
}
