//! Network framework group descriptors (`nw_group_descriptor_t`) and connection groups (`nw_connection_group_t`).
//!
//! Used by `super::register`. Supports multicast and multiplex group descriptors and manages
//! connection group lifecycle, handlers, message metadata, and explicit `ENOTSUP` failure when a
//! requested transport (such as QUIC or off-device multicast) is not available here.
//!
//! Uses `super::{parameters, protocols, socket_helpers, support}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach::BlockHeader`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: state constants, descriptor/group state structs and tables, `register`,
//! descriptor C entry points, and connection group C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::socket_helpers::{DARWIN_EINVAL, DARWIN_ENOTSUP};
use super::support::{copy_block, create_posix_error, define_network_class, dispatch_closure, release_block};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

const GROUP_STATE_FAILED: i32 = 3;
const GROUP_STATE_CANCELLED: i32 = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum GroupKind {
    Multicast,
    Multiplex,
}

struct GroupDescriptorState {
    kind: GroupKind,
    endpoints: Vec<Id>,
    specific_source: Id,
    disable_unicast: bool,
}

struct ConnectionGroupState {
    descriptor: Id,
    parameters: Id,
    queue: usize,
    state: i32,
    started: bool,
    cancelled: bool,
    state_handler: usize,
    receive_handler: usize,
    new_connection_handler: usize,
    max_message_size: u32,
    reject_oversized: bool,
}

static DESCRIPTOR_CLASS: OnceLock<Class> = OnceLock::new();
static GROUP_CLASS: OnceLock<Class> = OnceLock::new();

fn group_descriptors() -> &'static Mutex<HashMap<Id, GroupDescriptorState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, GroupDescriptorState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn connection_groups() -> &'static Mutex<HashMap<Id, ConnectionGroupState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ConnectionGroupState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all `nw_group_descriptor_*`, `nw_multicast_group_descriptor_*`, and `nw_connection_group_*` calls.
pub(super) fn register(registry: &mut Registry) {
    DESCRIPTOR_CLASS
        .set(define_network_class("OS_nw_group_descriptor"))
        .ok();
    GROUP_CLASS.set(define_network_class("OS_nw_connection_group")).ok();

    for (name, function) in [
        (
            "nw_group_descriptor_create_multicast",
            descriptor_create_multicast as usize,
        ),
        (
            "nw_group_descriptor_create_multiplex",
            descriptor_create_multiplex as usize,
        ),
        ("nw_group_descriptor_add_endpoint", descriptor_add_endpoint as usize),
        (
            "nw_group_descriptor_enumerate_endpoints",
            descriptor_enumerate_endpoints as usize,
        ),
        (
            "nw_multicast_group_descriptor_set_specific_source",
            multicast_set_specific_source as usize,
        ),
        (
            "nw_multicast_group_descriptor_set_disable_unicast_traffic",
            multicast_set_disable_unicast as usize,
        ),
        ("nw_connection_group_create", group_create as usize),
        ("nw_connection_group_set_queue", group_set_queue as usize),
        (
            "nw_connection_group_set_state_changed_handler",
            group_set_state_handler as usize,
        ),
        (
            "nw_connection_group_set_receive_handler",
            group_set_receive_handler as usize,
        ),
        (
            "nw_connection_group_set_new_connection_handler",
            group_set_new_connection_handler as usize,
        ),
        ("nw_connection_group_start", group_start as usize),
        ("nw_connection_group_cancel", group_cancel as usize),
        ("nw_connection_group_send_message", group_send_message as usize),
        ("nw_connection_group_reply", group_reply as usize),
        (
            "nw_connection_group_copy_protocol_metadata",
            group_copy_protocol_metadata as usize,
        ),
        (
            "nw_connection_group_copy_protocol_metadata_for_message",
            group_copy_protocol_metadata_for_message as usize,
        ),
        (
            "nw_connection_group_copy_remote_endpoint_for_message",
            group_copy_remote_endpoint_for_message as usize,
        ),
        (
            "nw_connection_group_copy_local_endpoint_for_message",
            group_copy_local_endpoint_for_message as usize,
        ),
        (
            "nw_connection_group_copy_path_for_message",
            group_copy_path_for_message as usize,
        ),
        (
            "nw_connection_group_extract_connection",
            group_extract_connection as usize,
        ),
        (
            "nw_connection_group_extract_connection_for_message",
            group_extract_connection_for_message as usize,
        ),
        (
            "nw_connection_group_reinsert_extracted_connection",
            group_reinsert_extracted_connection as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

fn allocate_descriptor(kind: GroupKind, endpoint: Id) -> Id {
    if endpoint == 0 {
        return 0;
    }
    let Some(&class) = DESCRIPTOR_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    counted::retain(endpoint);
    group_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            GroupDescriptorState {
                kind,
                endpoints: vec![endpoint],
                specific_source: 0,
                disable_unicast: false,
            },
        );
    counted::track(object_id, clean_up_descriptor);
    object_id
}

fn clean_up_descriptor(object_id: Id) {
    let removed = group_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        for endpoint in state.endpoints {
            if endpoint != 0 {
                counted::release(endpoint);
            }
        }
        if state.specific_source != 0 {
            counted::release(state.specific_source);
        }
    }
    runtime::object_finished(object_id);
}

fn clean_up_group(object_id: Id) {
    let removed = connection_groups()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        for object in [state.descriptor, state.parameters, state.queue] {
            if object != 0 {
                counted::release(object);
            }
        }
        for handler in [state.state_handler, state.receive_handler, state.new_connection_handler] {
            release_block(handler);
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn descriptor_create_multicast(endpoint: Id) -> Id {
    allocate_descriptor(GroupKind::Multicast, endpoint)
}

extern "C" fn descriptor_create_multiplex(endpoint: Id) -> Id {
    allocate_descriptor(GroupKind::Multiplex, endpoint)
}

extern "C" fn descriptor_add_endpoint(descriptor: Id, endpoint: Id) -> bool {
    if descriptor == 0 || endpoint == 0 {
        return false;
    }
    let mut table = group_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&descriptor) else {
        return false;
    };
    if state.kind != GroupKind::Multicast {
        return false;
    }
    counted::retain(endpoint);
    state.endpoints.push(endpoint);
    true
}

extern "C" fn descriptor_enumerate_endpoints(descriptor: Id, block: usize) {
    if descriptor == 0 || block == 0 {
        return;
    }
    let endpoints: Vec<Id> = {
        let table = group_descriptors()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&descriptor) else {
            return;
        };
        for &endpoint in &state.endpoints {
            counted::retain(endpoint);
        }
        state.endpoints.clone()
    };
    let invoke: extern "C" fn(usize, Id) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    for (index, &endpoint) in endpoints.iter().enumerate() {
        let keep_going = invoke(block, endpoint);
        counted::release(endpoint);
        if !keep_going {
            for &remaining in &endpoints[index + 1..] {
                counted::release(remaining);
            }
            break;
        }
    }
}

extern "C" fn multicast_set_specific_source(descriptor: Id, endpoint: Id) {
    if endpoint != 0 {
        counted::retain(endpoint);
    }
    let previous = {
        let mut table = group_descriptors()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&descriptor) {
            Some(state) => std::mem::replace(&mut state.specific_source, endpoint),
            None => endpoint,
        }
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn multicast_set_disable_unicast(descriptor: Id, disable: bool) {
    if let Some(state) = group_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&descriptor)
    {
        state.disable_unicast = disable;
    }
}

extern "C" fn group_create(descriptor: Id, parameters_id: Id) -> Id {
    if descriptor == 0 {
        return 0;
    }
    let Some(&class) = GROUP_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    counted::retain(descriptor);
    if parameters_id != 0 {
        counted::retain(parameters_id);
    }
    connection_groups()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            ConnectionGroupState {
                descriptor,
                parameters: parameters_id,
                queue: 0,
                state: 0,
                started: false,
                cancelled: false,
                state_handler: 0,
                receive_handler: 0,
                new_connection_handler: 0,
                max_message_size: u32::MAX,
                reject_oversized: true,
            },
        );
    counted::track(object_id, clean_up_group);
    object_id
}

extern "C" fn group_set_queue(group: Id, queue: usize) {
    if queue != 0 {
        counted::retain(queue);
    }
    let previous = match connection_groups()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&group)
    {
        Some(state) if !state.cancelled => std::mem::replace(&mut state.queue, queue),
        _ => queue,
    };
    if previous != 0 {
        counted::release(previous);
    }
}

fn set_group_handler(group: Id, handler: usize, pick: impl FnOnce(&mut ConnectionGroupState) -> &mut usize) {
    let copied = copy_block(handler);
    let previous = match connection_groups()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&group)
    {
        Some(state) if !state.cancelled => std::mem::replace(pick(state), copied),
        _ => copied,
    };
    release_block(previous);
}

extern "C" fn group_set_state_handler(group: Id, handler: usize) {
    set_group_handler(group, handler, |state| &mut state.state_handler);
}

extern "C" fn group_set_receive_handler(group: Id, max_message_size: u32, reject_oversized: bool, handler: usize) {
    let copied = copy_block(handler);
    let previous = match connection_groups()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&group)
    {
        Some(state) if !state.cancelled => {
            state.max_message_size = max_message_size;
            state.reject_oversized = reject_oversized;
            std::mem::replace(&mut state.receive_handler, copied)
        }
        _ => copied,
    };
    release_block(previous);
}

extern "C" fn group_set_new_connection_handler(group: Id, handler: usize) {
    set_group_handler(group, handler, |state| &mut state.new_connection_handler);
}

/// Starts a connection group; multicast and QUIC multiplex groups report `ENOTSUP` here.
extern "C" fn group_start(group: Id) {
    let (queue, state_handler) = {
        let mut table = connection_groups()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&group) else {
            return;
        };
        if state.started || state.cancelled {
            return;
        }
        state.started = true;
        state.state = GROUP_STATE_FAILED;
        (state.queue, copy_block(state.state_handler))
    };
    if state_handler != 0 {
        let error = create_posix_error(DARWIN_ENOTSUP);
        dispatch_closure(queue, move || {
            let invoke: extern "C" fn(usize, i32, Id) =
                unsafe { std::mem::transmute((*(state_handler as *const BlockHeader)).invoke) };
            invoke(state_handler, GROUP_STATE_FAILED, error);
            counted::release(error);
            release_block(state_handler);
        });
    }
}

extern "C" fn group_cancel(group: Id) {
    let (queue, state_handler, other_handlers) = {
        let mut table = connection_groups()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&group) else {
            return;
        };
        if state.cancelled {
            return;
        }
        state.cancelled = true;
        state.state = GROUP_STATE_CANCELLED;
        (
            state.queue,
            std::mem::replace(&mut state.state_handler, 0),
            [
                std::mem::replace(&mut state.receive_handler, 0),
                std::mem::replace(&mut state.new_connection_handler, 0),
            ],
        )
    };
    for block in other_handlers {
        release_block(block);
    }
    if state_handler != 0 {
        dispatch_closure(queue, move || {
            let invoke: extern "C" fn(usize, i32, Id) =
                unsafe { std::mem::transmute((*(state_handler as *const BlockHeader)).invoke) };
            invoke(state_handler, GROUP_STATE_CANCELLED, 0);
            release_block(state_handler);
        });
    }
}

extern "C" fn group_send_message(group: Id, _content: Id, _endpoint: Id, _context: Id, completion: usize) {
    if completion == 0 {
        return;
    }
    let queue = connection_groups()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&group)
        .map_or(0, |state| state.queue);
    let copied = copy_block(completion);
    let error = create_posix_error(DARWIN_ENOTSUP);
    dispatch_closure(queue, move || {
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*(copied as *const BlockHeader)).invoke) };
        invoke(copied, error);
        counted::release(error);
        release_block(copied);
    });
}

extern "C" fn group_reply(_group: Id, _inbound_message: Id, _outbound_message: Id, _content: Id) {}

extern "C" fn group_copy_protocol_metadata(_group: Id, _definition: Id) -> Id {
    0
}

extern "C" fn group_copy_protocol_metadata_for_message(_group: Id, _message: Id, _definition: Id) -> Id {
    0
}

extern "C" fn group_copy_remote_endpoint_for_message(_group: Id, _message: Id) -> Id {
    0
}

extern "C" fn group_copy_local_endpoint_for_message(_group: Id, _message: Id) -> Id {
    0
}

extern "C" fn group_copy_path_for_message(_group: Id, _message: Id) -> Id {
    0
}

extern "C" fn group_extract_connection(_group: Id, _endpoint: Id, _options: Id) -> Id {
    let _ = DARWIN_EINVAL;
    0
}

extern "C" fn group_extract_connection_for_message(_group: Id, _message: Id) -> Id {
    0
}

extern "C" fn group_reinsert_extracted_connection(_group: Id, _connection: Id) -> bool {
    false
}
