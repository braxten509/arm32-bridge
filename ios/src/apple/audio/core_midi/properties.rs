//! CoreMIDI object properties, thru connections, Bluetooth driver helpers, and property constants.
//!
//! Used by `super::register` to implement `MIDIObjectGet*Property` / `MIDIObjectSet*Property`,
//! `MIDIObjectFindByUniqueID`, `MIDIThruConnection*`, `MIDIBluetoothDriver*`, and the
//! names of the properties.
//!
//! Uses `super::state`, `crate::apple::core_data::{collections, data, string}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime::Id`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: the names of the properties, `register`, property get/set/remove/find functions, thru connection
//! functions, and Bluetooth driver helpers.

use super::state::{with_engine, ThruRecord, OBJECT_NOT_FOUND, PARAMETER_ERROR, UNKNOWN_PROPERTY, WRONG_PROPERTY_TYPE};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

/// The names of the properties, as Apple's simulator tells them.
const PROPERTY_NAMES: &[(&str, &str)] = &[
    ("kMIDIPropertyAdvanceScheduleTimeMuSec", "scheduleAheadMuSec"),
    ("kMIDIPropertyAssociatedEndpoint", "associated endpoint"),
    ("kMIDIPropertyCanRoute", "can route"),
    ("kMIDIPropertyConnectionUniqueID", "connUniqueID"),
    ("kMIDIPropertyDeviceID", "deviceID"),
    ("kMIDIPropertyDisplayName", "displayName"),
    ("kMIDIPropertyDriverDeviceEditorApp", "editorApp"),
    ("kMIDIPropertyDriverOwner", "driver"),
    ("kMIDIPropertyDriverVersion", "driverVersion"),
    ("kMIDIPropertyImage", "image"),
    ("kMIDIPropertyIsBroadcast", "broadcast"),
    ("kMIDIPropertyIsDrumMachine", "is drum machine"),
    ("kMIDIPropertyIsEffectUnit", "is effect unit"),
    ("kMIDIPropertyIsEmbeddedEntity", "embedded"),
    ("kMIDIPropertyIsMixer", "is mixer"),
    ("kMIDIPropertyIsSampler", "is sampler"),
    ("kMIDIPropertyManufacturer", "manufacturer"),
    ("kMIDIPropertyMaxReceiveChannels", "max receive channels"),
    ("kMIDIPropertyMaxSysExSpeed", "maxSysExSpeed"),
    ("kMIDIPropertyMaxTransmitChannels", "max transmit channels"),
    ("kMIDIPropertyModel", "model"),
    ("kMIDIPropertyName", "name"),
    ("kMIDIPropertyNameConfiguration", "nameConfiguration"),
    (
        "kMIDIPropertyNameConfigurationDictionary",
        "nameConfigurationDictionary",
    ),
    ("kMIDIPropertyOffline", "offline"),
    ("kMIDIPropertyPanDisruptsStereo", "pan disrupts stereo"),
    ("kMIDIPropertyPrivate", "private"),
    ("kMIDIPropertyProtocolID", "protocol"),
    ("kMIDIPropertyReceiveChannels", "receiveChannels"),
    ("kMIDIPropertyReceivesBankSelectLSB", "receives bank select LSB"),
    ("kMIDIPropertyReceivesBankSelectMSB", "receives bank select MSB"),
    ("kMIDIPropertyReceivesClock", "receives clock"),
    ("kMIDIPropertyReceivesMTC", "receives MTC"),
    ("kMIDIPropertyReceivesNotes", "receives notes"),
    ("kMIDIPropertyReceivesProgramChanges", "receives program changes"),
    ("kMIDIPropertySingleRealtimeEntity", "single realtime entity"),
    ("kMIDIPropertySupportsGeneralMIDI", "supports General MIDI"),
    ("kMIDIPropertySupportsMMC", "supports MMC"),
    ("kMIDIPropertySupportsShowControl", "supports MSC"),
    ("kMIDIPropertyTransmitChannels", "transmitChannels"),
    ("kMIDIPropertyTransmitsBankSelectLSB", "transmits bank select LSB"),
    ("kMIDIPropertyTransmitsBankSelectMSB", "transmits bank select MSB"),
    ("kMIDIPropertyTransmitsClock", "transmits clock"),
    ("kMIDIPropertyTransmitsMTC", "transmits MTC"),
    ("kMIDIPropertyTransmitsNotes", "transmits notes"),
    ("kMIDIPropertyTransmitsProgramChanges", "transmits program changes"),
    ("kMIDIPropertyUMPActiveGroupBitmap", "active group bitmap"),
    ("kMIDIPropertyUMPCanTransmitGroupless", "ump endpoint"),
    ("kMIDIPropertyUniqueID", "uniqueID"),
];

/// Registers CoreMIDI property, thru-connection, Bluetooth helper functions, and key constants.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $func:expr),* $(,)?) => {
            $(registry.function($name, $func as usize);)*
        };
    }
    functions!(
        "MIDIObjectGetIntegerProperty": object_get_integer_property,
        "MIDIObjectSetIntegerProperty": object_set_integer_property,
        "MIDIObjectGetStringProperty": object_get_string_property,
        "MIDIObjectSetStringProperty": object_set_string_property,
        "MIDIObjectGetDataProperty": object_get_data_property,
        "MIDIObjectSetDataProperty": object_set_data_property,
        "MIDIObjectGetDictionaryProperty": object_get_dictionary_property,
        "MIDIObjectSetDictionaryProperty": object_set_dictionary_property,
        "MIDIObjectGetProperties": object_get_properties,
        "MIDIObjectRemoveProperty": object_remove_property,
        "MIDIObjectFindByUniqueID": object_find_by_unique_id,
        "MIDIThruConnectionParamsInitialize": thru_params_initialize,
        "MIDIThruConnectionCreate": thru_create,
        "MIDIThruConnectionDispose": thru_dispose,
        "MIDIThruConnectionGetParams": thru_get_params,
        "MIDIThruConnectionSetParams": thru_set_params,
        "MIDIThruConnectionFind": thru_find,
        "MIDIBluetoothDriverActivateAllConnections": bluetooth_activate_all,
        "MIDIBluetoothDriverDisconnect": bluetooth_disconnect,
    );

    for &(symbol, value) in PROPERTY_NAMES {
        if registry.get(symbol).is_none() {
            registry.data(symbol, leak(string::make(value)));
        }
    }
}

extern "C" fn object_get_integer_property(object: u32, property_id: Id, out_value: *mut i32) -> i32 {
    if object == 0 || out_value.is_null() || property_id == 0 {
        return PARAMETER_ERROR;
    }
    let key = string::get(property_id);
    with_engine(|state| {
        let Some(props) = state.properties.get(&object) else {
            return PARAMETER_ERROR;
        };
        let Some(&value) = props.integers.get(&key) else {
            return UNKNOWN_PROPERTY;
        };
        unsafe { *out_value = value };
        0
    })
}

extern "C" fn object_set_integer_property(object: u32, property_id: Id, value: i32) -> i32 {
    if object == 0 || property_id == 0 {
        return PARAMETER_ERROR;
    }
    let key = string::get(property_id);
    with_engine(|state| {
        if key == "uniqueID"
            && state
                .properties
                .iter()
                .any(|(&other, props)| other != object && props.integers.get("uniqueID") == Some(&value))
        {
            return PARAMETER_ERROR;
        }
        let Some(props) = state.properties.get_mut(&object) else {
            return PARAMETER_ERROR;
        };
        props.integers.insert(key, value);
        0
    })
}

extern "C" fn object_get_string_property(object: u32, property_id: Id, out_string: *mut Id) -> i32 {
    if object == 0 || out_string.is_null() || property_id == 0 {
        return PARAMETER_ERROR;
    }
    let key = string::get(property_id);
    with_engine(|state| {
        let Some(props) = state.properties.get(&object) else {
            return PARAMETER_ERROR;
        };
        let Some(value) = props.strings.get(&key) else {
            return UNKNOWN_PROPERTY;
        };
        let created = string::make(value);
        counted::keep(created);
        unsafe { *out_string = created };
        0
    })
}

extern "C" fn object_set_string_property(object: u32, property_id: Id, value: Id) -> i32 {
    if object == 0 || property_id == 0 {
        return PARAMETER_ERROR;
    }
    let key = string::get(property_id);
    let text = string::get(value);
    with_engine(|state| {
        let Some(props) = state.properties.get_mut(&object) else {
            return PARAMETER_ERROR;
        };
        props.strings.insert(key, text);
        0
    })
}

extern "C" fn object_get_data_property(object: u32, property_id: Id, out_data: *mut Id) -> i32 {
    if object == 0 || out_data.is_null() || property_id == 0 {
        return PARAMETER_ERROR;
    }
    let key = string::get(property_id);
    with_engine(|state| {
        let Some(props) = state.properties.get(&object) else {
            return PARAMETER_ERROR;
        };
        let Some(bytes) = props.data_blobs.get(&key) else {
            return UNKNOWN_PROPERTY;
        };
        let created = data::make(bytes);
        unsafe { *out_data = created };
        0
    })
}

extern "C" fn object_set_data_property(object: u32, property_id: Id, raw_data: Id) -> i32 {
    if object == 0 || property_id == 0 {
        return PARAMETER_ERROR;
    }
    let key = string::get(property_id);
    let bytes = data::bytes(raw_data);
    with_engine(|state| {
        let Some(props) = state.properties.get_mut(&object) else {
            return PARAMETER_ERROR;
        };
        props.data_blobs.insert(key, bytes);
        0
    })
}

extern "C" fn object_get_dictionary_property(object: u32, property_id: Id, out_dict: *mut Id) -> i32 {
    if object == 0 || out_dict.is_null() || property_id == 0 {
        return PARAMETER_ERROR;
    }
    let key = string::get(property_id);
    with_engine(|state| {
        let Some(props) = state.properties.get(&object) else {
            return PARAMETER_ERROR;
        };
        let Some(&dict) = props.dictionaries.get(&key) else {
            return UNKNOWN_PROPERTY;
        };
        counted::keep(dict);
        unsafe { *out_dict = dict };
        0
    })
}

extern "C" fn object_set_dictionary_property(object: u32, property_id: Id, dictionary: Id) -> i32 {
    if object == 0 || property_id == 0 {
        return PARAMETER_ERROR;
    }
    let key = string::get(property_id);
    if dictionary != 0 {
        counted::keep(dictionary);
    }
    let result = with_engine(|state| {
        let Some(props) = state.properties.get_mut(&object) else {
            return Err(PARAMETER_ERROR);
        };
        Ok(props.dictionaries.insert(key, dictionary))
    });
    match result {
        Ok(Some(old)) if old != 0 => {
            counted::release(old);
            0
        }
        Ok(_) => 0,
        Err(code) => {
            if dictionary != 0 {
                counted::release(dictionary);
            }
            code
        }
    }
}

extern "C" fn object_get_properties(object: u32, out_properties: *mut Id, _deep: u8) -> i32 {
    if object == 0 || out_properties.is_null() {
        return PARAMETER_ERROR;
    }
    let pairs: Option<Vec<(Id, Id)>> = with_engine(|state| {
        let props = state.properties.get(&object)?;
        let mut entries = Vec::new();
        for (key, value) in &props.strings {
            entries.push((string::make(key), string::make(value)));
        }
        for (key, &value) in &props.integers {
            entries.push((string::make(key), collections::number_int(i64::from(value))));
        }
        Some(entries)
    });
    let Some(entries) = pairs else {
        return PARAMETER_ERROR;
    };
    let dictionary = collections::dictionary_from(&entries);
    counted::keep(dictionary);
    unsafe { *out_properties = dictionary };
    0
}

extern "C" fn object_remove_property(object: u32, property_id: Id) -> i32 {
    if object == 0 || property_id == 0 {
        return PARAMETER_ERROR;
    }
    let key = string::get(property_id);
    with_engine(|state| {
        let Some(props) = state.properties.get_mut(&object) else {
            return PARAMETER_ERROR;
        };
        let removed = props.strings.remove(&key).is_some()
            || props.integers.remove(&key).is_some()
            || props.data_blobs.remove(&key).is_some()
            || props.dictionaries.remove(&key).is_some();
        if removed {
            0
        } else {
            UNKNOWN_PROPERTY
        }
    })
}

extern "C" fn object_find_by_unique_id(unique_id: i32, out_object: *mut u32, out_type: *mut i32) -> i32 {
    with_engine(|state| {
        for (&object_id, props) in &state.properties {
            if props.integers.get("uniqueID") == Some(&unique_id) {
                if !out_object.is_null() {
                    unsafe { *out_object = object_id };
                }
                if !out_type.is_null() {
                    let object_type = state.object_types.get(&object_id).copied().unwrap_or(-1);
                    unsafe { *out_type = object_type };
                }
                return 0;
            }
        }
        OBJECT_NOT_FOUND
    })
}

/// The size of C's `MIDIThruConnectionParams`.
const THRU_PARAMS_BYTES: usize = 204;
/// Where the sixteen-channel map starts in it; the note upper bound follows at offset 159.
const CHANNEL_MAP_PLACE: usize = 140;
const HIGH_NOTE_PLACE: usize = CHANNEL_MAP_PLACE + 19;

/// Fills the parameters of a connection that passes every channel, note and velocity unchanged.
extern "C" fn thru_params_initialize(params: *mut u8) {
    if params.is_null() {
        return;
    }
    let mut filled = [0u8; THRU_PARAMS_BYTES];
    for (channel, byte) in filled[CHANNEL_MAP_PLACE..CHANNEL_MAP_PLACE + 16].iter_mut().enumerate() {
        *byte = channel as u8;
    }
    filled[HIGH_NOTE_PLACE] = 127;
    // SAFETY: the caller passes a whole `MIDIThruConnectionParams`, which has this size.
    unsafe { std::ptr::copy_nonoverlapping(filled.as_ptr(), params, filled.len()) };
}

fn parse_thru_endpoints(bytes: &[u8]) -> (Vec<u32>, Vec<u32>) {
    let mut sources = Vec::new();
    let mut destinations = Vec::new();
    if bytes.len() >= 144 {
        let source_count = u32::from_ne_bytes(bytes[4..8].try_into().unwrap()).min(8) as usize;
        for index in 0..source_count {
            let offset = 8 + index * 8;
            let endpoint = u32::from_ne_bytes(bytes[offset..offset + 4].try_into().unwrap());
            if endpoint != 0 {
                sources.push(endpoint);
            }
        }
        let dest_count = u32::from_ne_bytes(bytes[72..76].try_into().unwrap()).min(8) as usize;
        for index in 0..dest_count {
            let offset = 76 + index * 8;
            let endpoint = u32::from_ne_bytes(bytes[offset..offset + 4].try_into().unwrap());
            if endpoint != 0 {
                destinations.push(endpoint);
            }
        }
    }
    (sources, destinations)
}

extern "C" fn thru_create(persistent_owner: Id, params_data: Id, out_connection: *mut u32) -> i32 {
    if out_connection.is_null() {
        return PARAMETER_ERROR;
    }
    let owner = if persistent_owner != 0 {
        string::get(persistent_owner)
    } else {
        String::new()
    };
    let bytes = data::bytes(params_data);
    let (sources, destinations) = parse_thru_endpoints(&bytes);
    let id = with_engine(|state| {
        let id = state.allocate_object(-1, None);
        state.thru_connections.insert(
            id,
            ThruRecord {
                owner,
                params_bytes: bytes,
                sources,
                destinations,
            },
        );
        id
    });
    unsafe { *out_connection = id };
    0
}

extern "C" fn thru_dispose(connection: u32) -> i32 {
    with_engine(|state| {
        if state.thru_connections.remove(&connection).is_some() {
            0
        } else {
            PARAMETER_ERROR
        }
    })
}

extern "C" fn thru_get_params(connection: u32, out_params_data: *mut Id) -> i32 {
    if out_params_data.is_null() {
        return PARAMETER_ERROR;
    }
    with_engine(|state| {
        let Some(record) = state.thru_connections.get(&connection) else {
            return OBJECT_NOT_FOUND;
        };
        let created = data::make(&record.params_bytes);
        unsafe { *out_params_data = created };
        0
    })
}

extern "C" fn thru_set_params(connection: u32, params_data: Id) -> i32 {
    let bytes = data::bytes(params_data);
    let (sources, destinations) = parse_thru_endpoints(&bytes);
    with_engine(|state| {
        let Some(record) = state.thru_connections.get_mut(&connection) else {
            return OBJECT_NOT_FOUND;
        };
        record.params_bytes = bytes;
        record.sources = sources;
        record.destinations = destinations;
        0
    })
}

extern "C" fn thru_find(persistent_owner: Id, out_connections: *mut Id) -> i32 {
    if out_connections.is_null() {
        return PARAMETER_ERROR;
    }
    let wanted = if persistent_owner != 0 {
        string::get(persistent_owner)
    } else {
        String::new()
    };
    let ids: Vec<u32> = with_engine(|state| {
        state
            .thru_connections
            .iter()
            .filter(|(_, record)| wanted.is_empty() || record.owner == wanted)
            .map(|(&id, _)| id)
            .collect()
    });
    let mut raw = Vec::with_capacity(ids.len() * 4);
    for id in ids {
        raw.extend_from_slice(&id.to_ne_bytes());
    }
    let created = data::make(&raw);
    unsafe { *out_connections = created };
    0
}

extern "C" fn bluetooth_activate_all() -> i32 {
    0
}

extern "C" fn bluetooth_disconnect(_uuid: Id) -> i32 {
    0
}

#[allow(dead_code)]
fn wrong_property_type_status() -> i32 {
    WRONG_PROPERTY_TYPE
}
