//! `MTLCommandQueue` and `MTLCommandBuffer` recording, execution, presentation, and handler dispatch.
//!
//! Used by `super::{compute_blit_encoder, device, mod, render_encoder}` to create command queues
//! and command buffers, attach recorded render/compute/blit passes, execute them through
//! `super::backend`, present drawables, and invoke scheduled/completed handler blocks outside locks.
//!
//! Uses `super::{backend, buffers_textures, compute_blit_encoder, constants, layer_view,
//! render_encoder, define_metal_class, make_error}`, `crate::apple::core_data::string`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: queue and command-buffer state types, `register`, sibling recording
//! helpers, queue Objective-C handlers, and command-buffer Objective-C handlers. How a committed
//! buffer then runs is in `running`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, OnceLock};

use super::backend::{backend, PresentRequest, RecordedCommand};
use super::blit_encoder::make_blit_encoder;
use super::chip_pictures::ChipPicture;
use super::compute_encoder::make_compute_encoder;
use super::constants::{
    COMMAND_BUFFER_ERROR_DOMAIN, COMMAND_STATUS_COMMITTED, COMMAND_STATUS_COMPLETED, COMMAND_STATUS_ENQUEUED,
    COMMAND_STATUS_NOT_ENQUEUED, COMMAND_STATUS_SCHEDULED,
};
use super::events;
use super::handlers::{self, When};
use super::metal_layer::drawable_present_request;
use super::render_encoder::make_render_encoder;
use super::{define_metal_class, make_error, newer::counters, newer::waiting};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

mod running;

pub(super) use running::run_committed;

const COMMAND_BUFFER_ERROR_INTERNAL: isize = 1;

struct QueueState {
    device: Id,
    label: String,
}

struct CommandBufferState {
    device: Id,
    queue: Id,
    retained_references: bool,
    status: usize,
    error: Id,
    label: String,
    commands: Vec<RecordedCommand>,
    presents: Vec<PresentRequest>,
    presented_drawables: Vec<Id>,
    sync_in_buffers: Vec<Id>,
    sync_out_buffers: Vec<Id>,
    scheduled_handlers: Vec<usize>,
    completed_handlers: Vec<usize>,
    resources: HashSet<Id>,
    /// Where the commands signal and wait for events, until the buffer is committed.
    boundaries: Vec<running::Boundary>,
    /// What of a committed buffer has still to run.
    pieces: VecDeque<running::Piece>,
    /// Why a piece that ran failed.
    failure: Option<String>,
    /// Pictures of this project's own that a pass shows.
    pictures: Vec<ChipPicture>,
    /// Work told when the commands started and ended, in nanoseconds, once they have run.
    after_run: Vec<AfterRun>,
    /// The label of each finished encoder, told in errors when the game asked for that.
    encoders: Vec<String>,
    error_options: usize,
    /// When the commands started and ended, in nanoseconds.
    times: (u64, u64),
    /// What the chip has to reach before the buffer's commands are done, where it runs on behind.
    mark: u64,
}

pub(super) type AfterRun = Box<dyn FnOnce(u64, u64) + Send>;

static QUEUES: OnceLock<Mutex<HashMap<Id, QueueState>>> = OnceLock::new();
static COMMAND_BUFFERS: OnceLock<Mutex<HashMap<Id, CommandBufferState>>> = OnceLock::new();

fn queues() -> &'static Mutex<HashMap<Id, QueueState>> {
    QUEUES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn command_buffers() -> &'static Mutex<HashMap<Id, CommandBufferState>> {
    COMMAND_BUFFERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `MTLCommandQueue` and `MTLCommandBuffer` Objective-C classes.
pub(super) fn register() {
    let queue = define_metal_class("MTLCommandQueue", "NSObject", &["MTLCommandQueue"]);
    methods(
        queue,
        &[
            ("commandBuffer", queue_command_buffer as usize),
            (
                "commandBufferWithUnretainedReferences",
                queue_command_buffer_unretained as usize,
            ),
            ("device", queue_device as usize),
            ("label", queue_label as usize),
            ("setLabel:", queue_set_label as usize),
            ("insertDebugCaptureBoundary", queue_noop as usize),
        ],
    );

    let buffer = define_metal_class("MTLCommandBuffer", "NSObject", &["MTLCommandBuffer"]);
    methods(
        buffer,
        &[
            (
                "renderCommandEncoderWithDescriptor:",
                command_buffer_render_encoder as usize,
            ),
            ("computeCommandEncoder", command_buffer_compute_encoder as usize),
            (
                "computeCommandEncoderWithDispatchType:",
                command_buffer_compute_encoder_dispatch as usize,
            ),
            ("blitCommandEncoder", command_buffer_blit_encoder as usize),
            ("enqueue", command_buffer_enqueue as usize),
            ("commit", command_buffer_commit as usize),
            ("presentDrawable:", command_buffer_present_drawable as usize),
            (
                "presentDrawable:atTime:",
                command_buffer_present_drawable_at_time as usize,
            ),
            (
                "presentDrawable:afterMinimumDuration:",
                command_buffer_present_drawable_after_duration as usize,
            ),
            ("waitUntilScheduled", command_buffer_wait_scheduled as usize),
            ("waitUntilCompleted", command_buffer_wait as usize),
            ("addScheduledHandler:", command_buffer_add_scheduled_handler as usize),
            ("addCompletedHandler:", command_buffer_add_completed_handler as usize),
            ("status", command_buffer_status as usize),
            ("error", command_buffer_error as usize),
            ("commandQueue", command_buffer_queue as usize),
            ("device", command_buffer_device as usize),
            ("retainedReferences", command_buffer_retained_references as usize),
            ("label", command_buffer_label as usize),
            ("setLabel:", command_buffer_set_label as usize),
            ("pushDebugGroup:", command_buffer_noop_id as usize),
            ("popDebugGroup", command_buffer_noop as usize),
            ("encodeSignalEvent:value:", command_buffer_signal_event as usize),
            ("encodeWaitForEvent:value:", command_buffer_wait_event as usize),
        ],
    );
}

/// Creates a new `+1` `MTLCommandQueue` attached to `device`.
pub(super) fn make_command_queue(device: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLCommandQueue"));
    queues().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(
        object,
        QueueState {
            device,
            label: String::new(),
        },
    );
    counted::track(object, free_queue);
    object
}

/// Retains `resource` until `command_buffer` has run, unless it was made without retained references.
pub(super) fn hold_resource(command_buffer: Id, resource: Id) {
    if resource == 0 {
        return;
    }
    let mut guard = command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = guard.get_mut(&command_buffer) else {
        return;
    };
    if state.retained_references && state.status < COMMAND_STATUS_COMMITTED && state.resources.insert(resource) {
        counted::retain(resource);
    }
}

/// Keeps `picture` as it is until `command_buffer` has run.
pub(super) fn hold_picture(command_buffer: Id, picture: &ChipPicture) {
    with_buffer_mut(command_buffer, |state| state.pictures.push(picture.clone()));
}

/// Appends a completed encoder command batch and its referenced CPU-synced buffers.
pub(super) fn append_recorded_command(
    command_buffer: Id,
    command: RecordedCommand,
    sync_in: Vec<Id>,
    sync_out: Vec<Id>,
) {
    let mut guard = command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = guard.get_mut(&command_buffer) else {
        return;
    };
    state.commands.push(command);
    for buffer_id in sync_in {
        if buffer_id != 0 && !state.sync_in_buffers.contains(&buffer_id) {
            state.sync_in_buffers.push(buffer_id);
        }
    }
    for buffer_id in sync_out {
        if buffer_id != 0 && !state.sync_out_buffers.contains(&buffer_id) {
            state.sync_out_buffers.push(buffer_id);
        }
    }
}

fn free_queue(object: Id) {
    queues()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
}

fn free_command_buffer(object: Id) {
    let removed = command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(state) = removed {
        for block in state.scheduled_handlers.into_iter().chain(state.completed_handlers) {
            block_release(block as *mut BlockHeader);
        }
        let unsent = state.boundaries.into_iter().map(|boundary| boundary.event);
        let unraised = state.pieces.into_iter().flat_map(|piece| piece.signals);
        let events = unsent.chain(unraised.map(|(event, _)| event));
        for object in state
            .presented_drawables
            .into_iter()
            .chain(state.resources)
            .chain(events)
        {
            counted::release(object);
        }
        if state.error != 0 {
            counted::release(state.error);
        }
    }
}

fn make_command_buffer(queue: Id, retained_references: bool) -> Id {
    let device = queues()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&queue)
        .map(|state| state.device)
        .unwrap_or(0);
    let object = runtime::alloc_instance(runtime::class_named("MTLCommandBuffer"));
    command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object,
            CommandBufferState {
                device,
                queue,
                retained_references,
                status: COMMAND_STATUS_NOT_ENQUEUED,
                error: 0,
                label: String::new(),
                commands: Vec::new(),
                presents: Vec::new(),
                presented_drawables: Vec::new(),
                sync_in_buffers: Vec::new(),
                sync_out_buffers: Vec::new(),
                scheduled_handlers: Vec::new(),
                completed_handlers: Vec::new(),
                resources: HashSet::new(),
                boundaries: Vec::new(),
                pieces: VecDeque::new(),
                failure: None,
                pictures: Vec::new(),
                after_run: Vec::new(),
                encoders: Vec::new(),
                error_options: 0,
                times: (0, 0),
                mark: 0,
            },
        );
    counted::track(object, free_command_buffer);
    counted::autorelease(object)
}

extern "C" fn queue_command_buffer(this: Id, _selector: Sel) -> Id {
    make_command_buffer(this, true)
}

extern "C" fn queue_command_buffer_unretained(this: Id, _selector: Sel) -> Id {
    make_command_buffer(this, false)
}

extern "C" fn queue_device(this: Id, _selector: Sel) -> Id {
    queues()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|state| state.device)
        .unwrap_or(0)
}

extern "C" fn queue_label(this: Id, _selector: Sel) -> Id {
    queues()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .filter(|state| !state.label.is_empty())
        .map(|state| string::make(&state.label))
        .unwrap_or(0)
}

extern "C" fn queue_set_label(this: Id, _selector: Sel, label: Id) {
    let text = if label != 0 { string::get(label) } else { String::new() };
    if let Some(state) = queues()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        state.label = text;
    }
}

extern "C" fn queue_noop(_this: Id, _selector: Sel) {}

extern "C" fn command_buffer_render_encoder(this: Id, _selector: Sel, descriptor: Id) -> Id {
    let device = command_buffer_device(this, 0);
    counters::note_render_samples(this, descriptor);
    make_render_encoder(device, this, descriptor)
}

extern "C" fn command_buffer_compute_encoder(this: Id, _selector: Sel) -> Id {
    let device = command_buffer_device(this, 0);
    make_compute_encoder(device, this)
}

extern "C" fn command_buffer_compute_encoder_dispatch(this: Id, _selector: Sel, _dispatch_type: usize) -> Id {
    let device = command_buffer_device(this, 0);
    make_compute_encoder(device, this)
}

extern "C" fn command_buffer_blit_encoder(this: Id, _selector: Sel) -> Id {
    let device = command_buffer_device(this, 0);
    make_blit_encoder(device, this)
}

extern "C" fn command_buffer_enqueue(this: Id, _selector: Sel) {
    let mut queue = None;
    with_buffer_mut(this, |state| {
        if state.status == COMMAND_STATUS_NOT_ENQUEUED {
            state.status = COMMAND_STATUS_ENQUEUED;
            queue = Some(state.queue);
        }
    });
    if let Some(queue) = queue {
        waiting::enqueue(queue, this);
    }
}

extern "C" fn command_buffer_commit(this: Id, _selector: Sel) {
    let (queue, waits) = {
        let mut guard = command_buffers()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.get_mut(&this) else { return };
        if state.status >= COMMAND_STATUS_COMMITTED {
            return;
        }
        state.status = COMMAND_STATUS_COMMITTED;
        let commands = std::mem::take(&mut state.commands);
        let (pieces, waits) = running::cut(commands, std::mem::take(&mut state.boundaries));
        state.pieces = pieces;
        (state.queue, waits)
    };
    // A buffer held back for an event is scheduled all the same, as on an iPhone, where the chip
    // does the waiting: the game may raise the event only once it knows.
    for held in waiting::submit(queue, this, waits) {
        running::scheduled(held);
        counted::release(held);
    }
}

/// Adds work that runs once the buffer's commands have.
pub(super) fn add_after_run(command_buffer: Id, work: AfterRun) {
    with_buffer_mut(command_buffer, |state| state.after_run.push(work));
}

/// Keeps the label of an encoder that ended, for the error that tells what each encoder did.
pub(super) fn note_encoder(command_buffer: Id, label: &str) {
    with_buffer_mut(command_buffer, |state| state.encoders.push(label.to_string()));
}

/// Sets what a command buffer descriptor says beyond the retained references.
pub(super) fn set_options(command_buffer: Id, error_options: usize) {
    with_buffer_mut(command_buffer, |state| state.error_options = error_options);
}

/// Has a buffer run in another queue's order, as a Metal 4 queue that commits it asks.
pub(super) fn set_queue(command_buffer: Id, queue: Id) {
    with_buffer_mut(command_buffer, |state| state.queue = queue);
}

/// Whether a committed buffer's commands have all been handed over, whatever the chip still does.
pub(super) fn handed_over(command_buffer: Id) -> bool {
    let status = read_buffer_field(command_buffer, COMMAND_STATUS_NOT_ENQUEUED, |state| state.status);
    !(COMMAND_STATUS_COMMITTED..COMMAND_STATUS_COMPLETED).contains(&status)
}

/// Whether `waitUntilScheduled` has nothing left to wait for.
pub(super) fn is_scheduled(command_buffer: Id) -> bool {
    let status = read_buffer_field(command_buffer, COMMAND_STATUS_NOT_ENQUEUED, |state| state.status);
    status != COMMAND_STATUS_COMMITTED
}

pub(super) fn times_of(command_buffer: Id) -> (u64, u64) {
    command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&command_buffer)
        .map_or((0, 0), |state| state.times)
}

pub(super) fn error_options_of(command_buffer: Id) -> usize {
    command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&command_buffer)
        .map_or(0, |state| state.error_options)
}

/// The error of a failed run, with what each encoder did when the game asked for that; retained.
fn execution_error(command_buffer: Id, message: &str) -> Id {
    let (options, encoders) = command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&command_buffer)
        .map_or((0, Vec::new()), |state| (state.error_options, state.encoders.clone()));
    if options & 1 == 0 {
        return counted::retain(make_error(
            COMMAND_BUFFER_ERROR_DOMAIN,
            COMMAND_BUFFER_ERROR_INTERNAL,
            message,
        ));
    }
    counted::retain(waiting::error_with_encoders(
        COMMAND_BUFFER_ERROR_DOMAIN,
        COMMAND_BUFFER_ERROR_INTERNAL,
        message,
        &encoders,
    ))
}

fn nanoseconds_now() -> u64 {
    super::newer::nanoseconds_now()
}

extern "C" fn command_buffer_present_drawable(this: Id, _selector: Sel, drawable: Id) {
    let Some(request) = drawable_present_request(drawable) else {
        return;
    };
    let mut guard = command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.get_mut(&this) {
        state.presents.push(request);
        state.presented_drawables.push(counted::retain(drawable));
    }
}

extern "C" fn command_buffer_present_drawable_at_time(this: Id, _selector: Sel, drawable: Id, _time: f64) {
    command_buffer_present_drawable(this, 0, drawable);
}

extern "C" fn command_buffer_present_drawable_after_duration(this: Id, _selector: Sel, drawable: Id, _duration: f64) {
    command_buffer_present_drawable(this, 0, drawable);
}

/// The commands themselves are over when `commit` returns; only the game's blocks may still be running.
extern "C" fn command_buffer_wait(this: Id, _selector: Sel) {
    waiting::wait_for(this);
    backend().wait_mark(read_buffer_field(this, 0, |state| state.mark));
    // What the buffer signalled is there for whoever asks next.
    events::settle();
    handlers::wait(this);
}

extern "C" fn command_buffer_wait_scheduled(this: Id, _selector: Sel) {
    waiting::wait_scheduled(this);
    handlers::wait_scheduled(this);
}

fn add_command_handler(this: Id, handler: usize, completed: bool) {
    if handler == 0 {
        return;
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    if copied == 0 {
        return;
    }
    let already_done = {
        let mut guard = command_buffers()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.get_mut(&this) else {
            block_release(copied as *mut BlockHeader);
            return;
        };
        let threshold = if completed {
            COMMAND_STATUS_COMPLETED
        } else {
            COMMAND_STATUS_SCHEDULED
        };
        if state.status >= threshold {
            true
        } else {
            if completed {
                state.completed_handlers.push(copied);
            } else {
                state.scheduled_handlers.push(copied);
            }
            false
        }
    };
    if already_done {
        let when = if completed {
            When::Completed(read_buffer_field(this, 0, |state| state.mark))
        } else {
            When::Scheduled
        };
        handlers::call_later(this, vec![copied], Vec::new(), when);
    }
}

extern "C" fn command_buffer_add_scheduled_handler(this: Id, _selector: Sel, handler: usize) {
    add_command_handler(this, handler, false);
}

extern "C" fn command_buffer_add_completed_handler(this: Id, _selector: Sel, handler: usize) {
    add_command_handler(this, handler, true);
}

fn read_buffer_field<Output>(this: Id, fallback: Output, read: impl FnOnce(&CommandBufferState) -> Output) -> Output {
    command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(read)
        .unwrap_or(fallback)
}

fn with_buffer_mut(this: Id, update: impl FnOnce(&mut CommandBufferState)) {
    if let Some(state) = command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        update(state);
    }
}

extern "C" fn command_buffer_status(this: Id, _selector: Sel) -> usize {
    let (status, mark) = read_buffer_field(this, (COMMAND_STATUS_NOT_ENQUEUED, 0), |state| {
        (state.status, state.mark)
    });
    if status == COMMAND_STATUS_COMPLETED && !backend().is_done(mark) {
        return COMMAND_STATUS_SCHEDULED;
    }
    status
}

extern "C" fn command_buffer_error(this: Id, _selector: Sel) -> Id {
    read_buffer_field(this, 0, |state| state.error)
}

extern "C" fn command_buffer_queue(this: Id, _selector: Sel) -> Id {
    read_buffer_field(this, 0, |state| state.queue)
}

extern "C" fn command_buffer_device(this: Id, _selector: Sel) -> Id {
    read_buffer_field(this, 0, |state| state.device)
}

extern "C" fn command_buffer_retained_references(this: Id, _selector: Sel) -> bool {
    read_buffer_field(this, true, |state| state.retained_references)
}

extern "C" fn command_buffer_label(this: Id, _selector: Sel) -> Id {
    read_buffer_field(this, 0, |state| {
        if state.label.is_empty() {
            0
        } else {
            string::make(&state.label)
        }
    })
}

extern "C" fn command_buffer_set_label(this: Id, _selector: Sel, label: Id) {
    let text = if label != 0 { string::get(label) } else { String::new() };
    with_buffer_mut(this, |state| state.label = text);
}

extern "C" fn command_buffer_noop(_this: Id, _selector: Sel) {}
extern "C" fn command_buffer_noop_id(_this: Id, _selector: Sel, _argument: Id) {}
extern "C" fn command_buffer_wait_event(this: Id, _selector: Sel, event: Id, value: u64) {
    if event == 0 {
        return;
    }
    with_buffer_mut(this, |state| {
        if state.status >= COMMAND_STATUS_COMMITTED {
            return;
        }
        // A value the buffer raises itself before this point needs no waiting.
        let raised = state
            .boundaries
            .iter()
            .any(|own| !own.waits && own.event == event && own.value >= value);
        if !raised {
            let at = state.commands.len();
            state.boundaries.push(running::Boundary {
                at,
                event: counted::retain(event),
                value,
                waits: true,
            });
        }
    });
}

extern "C" fn command_buffer_signal_event(this: Id, _selector: Sel, event: Id, value: u64) {
    if event == 0 {
        return;
    }
    with_buffer_mut(this, |state| {
        if state.status < COMMAND_STATUS_COMMITTED {
            let at = state.commands.len();
            state.boundaries.push(running::Boundary {
                at,
                event: counted::retain(event),
                value,
                waits: false,
            });
        }
    });
}
