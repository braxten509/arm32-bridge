//! Shared in-process CoreMIDI state: clients, ports, endpoints, devices, entities, and properties.
//!
//! Used by `super::{devices, properties, routing}` to coordinate virtual MIDI routing, device
//! topology, thru connections, notifications, and property tables.
//!
//! Uses `crate::apple_objects::runtime::Id` and `crate::apple_system::mach::{block_copy,
//! block_release, BlockHeader}`.
//!
//! Main parts, in order: status and object-type constants, record structs, `MidiEngine`, and
//! `with_engine` / `notify_clients` / receiver helpers.

use super::conversion;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

pub(super) const PARAMETER_ERROR: i32 = -50;
pub(super) const INVALID_CLIENT: i32 = -10830;
pub(super) const INVALID_PORT: i32 = -10831;
pub(super) const WRONG_ENDPOINT_TYPE: i32 = -10832;
pub(super) const UNKNOWN_ENDPOINT: i32 = -10834;
pub(super) const UNKNOWN_PROPERTY: i32 = -10835;
pub(super) const WRONG_PROPERTY_TYPE: i32 = -10836;
pub(super) const OBJECT_NOT_FOUND: i32 = -10842;

pub(super) const OBJECT_TYPE_DEVICE: i32 = 0;
pub(super) const OBJECT_TYPE_ENTITY: i32 = 1;
pub(super) const OBJECT_TYPE_SOURCE: i32 = 2;
pub(super) const OBJECT_TYPE_DESTINATION: i32 = 3;
pub(super) const OBJECT_TYPE_EXTERNAL_DEVICE: i32 = 16;

pub(super) const NOTIFY_SETUP_CHANGED: i32 = 1;
pub(super) const NOTIFY_OBJECT_ADDED: i32 = 2;
pub(super) const NOTIFY_OBJECT_REMOVED: i32 = 3;

#[repr(C)]
pub(super) struct NotificationHeader {
    pub(super) message_id: i32,
    pub(super) message_size: u32,
}

/// C's `MIDIObjectAddRemoveNotification`, sent when an endpoint comes or goes.
#[repr(C)]
struct AddRemoveNotification {
    header: NotificationHeader,
    parent: u32,
    parent_type: i32,
    child: u32,
    child_type: i32,
}

/// `kMIDIObjectType_Other`: the parent of a virtual endpoint.
const OBJECT_TYPE_OTHER: i32 = -1;

#[repr(C)]
pub(super) struct SysexSendRequest {
    pub(super) destination: u32,
    pub(super) data: *const u8,
    pub(super) bytes_to_send: u32,
    pub(super) complete: u8,
    pub(super) reserved: [u8; 3],
    pub(super) completion_proc: usize,
    pub(super) completion_ref_con: usize,
}

#[repr(C)]
pub(super) struct SysexSendRequestUmp {
    pub(super) destination: u32,
    pub(super) words: *const u32,
    pub(super) words_to_send: u32,
    pub(super) complete: u8,
    pub(super) completion_proc: usize,
    pub(super) completion_ref_con: usize,
}

#[derive(Clone, Copy)]
pub(super) enum ReceiverTarget {
    None,
    LegacyProc { proc: usize, ref_con: usize },
    LegacyBlock { block: usize },
    EventBlock { block: usize, protocol: i32 },
}

#[derive(Default)]
pub(super) struct ObjectProperties {
    pub(super) strings: HashMap<String, String>,
    pub(super) integers: HashMap<String, i32>,
    pub(super) data_blobs: HashMap<String, Vec<u8>>,
    pub(super) dictionaries: HashMap<String, Id>,
    pub(super) ref_con_one: usize,
    pub(super) ref_con_two: usize,
}

pub(super) struct ClientRecord {
    pub(super) notify_proc: usize,
    pub(super) notify_ref_con: usize,
    pub(super) notify_block: usize,
}

pub(super) struct PortRecord {
    /// The client that made the port and takes it along when disposed.
    pub(super) client: u32,
    pub(super) is_input: bool,
    pub(super) receiver: ReceiverTarget,
    pub(super) connected_sources: Vec<(u32, usize)>,
}

pub(super) struct EndpointRecord {
    /// The client that made a virtual endpoint, or zero.
    pub(super) client: u32,
    pub(super) is_source: bool,
    pub(super) entity: u32,
    pub(super) receiver: ReceiverTarget,
}

pub(super) struct EntityRecord {
    pub(super) device: u32,
    pub(super) sources: Vec<u32>,
    pub(super) destinations: Vec<u32>,
}

pub(super) struct DeviceRecord {
    pub(super) entities: Vec<u32>,
}

pub(super) struct ThruRecord {
    pub(super) owner: String,
    pub(super) params_bytes: Vec<u8>,
    pub(super) sources: Vec<u32>,
    pub(super) destinations: Vec<u32>,
}

pub(super) struct MidiEngine {
    next_id: u32,
    next_unique_id: i32,
    pub(super) clients: HashMap<u32, ClientRecord>,
    pub(super) ports: HashMap<u32, PortRecord>,
    pub(super) endpoints: HashMap<u32, EndpointRecord>,
    pub(super) sources: Vec<u32>,
    pub(super) destinations: Vec<u32>,
    pub(super) entities: HashMap<u32, EntityRecord>,
    pub(super) devices: HashMap<u32, DeviceRecord>,
    pub(super) device_order: Vec<u32>,
    pub(super) external_device_order: Vec<u32>,
    pub(super) device_lists: HashMap<u32, Vec<u32>>,
    pub(super) thru_connections: HashMap<u32, ThruRecord>,
    pub(super) properties: HashMap<u32, ObjectProperties>,
    pub(super) object_types: HashMap<u32, i32>,
}

impl Default for MidiEngine {
    fn default() -> Self {
        Self {
            next_id: 1,
            next_unique_id: 1000,
            clients: HashMap::new(),
            ports: HashMap::new(),
            endpoints: HashMap::new(),
            sources: Vec::new(),
            destinations: Vec::new(),
            entities: HashMap::new(),
            devices: HashMap::new(),
            device_order: Vec::new(),
            external_device_order: Vec::new(),
            device_lists: HashMap::new(),
            thru_connections: HashMap::new(),
            properties: HashMap::new(),
            object_types: HashMap::new(),
        }
    }
}

impl MidiEngine {
    pub(super) fn allocate_object(&mut self, object_type: i32, name: Option<String>) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let unique = self.next_unique_id;
        self.next_unique_id = self.next_unique_id.wrapping_add(1);
        let mut props = ObjectProperties::default();
        props.integers.insert("uniqueID".to_string(), unique);
        if let Some(title) = name {
            props.strings.insert("name".to_string(), title.clone());
            props.strings.insert("displayName".to_string(), title);
        }
        self.properties.insert(id, props);
        self.object_types.insert(id, object_type);
        id
    }
}

static MIDI_ENGINE: Mutex<Option<MidiEngine>> = Mutex::new(None);

fn engine() -> MutexGuard<'static, Option<MidiEngine>> {
    MIDI_ENGINE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn with_engine<R>(action: impl FnOnce(&mut MidiEngine) -> R) -> R {
    let mut guard = engine();
    let state = guard.get_or_insert_with(MidiEngine::default);
    action(state)
}

/// Creates a virtual MIDI source endpoint inside the engine and returns its endpoint ID.
pub(super) fn create_virtual_source(name: &str, protocol: i32) -> u32 {
    with_engine(|state| {
        let id = state.allocate_object(OBJECT_TYPE_SOURCE, Some(name.to_string()));
        if let Some(props) = state.properties.get_mut(&id) {
            props.integers.insert("protocol".to_string(), protocol);
        }
        state.endpoints.insert(
            id,
            EndpointRecord {
                client: 0,
                is_source: true,
                entity: 0,
                receiver: ReceiverTarget::None,
            },
        );
        state.sources.push(id);
        id
    })
}

/// Creates a virtual MIDI destination endpoint inside the engine and returns its endpoint ID.
pub(super) fn create_virtual_destination(name: &str, protocol: i32, block: usize) -> u32 {
    let copied = if block != 0 {
        block_copy(block as *mut BlockHeader) as usize
    } else {
        0
    };
    let receiver = if copied != 0 {
        ReceiverTarget::EventBlock {
            block: copied,
            protocol,
        }
    } else {
        ReceiverTarget::None
    };
    with_engine(|state| {
        let id = state.allocate_object(OBJECT_TYPE_DESTINATION, Some(name.to_string()));
        if let Some(props) = state.properties.get_mut(&id) {
            props.integers.insert("protocol".to_string(), protocol);
        }
        state.endpoints.insert(
            id,
            EndpointRecord {
                client: 0,
                is_source: false,
                entity: 0,
                receiver,
            },
        );
        state.destinations.push(id);
        id
    })
}

/// Tells every client that something about the setup changed.
pub(super) fn notify_clients(message_id: i32) {
    let header = NotificationHeader {
        message_id,
        message_size: std::mem::size_of::<NotificationHeader>() as u32,
    };
    tell_clients(&header);
}

/// Tells every client that an endpoint was added or removed, with the whole C structure.
pub(super) fn notify_object(message_id: i32, child: u32, child_type: i32) {
    let notification = AddRemoveNotification {
        header: NotificationHeader {
            message_id,
            message_size: std::mem::size_of::<AddRemoveNotification>() as u32,
        },
        parent: 0,
        parent_type: OBJECT_TYPE_OTHER,
        child,
        child_type,
    };
    tell_clients(&notification.header);
}

/// Calls each client's callback with a notification that begins at `header`.
fn tell_clients(header: *const NotificationHeader) {
    let targets: Vec<(usize, usize, usize)> = with_engine(|state| {
        state
            .clients
            .values()
            .map(|client| {
                let copied = if client.notify_block != 0 {
                    block_copy(client.notify_block as *mut BlockHeader) as usize
                } else {
                    0
                };
                (client.notify_proc, client.notify_ref_con, copied)
            })
            .collect()
    });
    for (proc, ref_con, block) in targets {
        if block != 0 {
            let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
            let call: extern "C" fn(usize, *const NotificationHeader) = unsafe { std::mem::transmute(invoke) };
            call(block, header);
            block_release(block as *mut BlockHeader);
        } else if proc != 0 {
            let call: extern "C" fn(*const NotificationHeader, usize) = unsafe { std::mem::transmute(proc) };
            call(header, ref_con);
        }
    }
}

/// Copies a receiver's block so that it lives until the delivery that follows ends.
pub(super) fn snapshot_receiver(receiver: ReceiverTarget) -> ReceiverTarget {
    match receiver {
        ReceiverTarget::LegacyBlock { block } if block != 0 => ReceiverTarget::LegacyBlock {
            block: block_copy(block as *mut BlockHeader) as usize,
        },
        ReceiverTarget::EventBlock { block, protocol } if block != 0 => ReceiverTarget::EventBlock {
            block: block_copy(block as *mut BlockHeader) as usize,
            protocol,
        },
        other => other,
    }
}

pub(super) fn release_receiver(receiver: ReceiverTarget) {
    match receiver {
        ReceiverTarget::LegacyBlock { block } | ReceiverTarget::EventBlock { block, .. } if block != 0 => {
            block_release(block as *mut BlockHeader);
        }
        _ => {}
    }
}

/// Calls a block that takes a list and the source's reference, then releases it.
unsafe fn call_block(block: usize, list: *const u8, source_ref_con: usize) {
    let invoke = (*(block as *const BlockHeader)).invoke;
    let call: extern "C" fn(usize, *const u8, usize) = std::mem::transmute(invoke);
    call(block, list, source_ref_con);
    block_release(block as *mut BlockHeader);
}

/// Hands a `MIDIPacketList` to a receiver in the shape it asked for.
///
/// The receiver must come from `snapshot_receiver`.
pub(super) unsafe fn deliver_legacy_to(receiver: ReceiverTarget, packet_list: *const u8, source_ref_con: usize) {
    match receiver {
        ReceiverTarget::LegacyProc { proc, ref_con } if proc != 0 => {
            let call: extern "C" fn(*const u8, usize, usize) = std::mem::transmute(proc);
            call(packet_list, ref_con, source_ref_con);
        }
        ReceiverTarget::LegacyBlock { block } if block != 0 => call_block(block, packet_list, source_ref_con),
        ReceiverTarget::EventBlock { block, protocol } if block != 0 => {
            let mut messages = Vec::new();
            for (time, bytes) in conversion::read_packet_list(packet_list) {
                conversion::messages_from_bytes(time, &bytes, protocol, &mut messages);
            }
            let converted = conversion::event_list(protocol, &messages);
            call_block(block, converted.as_ptr(), source_ref_con);
        }
        _ => {}
    }
}

/// Hands a `MIDIEventList` to a receiver in the shape and protocol it asked for.
///
/// The receiver must come from `snapshot_receiver`.
pub(super) unsafe fn deliver_events_to(receiver: ReceiverTarget, event_list: *const u8, source_ref_con: usize) {
    let as_packets = || {
        let messages = conversion::read_event_list(event_list);
        conversion::packet_list(&conversion::packets_from_messages(&messages))
    };
    match receiver {
        ReceiverTarget::EventBlock { block, protocol } if block != 0 => {
            if event_list.cast::<i32>().read_unaligned() == protocol {
                call_block(block, event_list, source_ref_con);
            } else {
                let messages = conversion::translate(&conversion::read_event_list(event_list), protocol);
                let converted = conversion::event_list(protocol, &messages);
                call_block(block, converted.as_ptr(), source_ref_con);
            }
        }
        ReceiverTarget::LegacyProc { proc, ref_con } if proc != 0 => {
            let call: extern "C" fn(*const u8, usize, usize) = std::mem::transmute(proc);
            call(as_packets().as_ptr(), ref_con, source_ref_con);
        }
        ReceiverTarget::LegacyBlock { block } if block != 0 => {
            call_block(block, as_packets().as_ptr(), source_ref_con);
        }
        _ => {}
    }
}
