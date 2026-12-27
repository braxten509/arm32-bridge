//! CoreMIDI clients, ports and virtual endpoints: making, joining, listing and disposing them.
//!
//! Used by `super::register`. Uses the object table and notifications of `super`, and `crate::apple_objects`.
//!
//! Main parts, in order: clients, ports and their connections, destinations and sources, and the counts
//! and lookups by index.

use super::{
    copy_block, new_object, notify_endpoint_change, release_object_resources, release_receive, state, NotifyCallback,
    ObjectKind, ReceiveCallback, INVALID_CLIENT, INVALID_PORT, NOTIFY_OBJECT_ADDED, NOTIFY_OBJECT_REMOVED, STATUS_OK,
    UNKNOWN_ENDPOINT, WRONG_ENDPOINT_TYPE,
};
use crate::apple_objects::runtime::Id;

pub(super) unsafe extern "C" fn client_create(
    name: Id,
    notify_proc: usize,
    notify_ref_con: usize,
    out_client: *mut u32,
) -> i32 {
    if out_client.is_null() {
        return INVALID_CLIENT;
    }
    let notify = if notify_proc != 0 {
        NotifyCallback::Proc {
            proc_pointer: notify_proc,
            ref_con: notify_ref_con,
        }
    } else {
        NotifyCallback::None
    };
    let (handle, object) = new_object(ObjectKind::Client, 0, name, notify, ReceiveCallback::None);
    state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .objects
        .insert(handle, object);
    *out_client = handle;
    STATUS_OK
}

pub(super) unsafe extern "C" fn client_create_with_block(name: Id, out_client: *mut u32, notify_block: usize) -> i32 {
    if out_client.is_null() {
        return INVALID_CLIENT;
    }
    let copied = copy_block(notify_block);
    let notify = if copied != 0 {
        NotifyCallback::Block(copied)
    } else {
        NotifyCallback::None
    };
    let (handle, object) = new_object(ObjectKind::Client, 0, name, notify, ReceiveCallback::None);
    state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .objects
        .insert(handle, object);
    *out_client = handle;
    STATUS_OK
}

pub(super) unsafe extern "C" fn client_dispose(client: u32) -> i32 {
    let removed = {
        let mut guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !guard
            .objects
            .get(&client)
            .is_some_and(|item| item.kind == ObjectKind::Client)
        {
            return INVALID_CLIENT;
        }
        let owned: Vec<u32> = guard
            .objects
            .iter()
            .filter_map(|(&id, item)| (id == client || item.client == client).then_some(id))
            .collect();
        guard.sources.retain(|id| !owned.contains(id));
        guard.destinations.retain(|id| !owned.contains(id));
        for item in guard.objects.values_mut() {
            item.connected_sources.retain(|source, _| !owned.contains(source));
        }
        let mut disposed = Vec::with_capacity(owned.len());
        for id in owned {
            if let Some(item) = guard.objects.remove(&id) {
                disposed.push(item);
            }
        }
        disposed
    };
    for item in removed {
        release_object_resources(item);
    }
    STATUS_OK
}

unsafe fn insert_owned_object(
    client: u32,
    kind: ObjectKind,
    name: Id,
    receive: ReceiveCallback,
    protocol: Option<i32>,
    out: *mut u32,
) -> Result<u32, i32> {
    if out.is_null() {
        return Err(INVALID_PORT);
    }
    let mut guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !guard
        .objects
        .get(&client)
        .is_some_and(|item| item.kind == ObjectKind::Client)
    {
        return Err(INVALID_CLIENT);
    }
    let (handle, mut object) = new_object(kind, client, name, NotifyCallback::None, receive);
    if let Some(proto) = protocol {
        object.integers.insert("protocolID".to_string(), proto);
    }
    guard.objects.insert(handle, object);
    match kind {
        ObjectKind::Source => guard.sources.push(handle),
        ObjectKind::Destination => guard.destinations.push(handle),
        _ => {}
    }
    *out = handle;
    Ok(handle)
}

pub(super) unsafe extern "C" fn input_port_create(
    client: u32,
    port_name: Id,
    read_proc: usize,
    ref_con: usize,
    out_port: *mut u32,
) -> i32 {
    let receive = if read_proc != 0 {
        ReceiveCallback::ReadProc {
            proc_pointer: read_proc,
            ref_con,
        }
    } else {
        ReceiveCallback::None
    };
    match insert_owned_object(client, ObjectKind::InputPort, port_name, receive, None, out_port) {
        Ok(_) => STATUS_OK,
        Err(status) => status,
    }
}

pub(super) unsafe extern "C" fn input_port_create_with_block(
    client: u32,
    port_name: Id,
    out_port: *mut u32,
    read_block: usize,
) -> i32 {
    let copied = copy_block(read_block);
    let receive = if copied != 0 {
        ReceiveCallback::ReadBlock(copied)
    } else {
        ReceiveCallback::None
    };
    match insert_owned_object(client, ObjectKind::InputPort, port_name, receive, None, out_port) {
        Ok(_) => STATUS_OK,
        Err(status) => {
            release_receive(receive);
            status
        }
    }
}

pub(super) unsafe extern "C" fn input_port_create_with_protocol(
    client: u32,
    port_name: Id,
    protocol: i32,
    out_port: *mut u32,
    receive_block: usize,
) -> i32 {
    let copied = copy_block(receive_block);
    let receive = if copied != 0 {
        ReceiveCallback::ReceiveBlock {
            block: copied,
            protocol,
        }
    } else {
        ReceiveCallback::None
    };
    match insert_owned_object(
        client,
        ObjectKind::InputPort,
        port_name,
        receive,
        Some(protocol),
        out_port,
    ) {
        Ok(_) => STATUS_OK,
        Err(status) => {
            release_receive(receive);
            status
        }
    }
}

pub(super) unsafe extern "C" fn output_port_create(client: u32, port_name: Id, out_port: *mut u32) -> i32 {
    match insert_owned_object(
        client,
        ObjectKind::OutputPort,
        port_name,
        ReceiveCallback::None,
        None,
        out_port,
    ) {
        Ok(_) => STATUS_OK,
        Err(status) => status,
    }
}

pub(super) unsafe extern "C" fn port_dispose(port: u32) -> i32 {
    let removed = {
        let mut guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let is_port = guard
            .objects
            .get(&port)
            .is_some_and(|item| matches!(item.kind, ObjectKind::InputPort | ObjectKind::OutputPort));
        if !is_port {
            return INVALID_PORT;
        }
        guard.objects.remove(&port)
    };
    if let Some(item) = removed {
        release_object_resources(item);
    }
    STATUS_OK
}

pub(super) unsafe extern "C" fn port_connect_source(port: u32, source: u32, conn_ref_con: usize) -> i32 {
    let mut guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(source_kind) = guard.objects.get(&source).map(|item| item.kind) else {
        return UNKNOWN_ENDPOINT;
    };
    if source_kind != ObjectKind::Source {
        return WRONG_ENDPOINT_TYPE;
    }
    let Some(port_object) = guard.objects.get_mut(&port) else {
        return INVALID_PORT;
    };
    if port_object.kind != ObjectKind::InputPort {
        return INVALID_PORT;
    }
    port_object.connected_sources.insert(source, conn_ref_con);
    STATUS_OK
}

pub(super) unsafe extern "C" fn port_disconnect_source(port: u32, source: u32) -> i32 {
    let mut guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(port_object) = guard.objects.get_mut(&port) else {
        return INVALID_PORT;
    };
    if port_object.kind != ObjectKind::InputPort {
        return INVALID_PORT;
    }
    if port_object.connected_sources.remove(&source).is_none() {
        return UNKNOWN_ENDPOINT;
    }
    STATUS_OK
}

pub(super) unsafe extern "C" fn destination_create(
    client: u32,
    name: Id,
    read_proc: usize,
    ref_con: usize,
    out_destination: *mut u32,
) -> i32 {
    let receive = if read_proc != 0 {
        ReceiveCallback::ReadProc {
            proc_pointer: read_proc,
            ref_con,
        }
    } else {
        ReceiveCallback::None
    };
    match insert_owned_object(client, ObjectKind::Destination, name, receive, None, out_destination) {
        Ok(handle) => {
            notify_endpoint_change(NOTIFY_OBJECT_ADDED, handle, ObjectKind::Destination);
            STATUS_OK
        }
        Err(status) => status,
    }
}

pub(super) unsafe extern "C" fn destination_create_with_block(
    client: u32,
    name: Id,
    out_destination: *mut u32,
    read_block: usize,
) -> i32 {
    let copied = copy_block(read_block);
    let receive = if copied != 0 {
        ReceiveCallback::ReadBlock(copied)
    } else {
        ReceiveCallback::None
    };
    match insert_owned_object(client, ObjectKind::Destination, name, receive, None, out_destination) {
        Ok(handle) => {
            notify_endpoint_change(NOTIFY_OBJECT_ADDED, handle, ObjectKind::Destination);
            STATUS_OK
        }
        Err(status) => {
            release_receive(receive);
            status
        }
    }
}

pub(super) unsafe extern "C" fn destination_create_with_protocol(
    client: u32,
    name: Id,
    protocol: i32,
    out_destination: *mut u32,
    receive_block: usize,
) -> i32 {
    let copied = copy_block(receive_block);
    let receive = if copied != 0 {
        ReceiveCallback::ReceiveBlock {
            block: copied,
            protocol,
        }
    } else {
        ReceiveCallback::None
    };
    match insert_owned_object(
        client,
        ObjectKind::Destination,
        name,
        receive,
        Some(protocol),
        out_destination,
    ) {
        Ok(handle) => {
            notify_endpoint_change(NOTIFY_OBJECT_ADDED, handle, ObjectKind::Destination);
            STATUS_OK
        }
        Err(status) => {
            release_receive(receive);
            status
        }
    }
}

pub(super) unsafe extern "C" fn source_create(client: u32, name: Id, out_source: *mut u32) -> i32 {
    match insert_owned_object(
        client,
        ObjectKind::Source,
        name,
        ReceiveCallback::None,
        None,
        out_source,
    ) {
        Ok(handle) => {
            notify_endpoint_change(NOTIFY_OBJECT_ADDED, handle, ObjectKind::Source);
            STATUS_OK
        }
        Err(status) => status,
    }
}

pub(super) unsafe extern "C" fn source_create_with_protocol(
    client: u32,
    name: Id,
    protocol: i32,
    out_source: *mut u32,
) -> i32 {
    match insert_owned_object(
        client,
        ObjectKind::Source,
        name,
        ReceiveCallback::None,
        Some(protocol),
        out_source,
    ) {
        Ok(handle) => {
            notify_endpoint_change(NOTIFY_OBJECT_ADDED, handle, ObjectKind::Source);
            STATUS_OK
        }
        Err(status) => status,
    }
}

pub(super) unsafe extern "C" fn endpoint_dispose(endpoint: u32) -> i32 {
    let removed = {
        let mut guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let is_endpoint = guard
            .objects
            .get(&endpoint)
            .is_some_and(|item| matches!(item.kind, ObjectKind::Source | ObjectKind::Destination));
        if !is_endpoint {
            return UNKNOWN_ENDPOINT;
        }
        guard.sources.retain(|&id| id != endpoint);
        guard.destinations.retain(|&id| id != endpoint);
        for item in guard.objects.values_mut() {
            item.connected_sources.remove(&endpoint);
        }
        guard.objects.remove(&endpoint)
    };
    if let Some(item) = removed {
        let kind = item.kind;
        release_object_resources(item);
        notify_endpoint_change(NOTIFY_OBJECT_REMOVED, endpoint, kind);
    }
    STATUS_OK
}

pub(super) extern "C" fn number_of_destinations() -> usize {
    state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .destinations
        .len()
}

pub(super) extern "C" fn number_of_sources() -> usize {
    state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .sources
        .len()
}

pub(super) extern "C" fn get_destination(index: usize) -> u32 {
    state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .destinations
        .get(index)
        .copied()
        .unwrap_or(0)
}

pub(super) extern "C" fn get_source(index: usize) -> u32 {
    state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .sources
        .get(index)
        .copied()
        .unwrap_or(0)
}

pub(super) extern "C" fn zero_count() -> usize {
    0
}

pub(super) extern "C" fn zero_endpoint(_index: usize) -> u32 {
    0
}
