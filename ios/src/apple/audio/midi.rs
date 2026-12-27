//! CoreMIDI: the shared object table, the C entry points and the notifications to clients.
//!
//! Used by `crate::apple::register`. Uses `crate::apple::core_data::string`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: status and notification constants, the object state table, `register`, new and
//! released objects, and notifications. Its jobs live in `midi/`: `objects` (clients, ports, endpoints),
//! `delivery` (sending and receiving), `universal_packets` (MIDI 1.0 bytes to and from event words),
//! `properties`, and `packet_lists` (building packet and event lists).

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

mod delivery;
mod objects;
mod packet_lists;
mod properties;
mod universal_packets;

use delivery::{flush_output, midi_received, midi_received_event_list, midi_restart, midi_send, midi_send_event_list};
use objects::{
    client_create, client_create_with_block, client_dispose, destination_create, destination_create_with_block,
    destination_create_with_protocol, endpoint_dispose, get_destination, get_source, input_port_create,
    input_port_create_with_block, input_port_create_with_protocol, number_of_destinations, number_of_sources,
    output_port_create, port_connect_source, port_disconnect_source, port_dispose, source_create,
    source_create_with_protocol, zero_count, zero_endpoint,
};
use packet_lists::{add_event_packet, add_packet, start_event_list, start_packets};
use properties::{
    find_by_unique_id, get_data_property, get_dictionary_property, get_integer_property, get_properties,
    get_string_property, remove_property, set_data_property, set_dictionary_property, set_integer_property,
    set_string_property,
};

const STATUS_OK: i32 = 0;
const INVALID_CLIENT: i32 = -10830;
const INVALID_PORT: i32 = -10831;
const WRONG_ENDPOINT_TYPE: i32 = -10832;
const UNKNOWN_ENDPOINT: i32 = -10834;
const UNKNOWN_PROPERTY: i32 = -10835;
const WRONG_PROPERTY_TYPE: i32 = -10836;
const OBJECT_NOT_FOUND: i32 = -10842;

const NOTIFY_SETUP_CHANGED: i32 = 1;
const NOTIFY_OBJECT_ADDED: i32 = 2;
const NOTIFY_OBJECT_REMOVED: i32 = 3;
const NOTIFY_PROPERTY_CHANGED: i32 = 4;

const OBJECT_TYPE_SOURCE: i32 = 2;
const OBJECT_TYPE_DESTINATION: i32 = 3;

const PROTOCOL_MIDI_1_0: i32 = 1;

/// Packet list layout: `numPackets` (4 bytes), then 4-byte-aligned packets (`timeStamp: u64`, `length: u16`, `data`).
const LENGTH_OFFSET: usize = 8;
const BYTES_OFFSET: usize = 10;
const PACKET_STEP: usize = 4;
const FIRST_PACKET: usize = 4;

/// Event list layout: `protocol: i32`, `numPackets: u32`, then 4-byte-aligned packets (`timeStamp: u64`, `wordCount: u32`, `words`).
const EVENT_LIST_COUNT_OFFSET: usize = 4;
const FIRST_EVENT_PACKET: usize = 8;
const EVENT_WORD_COUNT_OFFSET: usize = 8;
const EVENT_WORDS_OFFSET: usize = 12;
const MAXIMUM_EVENT_WORDS: usize = 64;
const EVENT_WORD_BYTES: usize = 4;
const SYSTEM_EXCLUSIVE: u8 = 0xF0;

type NotifyProc = unsafe extern "C" fn(*const MidiNotification, *mut libc::c_void);
type NotifyBlockInvoke = unsafe extern "C" fn(usize, *const MidiNotification);
type ReadProc = unsafe extern "C" fn(*const u8, *mut libc::c_void, *mut libc::c_void);
type ReadBlockInvoke = unsafe extern "C" fn(usize, *const u8, *mut libc::c_void);
type ReceiveBlockInvoke = unsafe extern "C" fn(usize, *const u8, *mut libc::c_void);

#[repr(C)]
struct MidiNotification {
    message_id: i32,
    message_size: u32,
}

#[repr(C)]
struct MidiObjectAddRemoveNotification {
    message_id: i32,
    message_size: u32,
    parent: u32,
    parent_type: i32,
    child: u32,
    child_type: i32,
}

#[repr(C)]
struct MidiObjectPropertyChangeNotification {
    message_id: i32,
    message_size: u32,
    object: u32,
    object_type: i32,
    property_name: Id,
}

#[derive(Clone, Copy)]
enum NotifyCallback {
    None,
    Proc { proc_pointer: usize, ref_con: usize },
    Block(usize),
}

#[derive(Clone, Copy)]
enum ReceiveCallback {
    None,
    ReadProc { proc_pointer: usize, ref_con: usize },
    ReadBlock(usize),
    ReceiveBlock { block: usize, protocol: i32 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ObjectKind {
    Client,
    InputPort,
    OutputPort,
    Source,
    Destination,
}

impl ObjectKind {
    fn midi_object_type(self) -> i32 {
        match self {
            Self::Source => OBJECT_TYPE_SOURCE,
            Self::Destination => OBJECT_TYPE_DESTINATION,
            Self::Client | Self::InputPort | Self::OutputPort => -1,
        }
    }
}

struct MidiObject {
    kind: ObjectKind,
    client: u32,
    unique_id: i32,
    notify: NotifyCallback,
    receive: ReceiveCallback,
    connected_sources: HashMap<u32, usize>,
    strings: HashMap<String, String>,
    integers: HashMap<String, i32>,
    blobs: HashMap<String, Vec<u8>>,
    dictionaries: HashMap<String, Id>,
}

#[derive(Default)]
struct MidiState {
    objects: HashMap<u32, MidiObject>,
    sources: Vec<u32>,
    destinations: Vec<u32>,
}

static NEXT_OBJECT_ID: AtomicU32 = AtomicU32::new(1);
static NEXT_UNIQUE_ID: AtomicI32 = AtomicI32::new(1000);
static STATE: OnceLock<Mutex<MidiState>> = OnceLock::new();

fn state() -> &'static Mutex<MidiState> {
    STATE.get_or_init(|| Mutex::new(MidiState::default()))
}

/// Registers CoreMIDI C entry points and standard property name constants.
pub fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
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
        "MIDIDestinationCreate": destination_create,
        "MIDIDestinationCreateWithBlock": destination_create_with_block,
        "MIDIDestinationCreateWithProtocol": destination_create_with_protocol,
        "MIDISourceCreate": source_create,
        "MIDISourceCreateWithProtocol": source_create_with_protocol,
        "MIDIEndpointDispose": endpoint_dispose,
        "MIDISend": midi_send,
        "MIDIReceived": midi_received,
        "MIDISendEventList": midi_send_event_list,
        "MIDIReceivedEventList": midi_received_event_list,
        "MIDIFlushOutput": flush_output,
        "MIDIRestart": midi_restart,
        "MIDIGetNumberOfDestinations": number_of_destinations,
        "MIDIGetNumberOfSources": number_of_sources,
        "MIDIGetNumberOfDevices": zero_count,
        "MIDIGetNumberOfExternalDevices": zero_count,
        "MIDIGetDestination": get_destination,
        "MIDIGetSource": get_source,
        "MIDIGetDevice": zero_endpoint,
        "MIDIObjectSetStringProperty": set_string_property,
        "MIDIObjectGetStringProperty": get_string_property,
        "MIDIObjectSetIntegerProperty": set_integer_property,
        "MIDIObjectGetIntegerProperty": get_integer_property,
        "MIDIObjectSetDataProperty": set_data_property,
        "MIDIObjectGetDataProperty": get_data_property,
        "MIDIObjectSetDictionaryProperty": set_dictionary_property,
        "MIDIObjectGetDictionaryProperty": get_dictionary_property,
        "MIDIObjectGetProperties": get_properties,
        "MIDIObjectRemoveProperty": remove_property,
        "MIDIObjectFindByUniqueID": find_by_unique_id,
        "MIDIPacketListInit": start_packets,
        "MIDIPacketListAdd": add_packet,
        "MIDIEventListInit": start_event_list,
        "MIDIEventListAdd": add_event_packet,
    );
}

fn new_object(
    kind: ObjectKind,
    client: u32,
    name: Id,
    notify: NotifyCallback,
    receive: ReceiveCallback,
) -> (u32, MidiObject) {
    let handle = NEXT_OBJECT_ID.fetch_add(1, Ordering::Relaxed);
    let unique_id = NEXT_UNIQUE_ID.fetch_add(1, Ordering::Relaxed);
    let mut strings = HashMap::new();
    if name != 0 {
        let text = string::get(name);
        strings.insert("name".to_string(), text.clone());
        strings.insert("kMIDIPropertyName".to_string(), text);
    }
    let mut integers = HashMap::new();
    integers.insert("uniqueID".to_string(), unique_id);
    integers.insert("kMIDIPropertyUniqueID".to_string(), unique_id);
    (
        handle,
        MidiObject {
            kind,
            client,
            unique_id,
            notify,
            receive,
            connected_sources: HashMap::new(),
            strings,
            integers,
            blobs: HashMap::new(),
            dictionaries: HashMap::new(),
        },
    )
}

fn canonical_property_key(property_name: Id) -> Option<String> {
    if property_name == 0 {
        return None;
    }
    let raw = string::get(property_name);
    let normalized = match raw.as_str() {
        "kMIDIPropertyName" => "name",
        "kMIDIPropertyUniqueID" => "uniqueID",
        "kMIDIPropertyDisplayName" => "displayName",
        "kMIDIPropertyManufacturer" => "manufacturer",
        "kMIDIPropertyModel" => "model",
        "kMIDIPropertyProtocolID" => "protocolID",
        other => other,
    };
    Some(normalized.to_string())
}

fn copy_block(block: usize) -> usize {
    if block == 0 {
        0
    } else {
        block_copy(block as *mut BlockHeader) as usize
    }
}

fn release_notify(notify: NotifyCallback) {
    if let NotifyCallback::Block(block) = notify {
        if block != 0 {
            block_release(block as *mut BlockHeader);
        }
    }
}

fn release_receive(receive: ReceiveCallback) {
    match receive {
        ReceiveCallback::ReadBlock(block) | ReceiveCallback::ReceiveBlock { block, .. } if block != 0 => {
            block_release(block as *mut BlockHeader);
        }
        _ => {}
    }
}

/// A receiver taken out of the table for one call. Its block stays alive until this is dropped,
/// whatever a callback disposes of in the meantime.
struct HeldReceiver(ReceiveCallback);

impl HeldReceiver {
    /// To be made while the table is locked, so that the block cannot be released first.
    fn new(receive: ReceiveCallback) -> Self {
        match receive {
            ReceiveCallback::ReadBlock(block) | ReceiveCallback::ReceiveBlock { block, .. } => {
                copy_block(block);
            }
            ReceiveCallback::None | ReceiveCallback::ReadProc { .. } => {}
        }
        Self(receive)
    }
}

impl Drop for HeldReceiver {
    fn drop(&mut self) {
        release_receive(self.0);
    }
}

/// A client's notification taken out of the table for one call, its block alive until dropped.
struct HeldNotifier(NotifyCallback);

impl HeldNotifier {
    /// To be made while the table is locked, so that the block cannot be released first.
    fn new(notify: NotifyCallback) -> Self {
        if let NotifyCallback::Block(block) = notify {
            copy_block(block);
        }
        Self(notify)
    }
}

impl Drop for HeldNotifier {
    fn drop(&mut self) {
        release_notify(self.0);
    }
}

fn object_exists(object: u32) -> bool {
    state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .objects
        .contains_key(&object)
}

fn release_object_resources(object: MidiObject) {
    release_notify(object.notify);
    release_receive(object.receive);
    for (_, dictionary) in object.dictionaries {
        if dictionary != 0 {
            counted::release(dictionary);
        }
    }
}

fn collect_client_notifiers() -> Vec<(u32, HeldNotifier)> {
    state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .objects
        .iter()
        .filter(|(_, item)| item.kind == ObjectKind::Client)
        .map(|(&client, item)| (client, HeldNotifier::new(item.notify)))
        .collect()
}

unsafe fn send_notification(notification: *const MidiNotification) {
    for (client, held) in collect_client_notifiers() {
        // An earlier callback may have disposed of this client, and with it what `ref_con` points to.
        if !object_exists(client) {
            continue;
        }
        match held.0 {
            NotifyCallback::None => {}
            NotifyCallback::Proc { proc_pointer, ref_con } if proc_pointer != 0 => {
                let function: NotifyProc = std::mem::transmute(proc_pointer);
                function(notification, ref_con as *mut libc::c_void);
            }
            NotifyCallback::Block(block) if block != 0 => {
                let invoke = (*(block as *const BlockHeader)).invoke;
                if invoke != 0 {
                    let function: NotifyBlockInvoke = std::mem::transmute(invoke);
                    function(block, notification);
                }
            }
            _ => {}
        }
    }
}

unsafe fn notify_endpoint_change(message_id: i32, endpoint: u32, kind: ObjectKind) {
    let add_remove = MidiObjectAddRemoveNotification {
        message_id,
        message_size: std::mem::size_of::<MidiObjectAddRemoveNotification>() as u32,
        parent: 0,
        parent_type: -1,
        child: endpoint,
        child_type: kind.midi_object_type(),
    };
    send_notification((&add_remove as *const MidiObjectAddRemoveNotification).cast());
    let setup = MidiNotification {
        message_id: NOTIFY_SETUP_CHANGED,
        message_size: std::mem::size_of::<MidiNotification>() as u32,
    };
    send_notification(&setup);
}

unsafe fn notify_property_changed(object: u32, kind: ObjectKind, property_name: Id) {
    let message = MidiObjectPropertyChangeNotification {
        message_id: NOTIFY_PROPERTY_CHANGED,
        message_size: std::mem::size_of::<MidiObjectPropertyChangeNotification>() as u32,
        object,
        object_type: kind.midi_object_type(),
        property_name,
    };
    send_notification((&message as *const MidiObjectPropertyChangeNotification).cast());
}
