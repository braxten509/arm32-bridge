//! Dispatch sources: every source type's state, handlers, delivery order, suspension and cancelling.
//!
//! Used by `super::timers` (timer settings and `dispatch_suspend`/`resume`), `super::source_monitors`
//! (which watches the outside world), `super::mach` (retargeting) and `raise`. Uses `super::mach` for
//! queues and blocks and `crate::apple::shared::counted` for the source objects.
//!
//! One runner block serves a source: each run does one thing (registration handler, cancel handler or
//! event handler), so the handlers never overlap and come in Apple's order.
//!
//! Main parts, in order: kinds and masks, `Source` and its state, `register`, the functions other
//! modules use, the C entry points, then delivery.

use super::mach::{self, object_classes, BlockHeader, ObjectKind};
use super::source_monitors;
use crate::apple::shared::counted;
use crate::loader::symbols::{leak, Registry};
use std::collections::HashMap;
use std::sync::{Condvar, Mutex, OnceLock};

const BLOCK_IS_GLOBAL: i32 = 1 << 28;
/// `DISPATCH_TIMER_STRICT | DISPATCH_TIMER_BACKGROUND`.
const TIMER_MASK: usize = 0x3;
/// `DISPATCH_PROC_EXIT`, `FORK`, `EXEC` and `SIGNAL`.
pub(super) const PROCESS_EXIT: usize = 0x8000_0000;
const PROCESS_SIGNAL: usize = 0x0800_0000;
const PROCESS_MASK: usize = PROCESS_EXIT | 0x4000_0000 | 0x2000_0000 | PROCESS_SIGNAL;
/// Every `DISPATCH_VNODE_*` bit.
const VNODE_MASK: usize = 0x17f;
/// `DISPATCH_MACH_SEND_DEAD`.
const MACH_SEND_MASK: usize = 0x1;
/// Every `DISPATCH_MEMORYPRESSURE_*` bit.
const MEMORY_PRESSURE_MASK: usize = 0x37;
/// Darwin's signal count: numbers below it are signals.
const APPLE_SIGNAL_COUNT: usize = 32;
/// Signals a source cannot take over: the program is in no state to go on (Darwin numbers).
const FATAL_SIGNALS: [i32; 8] = [4, 5, 6, 8, 9, 10, 11, 12];

/// What a source watches.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Timer,
    DataAdd,
    DataOr,
    DataReplace,
    Read,
    Write,
    Signal,
    Process,
    Vnode,
    MachSend,
    MachReceive,
    MemoryPressure,
}

/// Each kind with the name of its `DISPATCH_SOURCE_TYPE_*` symbol.
const KINDS: [(Kind, &str); 12] = [
    (Kind::Timer, "_dispatch_source_type_timer"),
    (Kind::DataAdd, "_dispatch_source_type_data_add"),
    (Kind::DataOr, "_dispatch_source_type_data_or"),
    (Kind::DataReplace, "_dispatch_source_type_data_replace"),
    (Kind::Read, "_dispatch_source_type_read"),
    (Kind::Write, "_dispatch_source_type_write"),
    (Kind::Signal, "_dispatch_source_type_signal"),
    (Kind::Process, "_dispatch_source_type_proc"),
    (Kind::Vnode, "_dispatch_source_type_vnode"),
    (Kind::MachSend, "_dispatch_source_type_mach_send"),
    (Kind::MachReceive, "_dispatch_source_type_mach_recv"),
    (Kind::MemoryPressure, "_dispatch_source_type_memorypressure"),
];

pub(super) struct Source {
    /// The object the game holds.
    object: usize,
    pub kind: Kind,
    pub handle: usize,
    pub mask: usize,
    pub state: Mutex<SourceState>,
    pub wake: Condvar,
    /// Our own block that does the source's next job on its queue.
    runner: usize,
}

pub(super) struct SourceState {
    /// Where handlers go (`dispatch_set_target_queue` on the source changes it); held.
    queue: usize,
    pub handler: usize,
    cancel_handler: usize,
    registration_handler: usize,
    /// Activated or resumed for the first time.
    active: bool,
    suspended: u32,
    /// Timers: next firing (monotonic nanoseconds); `None`: not set, or a one-shot that fired.
    pub next: Option<u64>,
    /// Timers: `None` fires once.
    pub interval: Option<u64>,
    /// What happened that no handler has seen yet.
    pub pending: Option<u64>,
    /// What the running handler sees from `dispatch_source_get_data`.
    data: u64,
    /// The runner was sent to the queue and has not finished.
    pub scheduled: bool,
    pub cancelled: bool,
    /// The handlers were let go after cancelling.
    cancel_done: bool,
    /// The game holds no reference any more.
    released: bool,
    /// The queue was let go and the finalizer sent.
    disposed: bool,
    /// The event a monitor thread sleeps on besides its descriptor (-1: none).
    pub wake_descriptor: i32,
}

/// The block sent to the queue: a global block (never copied) naming its source.
#[repr(C)]
struct RunnerBlock {
    header: BlockHeader,
    source: *const Source,
}

/// What one run of the runner does.
enum Step {
    Registration(usize),
    Cancel { cancel: usize, others: [usize; 2] },
    Event(usize),
    Nothing,
}

static TYPE_OBJECTS: OnceLock<[usize; KINDS.len()]> = OnceLock::new();
static SOURCES: Mutex<Option<HashMap<usize, &'static Source>>> = Mutex::new(None);

impl SourceState {
    /// Activated and not suspended.
    pub(super) fn runnable(&self) -> bool {
        self.active && self.suspended == 0
    }
}

/// Registers the source types and the `dispatch_source_*` functions.
pub(super) fn register(registry: &mut Registry) {
    for (index, (_, name)) in KINDS.iter().enumerate() {
        registry.data(name, type_objects()[index]);
    }
    registry.function("dispatch_source_create", dispatch_source_create as usize);
    registry.function(
        "dispatch_source_set_event_handler",
        dispatch_source_set_event_handler as usize,
    );
    registry.function(
        "dispatch_source_set_cancel_handler",
        dispatch_source_set_cancel_handler as usize,
    );
    registry.function(
        "dispatch_source_set_registration_handler",
        dispatch_source_set_registration_handler as usize,
    );
    registry.function("dispatch_source_set_event_handler_f", set_event_function as usize);
    registry.function("dispatch_source_set_cancel_handler_f", set_cancel_function as usize);
    registry.function(
        "dispatch_source_set_registration_handler_f",
        set_registration_function as usize,
    );
    registry.function("dispatch_source_cancel", dispatch_source_cancel as usize);
    registry.function("dispatch_source_testcancel", dispatch_source_testcancel as usize);
    registry.function("dispatch_source_get_data", dispatch_source_get_data as usize);
    registry.function("dispatch_source_get_handle", dispatch_source_get_handle as usize);
    registry.function("dispatch_source_get_mask", dispatch_source_get_mask as usize);
    registry.function("dispatch_source_merge_data", dispatch_source_merge_data as usize);
}

/// The object a game passes for a source type.
#[cfg(feature = "own_tests")]
pub(super) fn type_object(kind: Kind) -> usize {
    let index = KINDS.iter().position(|&(other, _)| other == kind).unwrap_or(0);
    type_objects()[index]
}

/// The source behind a source object.
pub(super) fn source_of(object: usize) -> Option<&'static Source> {
    SOURCES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|sources| sources.get(&object).copied())
}

/// Wakes the source's monitor thread after a change. Lock held.
pub(super) fn changed(source: &Source, state: &SourceState) {
    source.wake.notify_all();
    if state.wake_descriptor >= 0 {
        source_monitors::signal_event(state.wake_descriptor);
    }
}

/// Adds something that happened, the way the source's kind joins events.
pub(super) fn merge(source: &Source, state: &mut SourceState, value: u64) {
    state.pending = match source.kind {
        Kind::Timer | Kind::DataAdd | Kind::Signal => Some(state.pending.unwrap_or(0).wrapping_add(value)),
        Kind::DataOr | Kind::Vnode | Kind::Process => Some(state.pending.unwrap_or(0) | value),
        Kind::DataReplace => (value != 0).then_some(value),
        _ => Some(value),
    };
}

/// Sends the runner if the source has something to do and may do it. Lock held.
pub(super) fn schedule(source: &'static Source, state: &mut SourceState) {
    let wanted = (state.registration_handler != 0 && !state.cancelled)
        || (state.cancelled && !state.cancel_done)
        || (!state.cancelled && state.pending.is_some() && state.handler != 0);
    if wanted && state.runnable() && !state.scheduled {
        state.scheduled = true;
        mach::dispatch_async(state.queue, source.runner);
    }
}

pub(super) fn suspend(source: &'static Source) {
    let mut state = source.state.lock().unwrap();
    state.suspended += 1;
    changed(source, &state);
}

/// `dispatch_resume`: undoes a suspend, or activates a source never started.
pub(super) fn resume(source: &'static Source) {
    let mut state = source.state.lock().unwrap();
    if state.suspended > 0 {
        state.suspended -= 1;
        schedule(source, &mut state);
        changed(source, &state);
    } else if !state.active {
        drop(state);
        activate(source);
    } else {
        crate::log!("dispatch_resume on a source that wasn't suspended; ignored");
    }
}

/// Starts watching; does nothing for a source already active.
pub(super) fn activate(source: &'static Source) {
    let mut state = source.state.lock().unwrap();
    if std::mem::replace(&mut state.active, true) {
        return;
    }
    let cancelled = state.cancelled;
    drop(state);
    if !cancelled {
        source_monitors::start(source);
    }
    let mut state = source.state.lock().unwrap();
    schedule(source, &mut state);
    changed(source, &state);
}

/// `dispatch_set_target_queue` on a source. False: not one of our sources.
pub(crate) fn retarget(object: usize, queue: usize) -> bool {
    let Some(source) = source_of(object) else { return false };
    let queue = if queue == 0 {
        mach::dispatch_get_global_queue(0, 0)
    } else {
        queue
    };
    counted::retain(queue);
    let unused = {
        let mut state = source.state.lock().unwrap();
        if state.cancel_done {
            queue
        } else {
            std::mem::replace(&mut state.queue, queue)
        }
    };
    counted::release(unused);
    true
}

/// Tells signal sources about a signal the game raised; true if one of them took it.
pub(crate) fn signal_raised(signal: i32) -> bool {
    if FATAL_SIGNALS.contains(&signal) {
        return false;
    }
    let sources: Vec<&'static Source> = SOURCES
        .lock()
        .unwrap()
        .as_ref()
        .map_or_else(Vec::new, |sources| sources.values().copied().collect());
    let own_process = std::process::id() as usize;
    let mut taken = false;
    for source in sources {
        let value = match source.kind {
            Kind::Signal if source.handle == signal as usize => 1,
            Kind::Process if source.handle == own_process && source.mask & PROCESS_SIGNAL != 0 => PROCESS_SIGNAL as u64,
            _ => continue,
        };
        let mut state = source.state.lock().unwrap();
        if state.active && !state.cancelled {
            taken |= source.kind == Kind::Signal;
            merge(source, &mut state, value);
            schedule(source, &mut state);
        }
    }
    taken
}

pub(super) extern "C" fn dispatch_source_create(kind: usize, handle: usize, mask: usize, queue: usize) -> usize {
    let Some(kind) = type_objects()
        .iter()
        .position(|&object| object == kind)
        .map(|index| KINDS[index].0)
    else {
        crate::log!("dispatch_source_create: not a source type (answered NULL)");
        return 0;
    };
    let descriptor = handle <= i32::MAX as usize;
    let valid = match kind {
        Kind::Timer => mask & !TIMER_MASK == 0,
        Kind::DataAdd | Kind::DataOr | Kind::DataReplace => handle == 0 && mask == 0,
        Kind::Read | Kind::Write => descriptor && mask == 0,
        Kind::Signal => (1..APPLE_SIGNAL_COUNT).contains(&handle) && mask == 0,
        Kind::Process => descriptor && handle != 0 && mask & !PROCESS_MASK == 0,
        Kind::Vnode => descriptor && mask & !VNODE_MASK == 0,
        Kind::MachSend => mask & !MACH_SEND_MASK == 0,
        Kind::MachReceive => mask == 0,
        Kind::MemoryPressure => handle == 0 && mask & !MEMORY_PRESSURE_MASK == 0,
    };
    if !valid {
        return 0;
    }
    let queue = if queue == 0 {
        mach::dispatch_get_global_queue(0, 0)
    } else {
        queue
    };
    counted::retain(queue);
    let object = object_classes::new_object(ObjectKind::Source);
    let source = new_source(object, kind, handle, mask, queue);
    SOURCES
        .lock()
        .unwrap()
        .get_or_insert_with(Default::default)
        .insert(object, source);
    counted::track(object, last_release);
    object
}

pub(super) extern "C" fn dispatch_source_set_event_handler(object: usize, handler: usize) {
    set_handler(object, handler, |state| &mut state.handler);
}

pub(super) extern "C" fn dispatch_source_set_cancel_handler(object: usize, handler: usize) {
    set_handler(object, handler, |state| &mut state.cancel_handler);
}

extern "C" fn dispatch_source_set_registration_handler(object: usize, handler: usize) {
    set_handler(object, handler, |state| &mut state.registration_handler);
}

/// After this the event handler never starts again; the cancel handler follows.
pub(super) extern "C" fn dispatch_source_cancel(object: usize) {
    let Some(source) = source_of(object) else {
        crate::log!("dispatch_source_cancel: not one of our sources");
        return;
    };
    let mut state = source.state.lock().unwrap();
    state.cancelled = true;
    state.pending = None;
    schedule(source, &mut state);
    changed(source, &state);
}

pub(super) extern "C" fn dispatch_source_testcancel(object: usize) -> isize {
    source_of(object).map_or(0, |source| source.state.lock().unwrap().cancelled as isize)
}

pub(super) extern "C" fn dispatch_source_get_data(object: usize) -> u64 {
    source_of(object).map_or(0, |source| source.state.lock().unwrap().data)
}

extern "C" fn dispatch_source_get_handle(object: usize) -> usize {
    source_of(object).map_or(0, |source| source.handle)
}

extern "C" fn dispatch_source_get_mask(object: usize) -> usize {
    source_of(object).map_or(0, |source| source.mask)
}

/// Adds to a data source; other sources are fed by what they watch.
extern "C" fn dispatch_source_merge_data(object: usize, value: u64) {
    let Some(source) = source_of(object) else { return };
    if !matches!(source.kind, Kind::DataAdd | Kind::DataOr | Kind::DataReplace) {
        crate::log!("dispatch_source_merge_data on a source that isn't a data source; ignored");
        return;
    }
    let mut state = source.state.lock().unwrap();
    if state.cancelled || (value == 0 && source.kind != Kind::DataReplace) {
        return;
    }
    merge(source, &mut state, value);
    schedule(source, &mut state);
}

fn type_objects() -> &'static [usize; KINDS.len()] {
    TYPE_OBJECTS.get_or_init(|| std::array::from_fn(|_| leak([0usize; 8])))
}

fn new_source(object: usize, kind: Kind, handle: usize, mask: usize, queue: usize) -> &'static Source {
    static DESCRIPTOR: [usize; 4] = [0, std::mem::size_of::<RunnerBlock>(), 0, 0];
    let runner = Box::into_raw(Box::new(RunnerBlock {
        header: BlockHeader {
            isa: 0,
            flags: BLOCK_IS_GLOBAL,
            reserved: 0,
            invoke: run_source as usize,
            descriptor: &DESCRIPTOR,
        },
        source: std::ptr::null(),
    }));
    let source: &'static Source = Box::leak(Box::new(Source {
        object,
        kind,
        handle,
        mask,
        state: Mutex::new(SourceState {
            queue,
            handler: 0,
            cancel_handler: 0,
            registration_handler: 0,
            active: false,
            suspended: 0,
            next: None,
            interval: None,
            pending: None,
            data: 0,
            scheduled: false,
            cancelled: false,
            cancel_done: false,
            released: false,
            disposed: false,
            wake_descriptor: -1,
        }),
        wake: Condvar::new(),
        runner: runner as usize,
    }));
    // The block is not sent anywhere before this.
    unsafe { (*runner).source = source };
    source
}

/// A source released without being cancelled is cancelled, as libdispatch does.
fn last_release(object: usize) {
    let Some(source) = source_of(object) else { return };
    source.state.lock().unwrap().released = true;
    dispatch_source_cancel(object);
    dispose_if_done(source);
}

/// Once cancelled and released, the source gives its queue back and its context goes to the finalizer.
fn dispose_if_done(source: &Source) {
    let queue = {
        let mut state = source.state.lock().unwrap();
        if !state.released || !state.cancel_done || state.scheduled || std::mem::replace(&mut state.disposed, true) {
            return;
        }
        state.queue
    };
    mach::object_contexts::finalize(source.object, queue);
    counted::release(queue);
}

/// The `_f` form of a handler: a C function that gets the source's context.
fn set_function(object: usize, function: usize, set: extern "C" fn(usize, usize)) {
    if function == 0 {
        return set(object, 0);
    }
    let block = mach::object_function_block(object, function);
    set(object, block);
    mach::block_release(block as *mut BlockHeader);
}

extern "C" fn set_event_function(object: usize, function: usize) {
    set_function(object, function, dispatch_source_set_event_handler);
}

extern "C" fn set_cancel_function(object: usize, function: usize) {
    set_function(object, function, dispatch_source_set_cancel_handler);
}

extern "C" fn set_registration_function(object: usize, function: usize) {
    set_function(object, function, dispatch_source_set_registration_handler);
}

/// Copies `handler` into one of the source's handler places and releases what was there.
fn set_handler(object: usize, handler: usize, place: fn(&mut SourceState) -> &mut usize) {
    let Some(source) = source_of(object) else {
        crate::log!("dispatch_source_set_*_handler: not one of our sources");
        return;
    };
    let copy = mach::block_copy(handler as *mut BlockHeader) as usize;
    let old = {
        let mut state = source.state.lock().unwrap();
        let old = std::mem::replace(place(&mut state), copy);
        schedule(source, &mut state);
        changed(source, &state);
        old
    };
    mach::block_release(old as *mut BlockHeader);
}

extern "C" fn run_source(block: usize) {
    let source: &'static Source = unsafe { &*(*(block as *const RunnerBlock)).source };
    match next_step(source) {
        Step::Registration(handler) => run_and_release(handler),
        Step::Cancel { cancel, others } => {
            run_and_release(cancel);
            for handler in others {
                mach::block_release(handler as *mut BlockHeader);
            }
        }
        Step::Event(handler) => run_and_release(handler),
        Step::Nothing => {}
    }
    let mut state = source.state.lock().unwrap();
    state.scheduled = false;
    // A run that found the source suspended leaves the work for dispatch_resume.
    schedule(source, &mut state);
    changed(source, &state);
    drop(state);
    dispose_if_done(source);
}

fn next_step(source: &Source) -> Step {
    let mut state = source.state.lock().unwrap();
    if !state.runnable() {
        return Step::Nothing;
    }
    if state.cancelled {
        if std::mem::replace(&mut state.cancel_done, true) {
            return Step::Nothing;
        }
        // Neither handler runs again: the source lets go of all of them.
        return Step::Cancel {
            cancel: std::mem::take(&mut state.cancel_handler),
            others: [
                std::mem::take(&mut state.handler),
                std::mem::take(&mut state.registration_handler),
            ],
        };
    }
    if state.registration_handler != 0 {
        return Step::Registration(std::mem::take(&mut state.registration_handler));
    }
    if state.handler == 0 {
        return Step::Nothing;
    }
    match state.pending.take() {
        Some(data) => {
            state.data = data;
            Step::Event(mach::block_copy(state.handler as *mut BlockHeader) as usize)
        }
        None => Step::Nothing,
    }
}

fn run_and_release(handler: usize) {
    if handler != 0 {
        unsafe { mach::call_block(handler) };
        mach::block_release(handler as *mut BlockHeader);
    }
}
