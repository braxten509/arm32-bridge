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
//! helpers, queue Objective-C handlers, and command-buffer Objective-C handlers.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use super::backend::{backend, PresentRequest, RecordedCommand};
use super::blit_encoder::make_blit_encoder;
use super::buffers::{sync_buffer_from_gpu, sync_buffer_to_gpu};
use super::chip_pictures::ChipPicture;
use super::compute_encoder::make_compute_encoder;
use super::constants::{
    COMMAND_BUFFER_ERROR_DOMAIN, COMMAND_STATUS_COMMITTED, COMMAND_STATUS_COMPLETED, COMMAND_STATUS_ENQUEUED,
    COMMAND_STATUS_ERROR, COMMAND_STATUS_NOT_ENQUEUED, COMMAND_STATUS_SCHEDULED,
};
use super::metal_layer::{drawable_mark_presented, drawable_present_request};
use super::render_encoder::make_render_encoder;
use super::{define_metal_class, make_error};
use super::{events, handlers};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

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
    /// Events to raise once the commands have run, each held until then.
    signals: Vec<(Id, u64)>,
    /// Pictures of this project's own that a pass shows.
    pictures: Vec<ChipPicture>,
}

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
            ("waitUntilScheduled", command_buffer_wait as usize),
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
            ("encodeWaitForEvent:value:", command_buffer_noop_event as usize),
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
    let mut guard = command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.get_mut(&command_buffer) {
        state.pictures.push(picture.clone());
    }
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
        let events = state.signals.into_iter().map(|(event, _)| event);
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
                signals: Vec::new(),
                pictures: Vec::new(),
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
    if let Some(state) = command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        if state.status == COMMAND_STATUS_NOT_ENQUEUED {
            state.status = COMMAND_STATUS_ENQUEUED;
        }
    }
}

extern "C" fn command_buffer_commit(this: Id, _selector: Sel) {
    let extracted = {
        let mut guard = command_buffers()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.get_mut(&this) else { return };
        if state.status >= COMMAND_STATUS_COMMITTED {
            return;
        }
        state.status = COMMAND_STATUS_COMMITTED;
        (
            std::mem::take(&mut state.commands),
            std::mem::take(&mut state.presents),
            std::mem::take(&mut state.presented_drawables),
            std::mem::take(&mut state.sync_in_buffers),
            std::mem::take(&mut state.sync_out_buffers),
            std::mem::take(&mut state.resources),
            std::mem::take(&mut state.pictures),
            std::mem::take(&mut state.signals),
        )
    };
    let (commands, presents, presented_drawables, sync_in_buffers, sync_out_buffers, resources, pictures, signals) =
        extracted;

    // A buffer the GPU writes is read back whole, so it needs the CPU's bytes first too.
    let written_only = sync_out_buffers.iter().filter(|&id| !sync_in_buffers.contains(id));
    for &buffer_id in sync_in_buffers.iter().chain(written_only) {
        sync_buffer_to_gpu(buffer_id);
    }

    let execution_result = backend().execute_commands(&commands, &presents);
    drop(pictures);

    for buffer_id in sync_out_buffers {
        sync_buffer_from_gpu(buffer_id);
    }

    for drawable in &presented_drawables {
        drawable_mark_presented(*drawable);
    }

    // Built before locking: making an `NSError` sends messages.
    let (status, error) = match execution_result {
        Ok(()) => (COMMAND_STATUS_COMPLETED, 0),
        Err(message) => {
            crate::log!("Metal: command buffer execution failed: {message}");
            let error = make_error(COMMAND_BUFFER_ERROR_DOMAIN, COMMAND_BUFFER_ERROR_INTERNAL, &message);
            (COMMAND_STATUS_ERROR, counted::retain(error))
        }
    };

    let (scheduled, completed) = {
        let mut guard = command_buffers()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.get_mut(&this) else {
            return;
        };
        state.status = status;
        state.error = error;
        (
            std::mem::take(&mut state.scheduled_handlers),
            std::mem::take(&mut state.completed_handlers),
        )
    };

    for (event, value) in signals {
        events::signal(event, value);
        counted::release(event);
    }
    presented_drawables.into_iter().for_each(counted::release);
    let handlers = scheduled.into_iter().chain(completed).collect();
    handlers::call_later(this, handlers, resources.into_iter().collect());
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
    handlers::wait(this);
}

extern "C" fn command_buffer_add_scheduled_handler(this: Id, _selector: Sel, handler: usize) {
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
        if state.status >= COMMAND_STATUS_SCHEDULED {
            true
        } else {
            state.scheduled_handlers.push(copied);
            false
        }
    };
    if already_done {
        handlers::call_later(this, vec![copied], Vec::new());
    }
}

extern "C" fn command_buffer_add_completed_handler(this: Id, _selector: Sel, handler: usize) {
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
        if state.status >= COMMAND_STATUS_COMPLETED {
            true
        } else {
            state.completed_handlers.push(copied);
            false
        }
    };
    if already_done {
        handlers::call_later(this, vec![copied], Vec::new());
    }
}

extern "C" fn command_buffer_status(this: Id, _selector: Sel) -> usize {
    command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|state| state.status)
        .unwrap_or(COMMAND_STATUS_NOT_ENQUEUED)
}

extern "C" fn command_buffer_error(this: Id, _selector: Sel) -> Id {
    command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|state| state.error)
        .unwrap_or(0)
}

extern "C" fn command_buffer_queue(this: Id, _selector: Sel) -> Id {
    command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|state| state.queue)
        .unwrap_or(0)
}

extern "C" fn command_buffer_device(this: Id, _selector: Sel) -> Id {
    command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|state| state.device)
        .unwrap_or(0)
}

extern "C" fn command_buffer_retained_references(this: Id, _selector: Sel) -> bool {
    command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|state| state.retained_references)
        .unwrap_or(true)
}

extern "C" fn command_buffer_label(this: Id, _selector: Sel) -> Id {
    command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .filter(|state| !state.label.is_empty())
        .map(|state| string::make(&state.label))
        .unwrap_or(0)
}

extern "C" fn command_buffer_set_label(this: Id, _selector: Sel, label: Id) {
    let text = if label != 0 { string::get(label) } else { String::new() };
    if let Some(state) = command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        state.label = text;
    }
}

extern "C" fn command_buffer_noop(_this: Id, _selector: Sel) {}
extern "C" fn command_buffer_noop_id(_this: Id, _selector: Sel, _argument: Id) {}
extern "C" fn command_buffer_noop_event(_this: Id, _selector: Sel, _event: Id, _value: u64) {}

extern "C" fn command_buffer_signal_event(this: Id, _selector: Sel, event: Id, value: u64) {
    if event == 0 {
        return;
    }
    let mut guard = command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard
        .get_mut(&this)
        .filter(|state| state.status < COMMAND_STATUS_COMMITTED)
    {
        state.signals.push((counted::retain(event), value));
    }
}
