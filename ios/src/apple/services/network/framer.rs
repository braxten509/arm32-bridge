//! Network framework custom protocol framers (`nw_framer_*`), options, messages, and instances.
//!
//! Used by `super::register` and `super::protocols` so games can define custom message framing
//! protocols (`NWProtocolFramer`), store key/value objects on framer messages, and parse/deliver
//! input and output buffers on framer instances.
//!
//! Uses `super::{protocols, support}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach::BlockHeader`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: framer state structs and global tables, `register`, definition/options/
//! message C entry points, and framer instance lifecycle/I/O C entry points.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::protocols::{
    allocate_metadata, allocate_options, create_definition, metadata_kind, metadata_table, ProtocolKind,
    ProtocolMetadataState, ProtocolOptionsState,
};
use super::support::{
    bytes_from_dispatch_data, copy_block, define_network_class, dispatch_closure, read_cstring, release_block,
};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

#[derive(Clone)]
pub(super) struct FramerMessageState {
    pub(super) definition_id: Id,
    pub(super) values: HashMap<String, Id>,
}

struct FramerDefinitionState {
    start_handler: usize,
}

struct FramerInstanceState {
    definition: Id,
    options: Id,
    parameters: Id,
    local_endpoint: Id,
    remote_endpoint: Id,
    queue: usize,
    ready: bool,
    failed_error: Option<i32>,
    passthrough_input: bool,
    passthrough_output: bool,
    input_buffer: Vec<u8>,
    output_buffer: Vec<u8>,
    pending_output_message: Vec<u8>,
    delivered_messages: VecDeque<(Vec<u8>, Id, bool)>,
    input_handler: usize,
    output_handler: usize,
    wakeup_handler: usize,
    stop_handler: usize,
    cleanup_handler: usize,
}

static FRAMER_CLASS: OnceLock<Class> = OnceLock::new();

fn framer_definitions() -> &'static Mutex<HashMap<Id, FramerDefinitionState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, FramerDefinitionState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn framer_instances() -> &'static Mutex<HashMap<Id, FramerInstanceState>> {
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

fn clean_up_framer_instance(object_id: Id) {
    let removed = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.cleanup_handler != 0 {
            let invoke: extern "C" fn(usize, Id) =
                unsafe { std::mem::transmute((*(state.cleanup_handler as *const BlockHeader)).invoke) };
            invoke(state.cleanup_handler, object_id);
        }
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
        for (_, message, _) in state.delivered_messages {
            if message != 0 {
                counted::release(message);
            }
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
    runtime::object_finished(object_id);
}

extern "C" fn framer_create_definition(_identifier: *const libc::c_char, _flags: u32, start_handler: usize) -> Id {
    let definition = create_definition(ProtocolKind::Framer(0));
    if definition == 0 {
        return 0;
    }
    // Re-tag the definition with its own object id so distinct framers compare unequal.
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
    let _ = clean_up_framer_instance;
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
    allocate_metadata(ProtocolMetadataState::Framer(FramerMessageState {
        definition_id: definition,
        values: HashMap::new(),
    }))
}

extern "C" fn framer_message_create(framer: Id) -> Id {
    let definition_id = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&framer)
        .map_or(0, |state| state.definition);
    framer_protocol_create_message(definition_id)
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
    let found = metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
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
    if let Some(state) = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
    {
        state.ready = true;
    }
}

extern "C" fn framer_mark_failed_with_error(framer: Id, error_code: i32) {
    if let Some(state) = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
    {
        state.failed_error = Some(error_code);
    }
}

extern "C" fn framer_parse_input(
    framer: Id,
    minimum_incomplete_length: usize,
    maximum_length: usize,
    temp_buffer: *mut u8,
    parse_block: usize,
) -> bool {
    if parse_block == 0 {
        return false;
    }
    let mut chunk = {
        let table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&framer) else {
            return false;
        };
        if state.input_buffer.len() < minimum_incomplete_length {
            return false;
        }
        let take = state
            .input_buffer
            .len()
            .min(maximum_length.max(minimum_incomplete_length));
        state.input_buffer[..take].to_vec()
    };
    let pointer = if !temp_buffer.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(chunk.as_ptr(), temp_buffer, chunk.len()) };
        temp_buffer
    } else if chunk.is_empty() {
        std::ptr::null_mut()
    } else {
        chunk.as_mut_ptr()
    };
    let invoke: extern "C" fn(usize, *mut u8, usize, bool) -> usize =
        unsafe { std::mem::transmute((*(parse_block as *const BlockHeader)).invoke) };
    let consumed = invoke(parse_block, pointer, chunk.len(), false).min(chunk.len());
    if consumed > 0 {
        if let Some(state) = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(&framer)
        {
            let drain = consumed.min(state.input_buffer.len());
            state.input_buffer.drain(..drain);
        }
    }
    true
}

extern "C" fn framer_deliver_input(
    framer: Id,
    input_buffer: *const u8,
    input_length: usize,
    message: Id,
    is_complete: bool,
) {
    let bytes = if input_buffer.is_null() || input_length == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(input_buffer, input_length) }.to_vec()
    };
    if message != 0 {
        counted::retain(message);
    }
    if let Some(state) = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
    {
        state.delivered_messages.push_back((bytes, message, is_complete));
    } else if message != 0 {
        counted::release(message);
    }
}

extern "C" fn framer_deliver_input_no_copy(framer: Id, input_length: usize, message: Id, is_complete: bool) -> bool {
    let mut table = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&framer) else {
        return false;
    };
    let take = input_length.min(state.input_buffer.len());
    let bytes: Vec<u8> = state.input_buffer.drain(..take).collect();
    if message != 0 {
        counted::retain(message);
    }
    state.delivered_messages.push_back((bytes, message, is_complete));
    true
}

extern "C" fn framer_pass_through_input(framer: Id) {
    if let Some(state) = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
    {
        state.passthrough_input = true;
    }
}

extern "C" fn framer_parse_output(
    framer: Id,
    minimum_incomplete_length: usize,
    maximum_length: usize,
    temp_buffer: *mut u8,
    parse_block: usize,
) -> bool {
    if parse_block == 0 {
        return false;
    }
    let mut chunk = {
        let table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&framer) else {
            return false;
        };
        if state.pending_output_message.len() < minimum_incomplete_length {
            return false;
        }
        let take = state
            .pending_output_message
            .len()
            .min(maximum_length.max(minimum_incomplete_length));
        state.pending_output_message[..take].to_vec()
    };
    let pointer = if !temp_buffer.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(chunk.as_ptr(), temp_buffer, chunk.len()) };
        temp_buffer
    } else if chunk.is_empty() {
        std::ptr::null_mut()
    } else {
        chunk.as_mut_ptr()
    };
    let invoke: extern "C" fn(usize, *mut u8, usize, bool) -> usize =
        unsafe { std::mem::transmute((*(parse_block as *const BlockHeader)).invoke) };
    let consumed = invoke(parse_block, pointer, chunk.len(), true).min(chunk.len());
    if consumed > 0 {
        if let Some(state) = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(&framer)
        {
            let drain = consumed.min(state.pending_output_message.len());
            state.pending_output_message.drain(..drain);
        }
    }
    true
}

extern "C" fn framer_write_output(framer: Id, output_buffer: *const u8, output_length: usize) {
    if output_buffer.is_null() || output_length == 0 {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(output_buffer, output_length) };
    if let Some(state) = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
    {
        state.output_buffer.extend_from_slice(bytes);
    }
}

extern "C" fn framer_write_output_data(framer: Id, output_data: Id) {
    let bytes = bytes_from_dispatch_data(output_data);
    if bytes.is_empty() {
        return;
    }
    if let Some(state) = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
    {
        state.output_buffer.extend_from_slice(&bytes);
    }
}

extern "C" fn framer_write_output_no_copy(framer: Id, output_length: usize) -> bool {
    let mut table = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&framer) else {
        return false;
    };
    let take = output_length.min(state.pending_output_message.len());
    let drained: Vec<u8> = state.pending_output_message.drain(..take).collect();
    state.output_buffer.extend_from_slice(&drained);
    true
}

extern "C" fn framer_pass_through_output(framer: Id) {
    if let Some(state) = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
    {
        state.passthrough_output = true;
    }
}

extern "C" fn framer_schedule_wakeup(framer: Id, milliseconds: u64) {
    if milliseconds == u64::MAX {
        return;
    }
    let (queue, handler) = {
        let table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get(&framer) {
            Some(state) => (state.queue, copy_block(state.wakeup_handler)),
            None => return,
        }
    };
    if handler == 0 {
        return;
    }
    counted::retain(framer);
    let _ = std::thread::Builder::new()
        .name("nw-framer-wake".into())
        .spawn(move || {
            if milliseconds > 0 {
                std::thread::sleep(Duration::from_millis(milliseconds));
            }
            dispatch_closure(queue, move || {
                let invoke: extern "C" fn(usize, Id) =
                    unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
                invoke(handler, framer);
                counted::release(framer);
                release_block(handler);
            });
        });
}

extern "C" fn framer_async(framer: Id, async_block: usize) {
    if async_block == 0 {
        return;
    }
    let queue = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&framer)
        .map_or(0, |state| state.queue);
    let copied = copy_block(async_block);
    dispatch_closure(queue, move || {
        let invoke: extern "C" fn(usize) = unsafe { std::mem::transmute((*(copied as *const BlockHeader)).invoke) };
        invoke(copied);
        release_block(copied);
    });
}

fn copy_instance_field(framer: Id, pick: impl FnOnce(&FramerInstanceState) -> Id) -> Id {
    let found = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&framer)
        .map_or(0, pick);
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
    let table = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    table.get(&framer).is_some_and(|state| !state.ready)
}
