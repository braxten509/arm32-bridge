//! CoreMIDI client, port, virtual source/destination, and live packet/event-list delivery.
//!
//! Used by `super::register` so apps creating MIDI clients, input/output ports, virtual sources,
//! and virtual destinations can send and receive real MIDI messages inside the process.
//!
//! Uses `super::state`, `crate::apple::core_data::string`, `crate::apple_objects::runtime::Id`,
//! `crate::apple_system::mach::{block_copy, block_release, BlockHeader}`, and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `register`, client/port/endpoint lifecycle functions, and packet/event
//! send/receive delivery functions.

use super::state::{
    create_virtual_destination, create_virtual_source, deliver_events_to, deliver_legacy_to, notify_clients,
    notify_object, release_receiver, snapshot_receiver, with_engine, ClientRecord, EndpointRecord, PortRecord,
    ReceiverTarget, INVALID_CLIENT, INVALID_PORT, NOTIFY_OBJECT_ADDED, NOTIFY_OBJECT_REMOVED, NOTIFY_SETUP_CHANGED,
    OBJECT_NOT_FOUND, OBJECT_TYPE_DESTINATION, OBJECT_TYPE_SOURCE, PARAMETER_ERROR, UNKNOWN_ENDPOINT,
    WRONG_ENDPOINT_TYPE,
};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

/// Registers CoreMIDI client, port, virtual endpoint, and send/receive C functions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $func:expr),* $(,)?) => {
            $(registry.function($name, $func as usize);)*
        };
    }
    functions!(
        "MIDIClientCreate": client_create,
        "MIDIClientCreateWithBlock": client_create_with_block,
        "MIDIClientDispose": client_dispose,
        "MIDIInputPortCreate": input_port_create,
        "MIDIInputPortCreateWithBlock": input_port_create_with_block,
        "MIDIInputPortCreateWithProtocol": input_port_create_with_protocol,
        "MIDIOutputPortCreate": output_port_create,
        "MIDIPortDispose": port_dispose,
        "MIDIPortConnectSource": port_connect_source,
        "MIDIPortDisconnectSource": port_disconnect_source,
        "MIDISourceCreate": source_create,
        "MIDISourceCreateWithProtocol": source_create_with_protocol,
        "MIDIDestinationCreate": destination_create,
        "MIDIDestinationCreateWithBlock": destination_create_with_block,
        "MIDIDestinationCreateWithProtocol": destination_create_with_protocol,
        "MIDIEndpointDispose": endpoint_dispose,
        "MIDIEndpointGetEntity": endpoint_get_entity,
        "MIDIEndpointGetRefCons": endpoint_get_ref_cons,
        "MIDIEndpointSetRefCons": endpoint_set_ref_cons,
        "MIDISend": midi_send,
        "MIDIReceived": midi_received,
        "MIDISendEventList": midi_send_event_list,
        "MIDIReceivedEventList": midi_received_event_list,
        "MIDIFlushOutput": midi_flush_output,
        "MIDIRestart": midi_restart,
    );
}

extern "C" fn client_create(name: Id, notify_proc: usize, notify_ref_con: usize, out_client: *mut u32) -> i32 {
    if out_client.is_null() {
        return PARAMETER_ERROR;
    }
    let id = with_engine(|state| {
        let id = state.allocate_object(-1, Some(string::get(name)));
        state.clients.insert(
            id,
            ClientRecord {
                notify_proc,
                notify_ref_con,
                notify_block: 0,
            },
        );
        id
    });
    unsafe { *out_client = id };
    0
}

extern "C" fn client_create_with_block(name: Id, out_client: *mut u32, notify_block: usize) -> i32 {
    if out_client.is_null() {
        return PARAMETER_ERROR;
    }
    let copied = if notify_block != 0 {
        block_copy(notify_block as *mut BlockHeader) as usize
    } else {
        0
    };
    let id = with_engine(|state| {
        let id = state.allocate_object(-1, Some(string::get(name)));
        state.clients.insert(
            id,
            ClientRecord {
                notify_proc: 0,
                notify_ref_con: 0,
                notify_block: copied,
            },
        );
        id
    });
    unsafe { *out_client = id };
    0
}

/// Disposes a client with every port and virtual endpoint it made, so their callbacks stop.
extern "C" fn client_dispose(client: u32) -> i32 {
    let removed = with_engine(|state| {
        let record = state.clients.remove(&client)?;
        state.properties.remove(&client);
        let owned = |owner: u32| owner == client;
        let ports: Vec<u32> = state
            .ports
            .iter()
            .filter(|(_, port)| owned(port.client))
            .map(|(&id, _)| id)
            .collect();
        let endpoints: Vec<u32> = state
            .endpoints
            .iter()
            .filter(|(_, endpoint)| owned(endpoint.client))
            .map(|(&id, _)| id)
            .collect();
        Some((record, ports, endpoints))
    });
    let Some((record, ports, endpoints)) = removed else {
        return INVALID_CLIENT;
    };
    for port in ports {
        port_dispose(port);
    }
    if record.notify_block != 0 {
        block_release(record.notify_block as *mut BlockHeader);
    }
    for endpoint in endpoints {
        endpoint_dispose(endpoint);
    }
    0
}

/// Records which client made a virtual endpoint and tells every client that it came.
fn endpoint_added(client: u32, endpoint: u32, object_type: i32) {
    with_engine(|state| {
        if let Some(record) = state.endpoints.get_mut(&endpoint) {
            record.client = client;
        }
    });
    notify_object(NOTIFY_OBJECT_ADDED, endpoint, object_type);
}

extern "C" fn input_port_create(
    client: u32,
    port_name: Id,
    read_proc: usize,
    ref_con: usize,
    out_port: *mut u32,
) -> i32 {
    if out_port.is_null() {
        return PARAMETER_ERROR;
    }
    let created = with_engine(|state| {
        if !state.clients.contains_key(&client) {
            return None;
        }
        let id = state.allocate_object(-1, Some(string::get(port_name)));
        state.ports.insert(
            id,
            PortRecord {
                client,
                is_input: true,
                receiver: ReceiverTarget::LegacyProc {
                    proc: read_proc,
                    ref_con,
                },
                connected_sources: Vec::new(),
            },
        );
        Some(id)
    });
    let Some(id) = created else {
        return PARAMETER_ERROR;
    };
    unsafe { *out_port = id };
    0
}

extern "C" fn input_port_create_with_block(client: u32, port_name: Id, out_port: *mut u32, read_block: usize) -> i32 {
    if out_port.is_null() {
        return PARAMETER_ERROR;
    }
    let copied = if read_block != 0 {
        block_copy(read_block as *mut BlockHeader) as usize
    } else {
        0
    };
    let created = with_engine(|state| {
        if !state.clients.contains_key(&client) {
            return None;
        }
        let id = state.allocate_object(-1, Some(string::get(port_name)));
        state.ports.insert(
            id,
            PortRecord {
                client,
                is_input: true,
                receiver: ReceiverTarget::LegacyBlock { block: copied },
                connected_sources: Vec::new(),
            },
        );
        Some(id)
    });
    let Some(id) = created else {
        if copied != 0 {
            block_release(copied as *mut BlockHeader);
        }
        return PARAMETER_ERROR;
    };
    unsafe { *out_port = id };
    0
}

extern "C" fn input_port_create_with_protocol(
    client: u32,
    port_name: Id,
    protocol: i32,
    out_port: *mut u32,
    receive_block: usize,
) -> i32 {
    if out_port.is_null() {
        return PARAMETER_ERROR;
    }
    let copied = if receive_block != 0 {
        block_copy(receive_block as *mut BlockHeader) as usize
    } else {
        0
    };
    let created = with_engine(|state| {
        if !state.clients.contains_key(&client) {
            return None;
        }
        let id = state.allocate_object(-1, Some(string::get(port_name)));
        if let Some(props) = state.properties.get_mut(&id) {
            props.integers.insert("protocol".to_string(), protocol);
        }
        state.ports.insert(
            id,
            PortRecord {
                client,
                is_input: true,
                receiver: ReceiverTarget::EventBlock {
                    block: copied,
                    protocol,
                },
                connected_sources: Vec::new(),
            },
        );
        Some(id)
    });
    let Some(id) = created else {
        if copied != 0 {
            block_release(copied as *mut BlockHeader);
        }
        return PARAMETER_ERROR;
    };
    unsafe { *out_port = id };
    0
}

extern "C" fn output_port_create(client: u32, port_name: Id, out_port: *mut u32) -> i32 {
    if out_port.is_null() {
        return PARAMETER_ERROR;
    }
    let created = with_engine(|state| {
        if !state.clients.contains_key(&client) {
            return None;
        }
        let id = state.allocate_object(-1, Some(string::get(port_name)));
        state.ports.insert(
            id,
            PortRecord {
                client,
                is_input: false,
                receiver: ReceiverTarget::None,
                connected_sources: Vec::new(),
            },
        );
        Some(id)
    });
    let Some(id) = created else {
        return PARAMETER_ERROR;
    };
    unsafe { *out_port = id };
    0
}

extern "C" fn port_dispose(port: u32) -> i32 {
    let removed = with_engine(|state| {
        state.properties.remove(&port);
        state.ports.remove(&port)
    });
    if let Some(record) = removed {
        release_receiver(record.receiver);
        0
    } else {
        PARAMETER_ERROR
    }
}

extern "C" fn port_connect_source(port: u32, source: u32, conn_ref_con: usize) -> i32 {
    with_engine(|state| {
        if !state.endpoints.get(&source).is_some_and(|endpoint| endpoint.is_source) {
            return PARAMETER_ERROR;
        }
        let Some(port_record) = state.ports.get_mut(&port) else {
            return INVALID_PORT;
        };
        if !port_record.is_input {
            return INVALID_PORT;
        }
        if !port_record
            .connected_sources
            .iter()
            .any(|&(existing, _)| existing == source)
        {
            port_record.connected_sources.push((source, conn_ref_con));
        }
        0
    })
}

extern "C" fn port_disconnect_source(port: u32, source: u32) -> i32 {
    with_engine(|state| {
        let Some(port_record) = state.ports.get_mut(&port) else {
            return INVALID_PORT;
        };
        let before = port_record.connected_sources.len();
        port_record
            .connected_sources
            .retain(|&(existing, _)| existing != source);
        if port_record.connected_sources.len() == before {
            PARAMETER_ERROR
        } else {
            0
        }
    })
}

extern "C" fn source_create(client: u32, name: Id, out_source: *mut u32) -> i32 {
    source_create_with_protocol(client, name, 1, out_source)
}

extern "C" fn source_create_with_protocol(client: u32, name: Id, protocol: i32, out_source: *mut u32) -> i32 {
    if out_source.is_null() {
        return PARAMETER_ERROR;
    }
    let id = create_virtual_source(&string::get(name), protocol);
    unsafe { *out_source = id };
    endpoint_added(client, id, OBJECT_TYPE_SOURCE);
    0
}

extern "C" fn destination_create(
    client: u32,
    name: Id,
    read_proc: usize,
    ref_con: usize,
    out_destination: *mut u32,
) -> i32 {
    if out_destination.is_null() {
        return PARAMETER_ERROR;
    }
    let id = with_engine(|state| {
        let id = state.allocate_object(OBJECT_TYPE_DESTINATION, Some(string::get(name)));
        state.endpoints.insert(
            id,
            EndpointRecord {
                client: 0,
                is_source: false,
                entity: 0,
                receiver: ReceiverTarget::LegacyProc {
                    proc: read_proc,
                    ref_con,
                },
            },
        );
        state.destinations.push(id);
        id
    });
    unsafe { *out_destination = id };
    endpoint_added(client, id, OBJECT_TYPE_DESTINATION);
    0
}

extern "C" fn destination_create_with_block(
    client: u32,
    name: Id,
    out_destination: *mut u32,
    read_block: usize,
) -> i32 {
    if out_destination.is_null() {
        return PARAMETER_ERROR;
    }
    let copied = if read_block != 0 {
        block_copy(read_block as *mut BlockHeader) as usize
    } else {
        0
    };
    let id = with_engine(|state| {
        let id = state.allocate_object(OBJECT_TYPE_DESTINATION, Some(string::get(name)));
        state.endpoints.insert(
            id,
            EndpointRecord {
                client: 0,
                is_source: false,
                entity: 0,
                receiver: ReceiverTarget::LegacyBlock { block: copied },
            },
        );
        state.destinations.push(id);
        id
    });
    unsafe { *out_destination = id };
    endpoint_added(client, id, OBJECT_TYPE_DESTINATION);
    0
}

extern "C" fn destination_create_with_protocol(
    client: u32,
    name: Id,
    protocol: i32,
    out_destination: *mut u32,
    receive_block: usize,
) -> i32 {
    if out_destination.is_null() {
        return PARAMETER_ERROR;
    }
    let id = create_virtual_destination(&string::get(name), protocol, receive_block);
    unsafe { *out_destination = id };
    endpoint_added(client, id, OBJECT_TYPE_DESTINATION);
    0
}

extern "C" fn endpoint_dispose(endpoint: u32) -> i32 {
    let removed = with_engine(|state| {
        state.sources.retain(|&id| id != endpoint);
        state.destinations.retain(|&id| id != endpoint);
        state.properties.remove(&endpoint);
        state.object_types.remove(&endpoint);
        state.endpoints.remove(&endpoint)
    });
    if let Some(record) = removed {
        release_receiver(record.receiver);
        let object_type = match record.is_source {
            true => OBJECT_TYPE_SOURCE,
            false => OBJECT_TYPE_DESTINATION,
        };
        notify_object(NOTIFY_OBJECT_REMOVED, endpoint, object_type);
        0
    } else {
        PARAMETER_ERROR
    }
}

extern "C" fn endpoint_get_entity(endpoint: u32, out_entity: *mut u32) -> i32 {
    if out_entity.is_null() {
        return PARAMETER_ERROR;
    }
    with_engine(|state| {
        let Some(record) = state.endpoints.get(&endpoint) else {
            return OBJECT_NOT_FOUND;
        };
        if record.entity == 0 {
            return OBJECT_NOT_FOUND;
        }
        unsafe { *out_entity = record.entity };
        0
    })
}

extern "C" fn endpoint_get_ref_cons(endpoint: u32, ref_one: *mut usize, ref_two: *mut usize) -> i32 {
    with_engine(|state| {
        let Some(props) = state.properties.get(&endpoint) else {
            return UNKNOWN_ENDPOINT;
        };
        if !ref_one.is_null() {
            unsafe { *ref_one = props.ref_con_one };
        }
        if !ref_two.is_null() {
            unsafe { *ref_two = props.ref_con_two };
        }
        0
    })
}

extern "C" fn endpoint_set_ref_cons(endpoint: u32, ref_one: usize, ref_two: usize) -> i32 {
    with_engine(|state| {
        let Some(props) = state.properties.get_mut(&endpoint) else {
            return UNKNOWN_ENDPOINT;
        };
        props.ref_con_one = ref_one;
        props.ref_con_two = ref_two;
        0
    })
}

pub(super) unsafe extern "C" fn midi_send(_port: u32, destination: u32, packet_list: *const u8) -> i32 {
    if packet_list.is_null() {
        return PARAMETER_ERROR;
    }
    if destination == 0 {
        return 0;
    }
    let receiver = with_engine(|state| {
        let endpoint = state.endpoints.get(&destination)?;
        if endpoint.is_source {
            return Some(Err(WRONG_ENDPOINT_TYPE));
        }
        Some(Ok(snapshot_receiver(endpoint.receiver)))
    });
    match receiver {
        Some(Ok(target)) => {
            deliver_legacy_to(target, packet_list, 0);
            0
        }
        Some(Err(code)) => code,
        None => UNKNOWN_ENDPOINT,
    }
}

unsafe extern "C" fn midi_received(source: u32, packet_list: *const u8) -> i32 {
    if packet_list.is_null() {
        return PARAMETER_ERROR;
    }
    let (port_targets, thru_destinations) = with_engine(|state| {
        let mut targets = Vec::new();
        for port in state.ports.values() {
            if port.is_input {
                for &(connected_source, conn_ref_con) in &port.connected_sources {
                    if connected_source == source {
                        targets.push((snapshot_receiver(port.receiver), conn_ref_con));
                    }
                }
            }
        }
        let mut thru = Vec::new();
        for connection in state.thru_connections.values() {
            if connection.sources.contains(&source) {
                for &dest in &connection.destinations {
                    if let Some(endpoint) = state.endpoints.get(&dest) {
                        if !endpoint.is_source {
                            thru.push(snapshot_receiver(endpoint.receiver));
                        }
                    }
                }
            }
        }
        (targets, thru)
    });
    for (receiver, conn_ref_con) in port_targets {
        deliver_legacy_to(receiver, packet_list, conn_ref_con);
    }
    for receiver in thru_destinations {
        deliver_legacy_to(receiver, packet_list, 0);
    }
    0
}

pub(super) unsafe extern "C" fn midi_send_event_list(_port: u32, destination: u32, event_list: *const u8) -> i32 {
    if event_list.is_null() {
        return PARAMETER_ERROR;
    }
    if destination == 0 {
        return 0;
    }
    let receiver = with_engine(|state| {
        let endpoint = state.endpoints.get(&destination)?;
        if endpoint.is_source {
            return Some(Err(WRONG_ENDPOINT_TYPE));
        }
        Some(Ok(snapshot_receiver(endpoint.receiver)))
    });
    match receiver {
        Some(Ok(target)) => {
            deliver_events_to(target, event_list, 0);
            0
        }
        Some(Err(code)) => code,
        None => UNKNOWN_ENDPOINT,
    }
}

unsafe extern "C" fn midi_received_event_list(source: u32, event_list: *const u8) -> i32 {
    if event_list.is_null() {
        return PARAMETER_ERROR;
    }
    let (port_targets, thru_destinations) = with_engine(|state| {
        let mut targets = Vec::new();
        for port in state.ports.values() {
            if port.is_input {
                for &(connected_source, conn_ref_con) in &port.connected_sources {
                    if connected_source == source {
                        targets.push((snapshot_receiver(port.receiver), conn_ref_con));
                    }
                }
            }
        }
        let mut thru = Vec::new();
        for connection in state.thru_connections.values() {
            if connection.sources.contains(&source) {
                for &dest in &connection.destinations {
                    if let Some(endpoint) = state.endpoints.get(&dest) {
                        if !endpoint.is_source {
                            thru.push(snapshot_receiver(endpoint.receiver));
                        }
                    }
                }
            }
        }
        (targets, thru)
    });
    for (receiver, conn_ref_con) in port_targets {
        deliver_events_to(receiver, event_list, conn_ref_con);
    }
    for receiver in thru_destinations {
        deliver_events_to(receiver, event_list, 0);
    }
    0
}

extern "C" fn midi_flush_output(_endpoint: u32) -> i32 {
    0
}

extern "C" fn midi_restart() -> i32 {
    notify_clients(NOTIFY_SETUP_CHANGED);
    0
}
