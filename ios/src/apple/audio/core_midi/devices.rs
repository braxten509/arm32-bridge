//! CoreMIDI device, entity, setup, driver list, and source/destination enumeration functions.
//!
//! Used by `super::register` to create and inspect MIDI devices, external devices, entities,
//! endpoint counts, and device lists.
//!
//! Uses `super::state`, `crate::apple::core_data::string`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `register`, global endpoint/device enumeration, device/entity creation
//! and mutation, setup registration, and driver device list functions.

use super::state::{
    notify_clients, with_engine, DeviceRecord, EndpointRecord, EntityRecord, ReceiverTarget, NOTIFY_SETUP_CHANGED,
    OBJECT_NOT_FOUND, OBJECT_TYPE_DESTINATION, OBJECT_TYPE_DEVICE, OBJECT_TYPE_ENTITY, OBJECT_TYPE_EXTERNAL_DEVICE,
    OBJECT_TYPE_SOURCE, PARAMETER_ERROR,
};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

/// Registers CoreMIDI device, entity, setup, driver list, and enumeration C functions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $func:expr),* $(,)?) => {
            $(registry.function($name, $func as usize);)*
        };
    }
    functions!(
        "MIDIGetNumberOfSources": get_number_of_sources,
        "MIDIGetSource": get_source,
        "MIDIGetNumberOfDestinations": get_number_of_destinations,
        "MIDIGetDestination": get_destination,
        "MIDIGetNumberOfDevices": get_number_of_devices,
        "MIDIGetDevice": get_device,
        "MIDIGetNumberOfExternalDevices": get_number_of_external_devices,
        "MIDIGetExternalDevice": get_external_device,
        "MIDIDeviceCreate": device_create,
        "MIDIDeviceDispose": device_dispose,
        "MIDIDeviceGetNumberOfEntities": device_get_number_of_entities,
        "MIDIDeviceGetEntity": device_get_entity,
        "MIDIDeviceAddEntity": device_add_entity,
        "MIDIDeviceNewEntity": device_new_entity,
        "MIDIDeviceRemoveEntity": device_remove_entity,
        "MIDIEntityGetDevice": entity_get_device,
        "MIDIEntityGetNumberOfSources": entity_get_number_of_sources,
        "MIDIEntityGetSource": entity_get_source,
        "MIDIEntityGetNumberOfDestinations": entity_get_number_of_destinations,
        "MIDIEntityGetDestination": entity_get_destination,
        "MIDIEntityAddOrRemoveEndpoints": entity_add_or_remove_endpoints,
        "MIDIExternalDeviceCreate": external_device_create,
        "MIDISetupAddDevice": setup_add_device,
        "MIDISetupRemoveDevice": setup_remove_device,
        "MIDISetupAddExternalDevice": setup_add_external_device,
        "MIDISetupRemoveExternalDevice": setup_remove_external_device,
        "MIDIGetDriverDeviceList": get_driver_device_list,
        "MIDIGetDriverIORunLoop": get_driver_io_run_loop,
        "MIDIDeviceListGetNumberOfDevices": device_list_count,
        "MIDIDeviceListGetDevice": device_list_get,
        "MIDIDeviceListAddDevice": device_list_add,
        "MIDIDeviceListDispose": device_list_dispose,
    );
}

extern "C" fn get_number_of_sources() -> usize {
    with_engine(|state| state.sources.len())
}

extern "C" fn get_source(index: usize) -> u32 {
    with_engine(|state| state.sources.get(index).copied().unwrap_or(0))
}

extern "C" fn get_number_of_destinations() -> usize {
    with_engine(|state| state.destinations.len())
}

extern "C" fn get_destination(index: usize) -> u32 {
    with_engine(|state| state.destinations.get(index).copied().unwrap_or(0))
}

extern "C" fn get_number_of_devices() -> usize {
    with_engine(|state| state.device_order.len())
}

extern "C" fn get_device(index: usize) -> u32 {
    with_engine(|state| state.device_order.get(index).copied().unwrap_or(0))
}

extern "C" fn get_number_of_external_devices() -> usize {
    with_engine(|state| state.external_device_order.len())
}

extern "C" fn get_external_device(index: usize) -> u32 {
    with_engine(|state| state.external_device_order.get(index).copied().unwrap_or(0))
}

fn create_device_internal(name: Id, manufacturer: Id, model: Id, external: bool) -> u32 {
    with_engine(|state| {
        let kind = if external {
            OBJECT_TYPE_EXTERNAL_DEVICE
        } else {
            OBJECT_TYPE_DEVICE
        };
        let id = state.allocate_object(kind, Some(string::get(name)));
        if let Some(props) = state.properties.get_mut(&id) {
            if manufacturer != 0 {
                props
                    .strings
                    .insert("manufacturer".to_string(), string::get(manufacturer));
            }
            if model != 0 {
                props.strings.insert("model".to_string(), string::get(model));
            }
        }
        state.devices.insert(id, DeviceRecord { entities: Vec::new() });
        id
    })
}

extern "C" fn device_create(_owner: usize, name: Id, manufacturer: Id, model: Id, out_device: *mut u32) -> i32 {
    if out_device.is_null() {
        return PARAMETER_ERROR;
    }
    let id = create_device_internal(name, manufacturer, model, false);
    unsafe { *out_device = id };
    0
}

extern "C" fn external_device_create(name: Id, manufacturer: Id, model: Id, out_device: *mut u32) -> i32 {
    if out_device.is_null() {
        return PARAMETER_ERROR;
    }
    let id = create_device_internal(name, manufacturer, model, true);
    unsafe { *out_device = id };
    0
}

extern "C" fn device_dispose(device: u32) -> i32 {
    with_engine(|state| {
        state.device_order.retain(|&id| id != device);
        state.external_device_order.retain(|&id| id != device);
        state.properties.remove(&device);
        state.object_types.remove(&device);
        if state.devices.remove(&device).is_some() {
            0
        } else {
            OBJECT_NOT_FOUND
        }
    })
}

extern "C" fn device_get_number_of_entities(device: u32) -> usize {
    with_engine(|state| state.devices.get(&device).map_or(0, |record| record.entities.len()))
}

extern "C" fn device_get_entity(device: u32, index: usize) -> u32 {
    with_engine(|state| {
        state
            .devices
            .get(&device)
            .and_then(|record| record.entities.get(index).copied())
            .unwrap_or(0)
    })
}

fn add_entity_impl(
    device: u32,
    name: Id,
    protocol: i32,
    source_endpoint_count: usize,
    destination_endpoint_count: usize,
    out_entity: *mut u32,
) -> i32 {
    if out_entity.is_null() {
        return PARAMETER_ERROR;
    }
    let result = with_engine(|state| {
        if !state.devices.contains_key(&device) {
            return Err(OBJECT_NOT_FOUND);
        }
        let entity_id = state.allocate_object(OBJECT_TYPE_ENTITY, Some(string::get(name)));
        let mut sources = Vec::new();
        let mut destinations = Vec::new();
        for index in 0..source_endpoint_count {
            let source_id = state.allocate_object(OBJECT_TYPE_SOURCE, Some(format!("Source {index}")));
            if let Some(props) = state.properties.get_mut(&source_id) {
                props.integers.insert("protocol".to_string(), protocol);
            }
            state.endpoints.insert(
                source_id,
                EndpointRecord {
                    client: 0,
                    is_source: true,
                    entity: entity_id,
                    receiver: ReceiverTarget::None,
                },
            );
            state.sources.push(source_id);
            sources.push(source_id);
        }
        for index in 0..destination_endpoint_count {
            let dest_id = state.allocate_object(OBJECT_TYPE_DESTINATION, Some(format!("Destination {index}")));
            if let Some(props) = state.properties.get_mut(&dest_id) {
                props.integers.insert("protocol".to_string(), protocol);
            }
            state.endpoints.insert(
                dest_id,
                EndpointRecord {
                    client: 0,
                    is_source: false,
                    entity: entity_id,
                    receiver: ReceiverTarget::None,
                },
            );
            state.destinations.push(dest_id);
            destinations.push(dest_id);
        }
        state.entities.insert(
            entity_id,
            EntityRecord {
                device,
                sources,
                destinations,
            },
        );
        if let Some(dev) = state.devices.get_mut(&device) {
            dev.entities.push(entity_id);
        }
        Ok(entity_id)
    });
    match result {
        Ok(entity_id) => {
            unsafe { *out_entity = entity_id };
            0
        }
        Err(code) => code,
    }
}

extern "C" fn device_add_entity(
    device: u32,
    name: Id,
    _embedded: u8,
    source_count: usize,
    destination_count: usize,
    out_entity: *mut u32,
) -> i32 {
    add_entity_impl(device, name, 1, source_count, destination_count, out_entity)
}

extern "C" fn device_new_entity(
    device: u32,
    name: Id,
    protocol: i32,
    _embedded: u8,
    source_count: usize,
    destination_count: usize,
    out_entity: *mut u32,
) -> i32 {
    add_entity_impl(device, name, protocol, source_count, destination_count, out_entity)
}

extern "C" fn device_remove_entity(device: u32, entity: u32) -> i32 {
    with_engine(|state| {
        if let Some(dev) = state.devices.get_mut(&device) {
            dev.entities.retain(|&id| id != entity);
        }
        if let Some(record) = state.entities.remove(&entity) {
            for source_id in record.sources {
                state.sources.retain(|&id| id != source_id);
                state.endpoints.remove(&source_id);
            }
            for dest_id in record.destinations {
                state.destinations.retain(|&id| id != dest_id);
                state.endpoints.remove(&dest_id);
            }
            0
        } else {
            OBJECT_NOT_FOUND
        }
    })
}

extern "C" fn entity_get_device(entity: u32, out_device: *mut u32) -> i32 {
    if out_device.is_null() {
        return PARAMETER_ERROR;
    }
    with_engine(|state| {
        let Some(record) = state.entities.get(&entity) else {
            return OBJECT_NOT_FOUND;
        };
        unsafe { *out_device = record.device };
        0
    })
}

extern "C" fn entity_get_number_of_sources(entity: u32) -> usize {
    with_engine(|state| state.entities.get(&entity).map_or(0, |record| record.sources.len()))
}

extern "C" fn entity_get_source(entity: u32, index: usize) -> u32 {
    with_engine(|state| {
        state
            .entities
            .get(&entity)
            .and_then(|record| record.sources.get(index).copied())
            .unwrap_or(0)
    })
}

extern "C" fn entity_get_number_of_destinations(entity: u32) -> usize {
    with_engine(|state| {
        state
            .entities
            .get(&entity)
            .map_or(0, |record| record.destinations.len())
    })
}

extern "C" fn entity_get_destination(entity: u32, index: usize) -> u32 {
    with_engine(|state| {
        state
            .entities
            .get(&entity)
            .and_then(|record| record.destinations.get(index).copied())
            .unwrap_or(0)
    })
}

extern "C" fn entity_add_or_remove_endpoints(entity: u32, source_count: usize, destination_count: usize) -> i32 {
    with_engine(|state| {
        if !state.entities.contains_key(&entity) {
            return OBJECT_NOT_FOUND;
        }
        let mut current_sources = state.entities.get(&entity).unwrap().sources.clone();
        while current_sources.len() < source_count {
            let source_id = state.allocate_object(OBJECT_TYPE_SOURCE, Some("Source".to_string()));
            state.endpoints.insert(
                source_id,
                EndpointRecord {
                    client: 0,
                    is_source: true,
                    entity,
                    receiver: ReceiverTarget::None,
                },
            );
            state.sources.push(source_id);
            current_sources.push(source_id);
        }
        while current_sources.len() > source_count {
            if let Some(removed) = current_sources.pop() {
                state.sources.retain(|&id| id != removed);
                state.endpoints.remove(&removed);
            }
        }
        let mut current_destinations = state.entities.get(&entity).unwrap().destinations.clone();
        while current_destinations.len() < destination_count {
            let dest_id = state.allocate_object(OBJECT_TYPE_DESTINATION, Some("Destination".to_string()));
            state.endpoints.insert(
                dest_id,
                EndpointRecord {
                    client: 0,
                    is_source: false,
                    entity,
                    receiver: ReceiverTarget::None,
                },
            );
            state.destinations.push(dest_id);
            current_destinations.push(dest_id);
        }
        while current_destinations.len() > destination_count {
            if let Some(removed) = current_destinations.pop() {
                state.destinations.retain(|&id| id != removed);
                state.endpoints.remove(&removed);
            }
        }
        if let Some(record) = state.entities.get_mut(&entity) {
            record.sources = current_sources;
            record.destinations = current_destinations;
        }
        0
    })
}

extern "C" fn setup_add_device(device: u32) -> i32 {
    with_engine(|state| {
        if !state.device_order.contains(&device) {
            state.device_order.push(device);
        }
    });
    notify_clients(NOTIFY_SETUP_CHANGED);
    0
}

extern "C" fn setup_remove_device(device: u32) -> i32 {
    with_engine(|state| state.device_order.retain(|&id| id != device));
    notify_clients(NOTIFY_SETUP_CHANGED);
    0
}

extern "C" fn setup_add_external_device(device: u32) -> i32 {
    with_engine(|state| {
        if !state.external_device_order.contains(&device) {
            state.external_device_order.push(device);
        }
    });
    notify_clients(NOTIFY_SETUP_CHANGED);
    0
}

extern "C" fn setup_remove_external_device(device: u32) -> i32 {
    with_engine(|state| state.external_device_order.retain(|&id| id != device));
    notify_clients(NOTIFY_SETUP_CHANGED);
    0
}

extern "C" fn get_driver_device_list(_driver: usize) -> u32 {
    with_engine(|state| {
        let list_id = state.allocate_object(-1, None);
        let devices = state.device_order.clone();
        state.device_lists.insert(list_id, devices);
        list_id
    })
}

extern "C" fn get_driver_io_run_loop() -> Id {
    let run_loop_class = runtime::class_named("NSRunLoop");
    if run_loop_class != 0 {
        runtime::send(run_loop_class, "mainRunLoop", &[])
    } else {
        0
    }
}

extern "C" fn device_list_count(list: u32) -> usize {
    with_engine(|state| state.device_lists.get(&list).map_or(0, Vec::len))
}

extern "C" fn device_list_get(list: u32, index: usize) -> u32 {
    with_engine(|state| {
        state
            .device_lists
            .get(&list)
            .and_then(|devices| devices.get(index).copied())
            .unwrap_or(0)
    })
}

extern "C" fn device_list_add(list: u32, device: u32) -> i32 {
    with_engine(|state| {
        let Some(devices) = state.device_lists.get_mut(&list) else {
            return OBJECT_NOT_FOUND;
        };
        devices.push(device);
        0
    })
}

extern "C" fn device_list_dispose(list: u32) -> i32 {
    with_engine(|state| {
        if state.device_lists.remove(&list).is_some() {
            0
        } else {
            OBJECT_NOT_FOUND
        }
    })
}
