//! Network framework custom protocol framers (`nw_framer_*`), options, messages, and instances.
//!
//! Used by `super::{register, protocols, framer_io, framer_stack}` so games can define custom
//! message framing protocols (`NWProtocolFramer`), store key/value objects on framer messages,
//! and configure live framer instances attached to connections.
//!
//! Uses `super::{connections, framer_io, protocols, support}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach::BlockHeader`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: framer state structs and global tables, `register`, instance lifecycle
//! helpers, definition/options/message C entry points, and handler/wakeup/async/copy entry points.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::connections::ConnectionInner;
use super::framer_io::{
    framer_deliver_input, framer_deliver_input_no_copy, framer_parse_input, framer_parse_output,
    framer_pass_through_input, framer_pass_through_output, framer_write_output, framer_write_output_data,
    framer_write_output_no_copy,
};
use super::protocols::{
    allocate_metadata, allocate_options, create_definition, metadata_kind, metadata_table, retain_framer_option,
    ProtocolKind, ProtocolMetadataState, ProtocolOptionsState, RetainedFramerOption,
};
use super::support::{copy_block, define_network_class, dispatch_closure, read_cstring, release_block};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

pub(super) const FRAMER_START_RESULT_READY: i32 = 1;

#[derive(Clone)]
pub(super) struct FramerMessageState {
    pub(super) definition_id: Id,
    pub(super) values: HashMap<String, Id>,
}

pub(super) struct FramerDefinitionState {
    pub(super) start_handler: usize,
}

/// One queued inbound byte slice with an explicit message/datagram boundary flag.
pub(super) struct InputChunk {
    pub(super) bytes: Vec<u8>,
    pub(super) is_complete: bool,
}

pub(super) struct PendingNoCopyInput {
    pub(super) remaining: usize,
    pub(super) accumulated: Vec<u8>,
    pub(super) message: Id,
    pub(super) is_complete: bool,
}

pub(super) struct FramerInstanceState {
    pub(super) definition: Id,
    pub(super) options: Id,
    pub(super) parameters: Id,
    pub(super) local_endpoint: Id,
    pub(super) remote_endpoint: Id,
    pub(super) queue: usize,
    pub(super) connection: Option<Arc<ConnectionInner>>,
    pub(super) ready: bool,
    pub(super) failed_error: Option<i32>,
    pub(super) passthrough_input: bool,
    pub(super) passthrough_output: bool,
    pub(super) input_queue: VecDeque<InputChunk>,
    pub(super) input_eof: bool,
    pub(super) eof_notified: bool,
    pub(super) eof_exhausted: bool,
    pub(super) truncated_eof: bool,
    pub(super) min_input_bytes_needed: usize,
    pub(super) pending_no_copy_input: Option<PendingNoCopyInput>,
    pub(super) output_buffer: Vec<u8>,
    pub(super) wrote_output_this_call: bool,
    pub(super) pending_output_message: Vec<u8>,
    pub(super) pending_output_is_complete: bool,
    pub(super) delivered_messages: VecDeque<(Vec<u8>, Id, bool)>,
    pub(super) prepended_protocols: Vec<Arc<RetainedFramerOption>>,
    pub(super) wakeup_deadline: Option<Instant>,
    pub(super) pending_async_blocks: VecDeque<usize>,
    pub(super) input_handler: usize,
    pub(super) output_handler: usize,
    pub(super) wakeup_handler: usize,
    pub(super) stop_handler: usize,
    pub(super) cleanup_handler: usize,
    pub(super) stopped: bool,
    pub(super) cleaned_up: bool,
}

static FRAMER_CLASS: OnceLock<Class> = OnceLock::new();

pub(super) fn framer_definitions() -> &'static Mutex<HashMap<Id, FramerDefinitionState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, FramerDefinitionState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn framer_instances() -> &'static Mutex<HashMap<Id, FramerInstanceState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, FramerInstanceState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all `nw_framer_*` and `nw_protocol_metadata_is_framer_message` C functions.
pub(super) fn register(registry: &mut Registry) {
    FRAMER_CLASS.set(define_network_class("OS_nw_framer")).ok();

    for (name, function) in [
        ("nw_framer_create_definition", framer_create_definition as usize),
        ("nw_framer_create_options", framer_create_options as usize),
        (
            "nw_framer_protocol_create_message",
            framer_protocol_create_message as usize,
        ),
        ("nw_framer_message_create", framer_message_create as usize),
        (
            "nw_framer_message_set_object_value",
            framer_message_set_object_value as usize,
        ),
        (
            "nw_framer_message_copy_object_value",
            framer_message_copy_object_value as usize,
        ),
        (
            "nw_protocol_metadata_is_framer_message",
            metadata_is_framer_message as usize,
        ),
        ("nw_framer_set_input_handler", framer_set_input_handler as usize),
        ("nw_framer_set_output_handler", framer_set_output_handler as usize),
        ("nw_framer_set_wakeup_handler", framer_set_wakeup_handler as usize),
        ("nw_framer_set_stop_handler", framer_set_stop_handler as usize),
        ("nw_framer_set_cleanup_handler", framer_set_cleanup_handler as usize),
        ("nw_framer_mark_ready", framer_mark_ready as usize),
        (
            "nw_framer_mark_failed_with_error",
            framer_mark_failed_with_error as usize,
        ),
        ("nw_framer_parse_input", framer_parse_input as usize),
        ("nw_framer_deliver_input", framer_deliver_input as usize),
        ("nw_framer_deliver_input_no_copy", framer_deliver_input_no_copy as usize),
        ("nw_framer_pass_through_input", framer_pass_through_input as usize),
        ("nw_framer_parse_output", framer_parse_output as usize),
        ("nw_framer_write_output", framer_write_output as usize),
        ("nw_framer_write_output_data", framer_write_output_data as usize),
        ("nw_framer_write_output_no_copy", framer_write_output_no_copy as usize),
        ("nw_framer_pass_through_output", framer_pass_through_output as usize),
        ("nw_framer_schedule_wakeup", framer_schedule_wakeup as usize),
        ("nw_framer_async", framer_async as usize),
        ("nw_framer_copy_local_endpoint", framer_copy_local_endpoint as usize),
        ("nw_framer_copy_remote_endpoint", framer_copy_remote_endpoint as usize),
        ("nw_framer_copy_parameters", framer_copy_parameters as usize),
        ("nw_framer_copy_options", framer_copy_options as usize),
        (
            "nw_framer_prepend_application_protocol",
            framer_prepend_application_protocol as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

/// Allocates and registers a `+1` retained `OS_nw_framer` instance attached to a connection.
pub(super) fn allocate_framer_instance(state: FramerInstanceState) -> Id {
    let Some(&class) = FRAMER_CLASS.get() else {
        release_instance_state(state);
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        release_instance_state(state);
        return 0;
    }
    framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_framer_instance);
    object_id
}

/// Creates a `+1` empty `nw_framer_message_t` associated with `definition_id`.
pub(super) fn create_message_for_definition(definition_id: Id) -> Id {
    allocate_metadata(ProtocolMetadataState::Framer(FramerMessageState {
        definition_id,
        values: HashMap::new(),
    }))
}

/// Releases retained objects held in a framer message's key/value dictionary.
pub(super) fn clean_up_framer_message(state: FramerMessageState) {
    for (_, value) in state.values {
        if value != 0 {
            counted::release(value);
        }
    }
}

/// Releases the start block associated with a custom framer definition when finalized.
pub(super) fn clean_up_framer_definition(definition_id: Id) {
    let removed = framer_definitions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&definition_id);
    if let Some(state) = removed {
        release_block(state.start_handler);
    }
}

/// Invokes a framer's cleanup handler once (off lock) and detaches it from its connection.
pub(super) fn detach_and_clean_framer(framer: Id) {
    let (cleanup_block, pending_async, handlers) = {
        let mut table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&framer) else {
            return;
        };
        let cleanup_block = if !state.cleaned_up && state.cleanup_handler != 0 {
            state.cleaned_up = true;
            std::mem::replace(&mut state.cleanup_handler, 0)
        } else {
            state.cleaned_up = true;
            0
        };
        state.connection = None;
        state.wakeup_deadline = None;
        let pending_async = std::mem::take(&mut state.pending_async_blocks);
        let handlers = [
            std::mem::replace(&mut state.input_handler, 0),
            std::mem::replace(&mut state.output_handler, 0),
            std::mem::replace(&mut state.wakeup_handler, 0),
            std::mem::replace(&mut state.stop_handler, 0),
            std::mem::replace(&mut state.cleanup_handler, 0),
        ];
        (cleanup_block, pending_async, handlers)
    };
    if cleanup_block != 0 {
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(cleanup_block as *const BlockHeader)).invoke) };
        invoke(cleanup_block, framer);
        release_block(cleanup_block);
    }
    for block in pending_async {
        release_block(block);
    }
    for handler in handlers {
        release_block(handler);
    }
}

/// Invokes `definition_id`'s start handler for `framer_id`, marking ready if it returns ready.
pub(super) fn invoke_start_handler(definition_id: Id, framer_id: Id) {
    let handler = framer_definitions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&definition_id)
        .map_or(0, |definition| copy_block(definition.start_handler));
    if handler == 0 {
        if let Some(state) = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(&framer_id)
        {
            state.ready = true;
        }
        return;
    }
    let invoke: extern "C" fn(usize, Id) -> i32 =
        unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
    let result = invoke(handler, framer_id);
    release_block(handler);
    if result == FRAMER_START_RESULT_READY {
        if let Some(state) = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(&framer_id)
        {
            state.ready = true;
        }
    }
}

/// Runs all queued `nw_framer_async` blocks on `framer_id`.
pub(super) fn run_layer_async_blocks(framer_id: Id) {
    loop {
        let block = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(&framer_id)
            .and_then(|state| state.pending_async_blocks.pop_front());
        let Some(copied) = block else {
            return;
        };
        let invoke: extern "C" fn(usize) = unsafe { std::mem::transmute((*(copied as *const BlockHeader)).invoke) };
        invoke(copied);
        release_block(copied);
    }
}

/// Invokes `framer_id`'s wakeup handler if its scheduled deadline has elapsed at `now`.
pub(super) fn run_layer_due_wakeup(framer_id: Id, now: Instant) {
    let handler = {
        let mut table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&framer_id) else {
            return;
        };
        if state.wakeup_deadline.is_none_or(|deadline| now < deadline) {
            return;
        }
        state.wakeup_deadline = None;
        copy_block(state.wakeup_handler)
    };
    if handler == 0 {
        return;
    }
    let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
    invoke(handler, framer_id);
    release_block(handler);
}

/// Invokes `framer_id`'s stop handler once during graceful cancellation.
pub(super) fn invoke_stop_handler(framer_id: Id) {
    let handler = {
        let mut table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&framer_id) else {
            return;
        };
        if state.stopped {
            return;
        }
        state.stopped = true;
        copy_block(state.stop_handler)
    };
    if handler == 0 {
        return;
    }
    let invoke: extern "C" fn(usize, Id) -> bool =
        unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
    let _ = invoke(handler, framer_id);
    release_block(handler);
}

/// Wakes a framer's attached connection worker if still attached.
pub(super) fn wake_attached_connection(connection: Option<Arc<ConnectionInner>>) {
    if let Some(inner) = connection {
        inner.wake();
    }
}

fn release_instance_state(state: FramerInstanceState) {
    for object in [
        state.definition,
        state.options,
        state.parameters,
        state.local_endpoint,
        state.remote_endpoint,
        state.queue,
    ] {
        if object != 0 {
            counted::release(object);
        }
    }
    if let Some(pending) = state.pending_no_copy_input {
        if pending.message != 0 {
            counted::release(pending.message);
        }
    }
    for (_, message, _) in state.delivered_messages {
        if message != 0 {
            counted::release(message);
        }
    }
    for block in state.pending_async_blocks {
        release_block(block);
    }
    for handler in [
        state.input_handler,
        state.output_handler,
        state.wakeup_handler,
        state.stop_handler,
        state.cleanup_handler,
    ] {
        release_block(handler);
    }
}

fn clean_up_framer_instance(object_id: Id) {
    detach_and_clean_framer(object_id);
    let removed = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        release_instance_state(state);
    }
    runtime::object_finished(object_id);
}

extern "C" fn framer_create_definition(_identifier: *const libc::c_char, _flags: u32, start_handler: usize) -> Id {
    let definition = create_definition(ProtocolKind::Framer(0));
    if definition == 0 {
        return 0;
    }
    if let Some(entry) = super::protocols::definitions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&definition)
    {
        *entry = ProtocolKind::Framer(definition);
    }
    framer_definitions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            definition,
            FramerDefinitionState {
                start_handler: copy_block(start_handler),
            },
        );
    definition
}

extern "C" fn framer_create_options(definition: Id) -> Id {
    if definition == 0 {
        return 0;
    }
    counted::retain(definition);
    allocate_options(ProtocolOptionsState::Framer { definition })
}

extern "C" fn framer_protocol_create_message(definition: Id) -> Id {
    create_message_for_definition(definition)
}

extern "C" fn framer_message_create(framer: Id) -> Id {
    let definition_id = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&framer)
        .map_or(0, |state| state.definition);
    create_message_for_definition(definition_id)
}

extern "C" fn framer_message_set_object_value(message: Id, key: *const libc::c_char, value: Id) {
    let Some(key_text) = read_cstring(key) else {
        return;
    };
    if value != 0 {
        counted::retain(value);
    }
    let previous = {
        let mut table = metadata_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&message) {
            Some(ProtocolMetadataState::Framer(state)) => {
                if value == 0 {
                    state.values.remove(&key_text).unwrap_or(0)
                } else {
                    state.values.insert(key_text, value).unwrap_or(0)
                }
            }
            _ => value,
        }
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn framer_message_copy_object_value(message: Id, key: *const libc::c_char) -> Id {
    let Some(key_text) = read_cstring(key) else {
        return 0;
    };
    let table = metadata_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let found = table
        .get(&message)
        .and_then(|state| match state {
            ProtocolMetadataState::Framer(framer) => framer.values.get(&key_text).copied(),
            _ => None,
        })
        .unwrap_or(0);
    if found != 0 {
        counted::retain(found);
    }
    found
}

extern "C" fn metadata_is_framer_message(metadata: Id) -> bool {
    matches!(metadata_kind(metadata), Some(ProtocolKind::Framer(_)))
}

fn set_instance_handler(framer: Id, handler: usize, pick: impl FnOnce(&mut FramerInstanceState) -> &mut usize) {
    let copied = copy_block(handler);
    let previous = match framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
    {
        Some(state) => std::mem::replace(pick(state), copied),
        None => copied,
    };
    release_block(previous);
}

extern "C" fn framer_set_input_handler(framer: Id, handler: usize) {
    set_instance_handler(framer, handler, |state| &mut state.input_handler);
}

extern "C" fn framer_set_output_handler(framer: Id, handler: usize) {
    set_instance_handler(framer, handler, |state| &mut state.output_handler);
}

extern "C" fn framer_set_wakeup_handler(framer: Id, handler: usize) {
    set_instance_handler(framer, handler, |state| &mut state.wakeup_handler);
}

extern "C" fn framer_set_stop_handler(framer: Id, handler: usize) {
    set_instance_handler(framer, handler, |state| &mut state.stop_handler);
}

extern "C" fn framer_set_cleanup_handler(framer: Id, handler: usize) {
    set_instance_handler(framer, handler, |state| &mut state.cleanup_handler);
}

extern "C" fn framer_mark_ready(framer: Id) {
    let connection = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
        .and_then(|state| {
            state.ready = true;
            state.connection.clone()
        });
    wake_attached_connection(connection);
}

extern "C" fn framer_mark_failed_with_error(framer: Id, error_code: i32) {
    let connection = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
        .and_then(|state| {
            state.failed_error = Some(error_code);
            state.connection.clone()
        });
    wake_attached_connection(connection);
}

extern "C" fn framer_schedule_wakeup(framer: Id, milliseconds: u64) {
    let connection = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
        .and_then(|state| {
            state.wakeup_deadline = if milliseconds == u64::MAX {
                None
            } else {
                Some(Instant::now() + Duration::from_millis(milliseconds))
            };
            state.connection.clone()
        });
    wake_attached_connection(connection);
}

extern "C" fn framer_async(framer: Id, async_block: usize) {
    if async_block == 0 {
        return;
    }
    let copied = copy_block(async_block);
    let (connection, fallback_queue) = {
        let mut table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&framer) {
            Some(state) if state.connection.is_some() => {
                state.pending_async_blocks.push_back(copied);
                (state.connection.clone(), None)
            }
            Some(state) => (None, Some(state.queue)),
            None => (None, None),
        }
    };
    if let Some(inner) = connection {
        inner.wake();
    } else if let Some(queue) = fallback_queue {
        dispatch_closure(queue, move || {
            let invoke: extern "C" fn(usize) = unsafe { std::mem::transmute((*(copied as *const BlockHeader)).invoke) };
            invoke(copied);
            release_block(copied);
        });
    } else {
        release_block(copied);
    }
}

fn copy_instance_field(framer: Id, pick: impl FnOnce(&FramerInstanceState) -> Id) -> Id {
    let table = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let found = table.get(&framer).map_or(0, pick);
    if found != 0 {
        counted::retain(found);
    }
    found
}

extern "C" fn framer_copy_local_endpoint(framer: Id) -> Id {
    copy_instance_field(framer, |state| state.local_endpoint)
}

extern "C" fn framer_copy_remote_endpoint(framer: Id) -> Id {
    copy_instance_field(framer, |state| state.remote_endpoint)
}

extern "C" fn framer_copy_parameters(framer: Id) -> Id {
    copy_instance_field(framer, |state| state.parameters)
}

extern "C" fn framer_copy_options(framer: Id) -> Id {
    copy_instance_field(framer, |state| state.options)
}

extern "C" fn framer_prepend_application_protocol(framer: Id, protocol_options: Id) -> bool {
    if framer == 0 || protocol_options == 0 {
        return false;
    }
    let Some(option) = retain_framer_option(protocol_options) else {
        return false;
    };
    let (accepted, connection) = {
        let mut table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&framer) {
            Some(state) if !state.ready => {
                state.prepended_protocols.push(option);
                (true, state.connection.clone())
            }
            _ => (false, None),
        }
    };
    wake_attached_connection(connection);
    accepted
}
