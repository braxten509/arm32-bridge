//! Extended `AUGraph`, `AudioUnit`, `AudioComponent`, `MusicDevice`, and `CAShowFile` APIs.
//!
//! Used by `sound::graph::register` to expose node inspection, connection/interaction queries,
//! render notify hooks, `AudioUnit` property info and scheduling, `AudioComponent` registry
//! queries, and `MusicDevice` MIDI triggers. Uses `sound::graph`, `sound::unit_controls`,
//! `core_data::string`, and `loader::symbols`.
//!
//! Main parts, in order: interaction/component constants and custom component storage, `register()`,
//! `AUGraph*` entry points, `AudioUnit*`/`MusicDevice*` entry points, and `AudioComponent*` calls.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use super::graph::{
    components, next_generation, with_graph, with_input, NodeConnection, ELEMENT_COUNT, INVALID_PROPERTY,
    MAXIMUM_FRAMES_PER_SLICE, NODE_NOT_FOUND, PARAMETER_ERROR, SET_RENDER_CALLBACK, STREAM_FORMAT,
};
use super::unit_controls;
use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

const INTERACTION_CONNECTION: u32 = 1;
const INTERACTION_INPUT_CALLBACK: u32 = 2;
const DEFAULT_COMPONENT_VERSION: u32 = 0x0001_0000;
const ASBD_SIZE: u32 = 40;
const PARAMETER_EVENT_IMMEDIATE: u32 = 1;
const PARAMETER_EVENT_RAMPED: u32 = 2;

static REGISTERED_COMPONENTS: Mutex<Vec<RegisteredComponent>> = Mutex::new(Vec::new());
static NEXT_NOTE_INSTANCE: AtomicU32 = AtomicU32::new(1);

#[derive(Clone)]
struct RegisteredComponent {
    handle: usize,
    description: [u32; 5],
    name: String,
    version: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NodeInteraction {
    interaction_type: u32,
    padding: u32,
    payload: [usize; 3],
}

/// Registers the extended `AUGraph*`, `AudioUnit*`, `AudioComponent*`, `MusicDevice*`, and `CAShowFile` functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AUGraphRemoveNode", graph_remove_node as usize);
    registry.function("AUGraphGetNodeCount", graph_get_node_count as usize);
    registry.function("AUGraphGetIndNode", graph_get_ind_node as usize);
    registry.function("AUGraphDisconnectNodeInput", graph_disconnect_node_input as usize);
    registry.function("AUGraphClearConnections", graph_clear_connections as usize);
    registry.function(
        "AUGraphGetNumberOfInteractions",
        graph_get_number_of_interactions as usize,
    );
    registry.function("AUGraphGetInteractionInfo", graph_get_interaction_info as usize);
    registry.function("AUGraphCountNodeInteractions", graph_count_node_interactions as usize);
    registry.function("AUGraphGetNodeInteractions", graph_get_node_interactions as usize);
    registry.function("AUGraphIsOpen", graph_is_open as usize);
    registry.function("AUGraphIsInitialized", graph_is_initialized as usize);
    registry.function("AUGraphGetCPULoad", graph_get_cpu_load as usize);
    registry.function("AUGraphGetMaxCPULoad", graph_get_max_cpu_load as usize);
    registry.function("AUGraphAddRenderNotify", graph_add_render_notify as usize);
    registry.function("AUGraphRemoveRenderNotify", graph_remove_render_notify as usize);

    registry.function("AudioUnitReset", unit_reset as usize);
    registry.function("AudioUnitGetPropertyInfo", unit_get_property_info as usize);
    registry.function("AudioUnitAddPropertyListener", unit_add_property_listener as usize);
    registry.function(
        "AudioUnitRemovePropertyListenerWithUserData",
        unit_remove_property_listener as usize,
    );
    registry.function("AudioUnitAddRenderNotify", unit_add_render_notify as usize);
    registry.function("AudioUnitRemoveRenderNotify", unit_remove_render_notify as usize);
    registry.function("AudioUnitScheduleParameters", unit_schedule_parameters as usize);
    registry.function("AudioUnitProcess", unit_process as usize);
    registry.function("AudioUnitProcessMultiple", unit_process_multiple as usize);

    registry.function("AudioComponentCount", component_count as usize);
    registry.function("AudioComponentCopyName", component_copy_name as usize);
    registry.function("AudioComponentGetVersion", component_get_version as usize);
    registry.function("AudioComponentInstanceCanDo", component_instance_can_do as usize);
    registry.function(
        "AudioComponentInstanceGetComponent",
        component_instance_get_component as usize,
    );
    registry.function("AudioComponentRegister", component_register as usize);

    registry.function("MusicDeviceMIDIEvent", music_device_midi_event as usize);
    registry.function("MusicDeviceSysEx", music_device_sysex as usize);
    registry.function("MusicDeviceStartNote", music_device_start_note as usize);
    registry.function("MusicDeviceStopNote", music_device_stop_note as usize);

    registry.function("CAShowFile", ca_show_file as usize);
}

/// Returns a custom-registered component matching `handle`, if any.
pub(super) fn custom_component_description(handle: usize) -> Option<[u32; 5]> {
    REGISTERED_COMPONENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|entry| entry.handle == handle)
        .map(|entry| entry.description)
}

/// Returns all custom-registered component handles.
pub(super) fn custom_component_handles() -> Vec<usize> {
    REGISTERED_COMPONENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .map(|entry| entry.handle)
        .collect()
}

fn collect_interactions(graph: usize, filter_node: Option<i32>) -> Vec<NodeInteraction> {
    with_graph(|state| {
        let mut list = Vec::new();
        if let Some(connections) = state.connections.get(&graph) {
            for connection in connections {
                if filter_node.is_some_and(|node| node != connection.source_node && node != connection.dest_node) {
                    continue;
                }
                list.push(connection_interaction(*connection));
            }
        }
        let mut graph_nodes: Vec<(i32, usize)> = state
            .nodes
            .iter()
            .filter_map(|(&node_id, &unit_id)| {
                state
                    .units
                    .get(&unit_id)
                    .filter(|unit| unit.graph == graph)
                    .map(|_| (node_id, unit_id))
            })
            .collect();
        graph_nodes.sort_by_key(|entry| entry.0);
        for (node_id, unit_id) in graph_nodes {
            if filter_node.is_some_and(|node| node != node_id) {
                continue;
            }
            if let Some(unit) = state.units.get(&unit_id) {
                for (&bus, input) in &unit.inputs {
                    if input.callback != 0 {
                        list.push(callback_interaction(node_id, bus, input.callback, input.data));
                    }
                }
            }
        }
        list
    })
}

fn connection_interaction(connection: NodeConnection) -> NodeInteraction {
    let word0 = (connection.source_node as u32 as usize) | ((connection.source_output as usize) << 32);
    let word1 = (connection.dest_node as u32 as usize) | ((connection.dest_input as usize) << 32);
    NodeInteraction {
        interaction_type: INTERACTION_CONNECTION,
        padding: 0,
        payload: [word0, word1, 0],
    }
}

fn callback_interaction(dest_node: i32, dest_input: u32, callback: usize, user_data: usize) -> NodeInteraction {
    let word0 = (dest_node as u32 as usize) | ((dest_input as usize) << 32);
    NodeInteraction {
        interaction_type: INTERACTION_INPUT_CALLBACK,
        padding: 0,
        payload: [word0, callback, user_data],
    }
}

extern "C" fn graph_remove_node(graph: usize, node: i32) -> i32 {
    with_graph(|state| {
        let Some(&unit_id) = state.nodes.get(&node) else {
            return NODE_NOT_FOUND;
        };
        if state.units.get(&unit_id).is_none_or(|unit| unit.graph != graph) {
            return NODE_NOT_FOUND;
        }
        state.nodes.remove(&node);
        state.units.remove(&unit_id);
        state
            .unit_connections
            .retain(|(destination, _), (source, _)| *destination != unit_id && *source != unit_id);
        if let Some(order) = state.graph_nodes.get_mut(&graph) {
            order.retain(|&entry| entry != node);
        }
        if let Some(connections) = state.connections.get_mut(&graph) {
            connections.retain(|item| item.source_node != node && item.dest_node != node);
        }
        0
    })
}

extern "C" fn graph_get_node_count(graph: usize, out_count: *mut u32) -> i32 {
    if out_count.is_null() {
        return PARAMETER_ERROR;
    }
    let count = with_graph(|state| state.graph_nodes.get(&graph).map_or(0, Vec::len) as u32);
    unsafe { *out_count = count };
    0
}

extern "C" fn graph_get_ind_node(graph: usize, index: u32, out_node: *mut i32) -> i32 {
    if out_node.is_null() {
        return PARAMETER_ERROR;
    }
    let found = with_graph(|state| {
        state
            .graph_nodes
            .get(&graph)
            .and_then(|order| order.get(index as usize).copied())
    });
    let Some(node_id) = found else {
        return NODE_NOT_FOUND;
    };
    unsafe { *out_node = node_id };
    0
}

extern "C" fn graph_disconnect_node_input(graph: usize, dest_node: i32, dest_input: u32) -> i32 {
    with_graph(|state| {
        if let Some(connections) = state.connections.get_mut(&graph) {
            connections.retain(|item| !(item.dest_node == dest_node && item.dest_input == dest_input));
        }
        if let Some(&unit_id) = state.nodes.get(&dest_node) {
            if let Some(unit) = state.units.get_mut(&unit_id) {
                if let Some(input) = unit.inputs.get_mut(&dest_input) {
                    input.callback = 0;
                    input.data = 0;
                    input.generation = next_generation();
                }
            }
        }
    });
    0
}

extern "C" fn graph_clear_connections(graph: usize) -> i32 {
    with_graph(|state| {
        if let Some(connections) = state.connections.get_mut(&graph) {
            connections.clear();
        }
    });
    0
}

extern "C" fn graph_get_number_of_interactions(graph: usize, out_count: *mut u32) -> i32 {
    if out_count.is_null() {
        return PARAMETER_ERROR;
    }
    let interactions = collect_interactions(graph, None);
    unsafe { *out_count = interactions.len() as u32 };
    0
}

extern "C" fn graph_get_interaction_info(graph: usize, index: u32, out_interaction: *mut u8) -> i32 {
    if out_interaction.is_null() {
        return PARAMETER_ERROR;
    }
    let interactions = collect_interactions(graph, None);
    let Some(&entry) = interactions.get(index as usize) else {
        return PARAMETER_ERROR;
    };
    unsafe { (out_interaction as *mut NodeInteraction).write_unaligned(entry) };
    0
}

extern "C" fn graph_count_node_interactions(graph: usize, node: i32, out_count: *mut u32) -> i32 {
    if out_count.is_null() {
        return PARAMETER_ERROR;
    }
    let interactions = collect_interactions(graph, Some(node));
    unsafe { *out_count = interactions.len() as u32 };
    0
}

extern "C" fn graph_get_node_interactions(
    graph: usize,
    node: i32,
    io_count: *mut u32,
    out_interactions: *mut u8,
) -> i32 {
    if io_count.is_null() {
        return PARAMETER_ERROR;
    }
    let interactions = collect_interactions(graph, Some(node));
    let capacity = unsafe { *io_count } as usize;
    let copied = interactions.len().min(capacity);
    if !out_interactions.is_null() {
        for (index, &entry) in interactions.iter().take(copied).enumerate() {
            unsafe {
                (out_interactions as *mut NodeInteraction)
                    .add(index)
                    .write_unaligned(entry);
            }
        }
    }
    unsafe { *io_count = copied as u32 };
    0
}

extern "C" fn graph_is_open(graph: usize, out_open: *mut u8) -> i32 {
    if out_open.is_null() {
        return PARAMETER_ERROR;
    }
    let open = with_graph(|state| state.open.get(&graph).copied().unwrap_or(false));
    unsafe { *out_open = u8::from(open) };
    0
}

extern "C" fn graph_is_initialized(graph: usize, out_initialized: *mut u8) -> i32 {
    if out_initialized.is_null() {
        return PARAMETER_ERROR;
    }
    let initialized = with_graph(|state| state.initialized.get(&graph).copied().unwrap_or(false));
    unsafe { *out_initialized = u8::from(initialized) };
    0
}

extern "C" fn graph_get_cpu_load(_graph: usize, out_load: *mut f32) -> i32 {
    if out_load.is_null() {
        return PARAMETER_ERROR;
    }
    unsafe { *out_load = 0.0 };
    0
}

extern "C" fn graph_get_max_cpu_load(_graph: usize, out_load: *mut f32) -> i32 {
    if out_load.is_null() {
        return PARAMETER_ERROR;
    }
    unsafe { *out_load = 0.0 };
    0
}

extern "C" fn graph_add_render_notify(graph: usize, callback: usize, user_data: usize) -> i32 {
    if callback == 0 {
        return PARAMETER_ERROR;
    }
    with_graph(|state| {
        let list = state.graph_notifies.entry(graph).or_default();
        if !list.contains(&(callback, user_data)) {
            list.push((callback, user_data));
        }
    });
    0
}

extern "C" fn graph_remove_render_notify(graph: usize, callback: usize, user_data: usize) -> i32 {
    with_graph(|state| {
        if let Some(list) = state.graph_notifies.get_mut(&graph) {
            list.retain(|&entry| entry != (callback, user_data));
        }
    });
    0
}

extern "C" fn unit_reset(unit: usize, _scope: u32, element: u32) -> i32 {
    let exists = with_input(unit, element, |input| {
        input.generation = next_generation();
    });
    if exists.is_some() {
        0
    } else {
        INVALID_PROPERTY
    }
}

extern "C" fn unit_get_property_info(
    unit: usize,
    property_id: u32,
    _scope: u32,
    _element: u32,
    out_size: *mut u32,
    out_writable: *mut u8,
) -> i32 {
    let exists = with_graph(|state| state.units.contains_key(&unit));
    if !exists {
        return INVALID_PROPERTY;
    }
    let (size, writable) = match property_id {
        STREAM_FORMAT => (ASBD_SIZE, true),
        ELEMENT_COUNT | MAXIMUM_FRAMES_PER_SLICE => (4, true),
        SET_RENDER_CALLBACK => (16, true),
        _ => return INVALID_PROPERTY,
    };
    if !out_size.is_null() {
        unsafe { *out_size = size };
    }
    if !out_writable.is_null() {
        unsafe { *out_writable = u8::from(writable) };
    }
    0
}

extern "C" fn unit_add_property_listener(unit: usize, property_id: u32, listener: usize, user_data: usize) -> i32 {
    if listener == 0 {
        return PARAMETER_ERROR;
    }
    with_graph(|state| {
        let Some(unit_entry) = state.units.get_mut(&unit) else {
            return INVALID_PROPERTY;
        };
        unit_entry.property_listeners.push((property_id, listener, user_data));
        0
    })
}

extern "C" fn unit_remove_property_listener(unit: usize, property_id: u32, listener: usize, user_data: usize) -> i32 {
    with_graph(|state| {
        let Some(unit_entry) = state.units.get_mut(&unit) else {
            return INVALID_PROPERTY;
        };
        unit_entry
            .property_listeners
            .retain(|&entry| entry != (property_id, listener, user_data));
        0
    })
}

extern "C" fn unit_add_render_notify(unit: usize, callback: usize, user_data: usize) -> i32 {
    if callback == 0 {
        return PARAMETER_ERROR;
    }
    with_graph(|state| {
        let Some(unit_entry) = state.units.get_mut(&unit) else {
            return INVALID_PROPERTY;
        };
        if !unit_entry.render_notifies.contains(&(callback, user_data)) {
            unit_entry.render_notifies.push((callback, user_data));
        }
        0
    })
}

extern "C" fn unit_remove_render_notify(unit: usize, callback: usize, user_data: usize) -> i32 {
    with_graph(|state| {
        let Some(unit_entry) = state.units.get_mut(&unit) else {
            return INVALID_PROPERTY;
        };
        unit_entry
            .render_notifies
            .retain(|&entry| entry != (callback, user_data));
        0
    })
}

extern "C" fn unit_schedule_parameters(unit: usize, events: *const u8, event_count: u32) -> i32 {
    if event_count > 0 && events.is_null() {
        return PARAMETER_ERROR;
    }
    // AudioUnitParameterEvent: scope(4), element(4), parameter(4), eventType(4), union(16) = 32 bytes.
    const EVENT_STRIDE: usize = 32;
    for index in 0..event_count as usize {
        let entry = unsafe { events.add(index * EVENT_STRIDE) };
        let scope = unsafe { *(entry as *const u32) };
        let element = unsafe { *(entry.add(4) as *const u32) };
        let parameter = unsafe { *(entry.add(8) as *const u32) };
        let event_type = unsafe { *(entry.add(12) as *const u32) };
        let value = match event_type {
            PARAMETER_EVENT_IMMEDIATE => unsafe { *(entry.add(20) as *const f32) },
            PARAMETER_EVENT_RAMPED => unsafe { *(entry.add(28) as *const f32) },
            _ => continue,
        };
        let status = unit_controls::unit_set_parameter(unit, parameter, scope, element, value, 0);
        if status != 0 {
            return status;
        }
    }
    0
}

extern "C" fn unit_process(unit: usize, flags: *mut u32, stamp: *const u8, frames: u32, buffer_list: *mut u8) -> i32 {
    unit_controls::unit_render(unit, flags, stamp, 0, frames, buffer_list)
}

extern "C" fn unit_process_multiple(
    unit: usize,
    flags: *mut u32,
    stamp: *const u8,
    frames: u32,
    _input_count: u32,
    _inputs: *const *const u8,
    output_count: u32,
    outputs: *const *mut u8,
) -> i32 {
    if output_count > 0 && outputs.is_null() {
        return PARAMETER_ERROR;
    }
    for index in 0..output_count as usize {
        let list = unsafe { *outputs.add(index) };
        let status = unit_controls::unit_render(unit, flags, stamp, index as u32, frames, list);
        if status != 0 {
            return status;
        }
    }
    0
}

extern "C" fn component_count(description: *const u32) -> u32 {
    if description.is_null() {
        return (components().len() + custom_component_handles().len()) as u32;
    }
    let want = unsafe { std::slice::from_raw_parts(description, 3) };
    let mut matches = 0u32;
    for &handle in components().iter().chain(custom_component_handles().iter()) {
        let words = unsafe { &*(handle as *const [u32; 5]) };
        if (0..3).all(|i| want[i] == 0 || want[i] == words[i]) {
            matches += 1;
        }
    }
    matches
}

extern "C" fn component_copy_name(component: usize, out_name: *mut Id) -> i32 {
    if component == 0 || out_name.is_null() {
        return PARAMETER_ERROR;
    }
    if let Some(name) = REGISTERED_COMPONENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|entry| entry.handle == component)
        .map(|entry| entry.name.clone())
    {
        unsafe { *out_name = string::make(&name) };
        return 0;
    }
    if !components().contains(&component) {
        return PARAMETER_ERROR;
    }
    let words = unsafe { *(component as *const [u32; 5]) };
    let label = match &words[1].to_be_bytes() {
        b"rioc" => "Apple: RemoteIO",
        b"vpio" => "Apple: VoiceProcessingIO",
        b"3dem" => "Apple: AU3DMixerEmbedded",
        b"mcmx" => "Apple: AUMultiChannelMixer",
        _ => "Apple: AudioUnit",
    };
    unsafe { *out_name = string::make(label) };
    0
}

extern "C" fn component_get_version(component: usize, out_version: *mut u32) -> i32 {
    if component == 0 || out_version.is_null() {
        return PARAMETER_ERROR;
    }
    if let Some(version) = REGISTERED_COMPONENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|entry| entry.handle == component)
        .map(|entry| entry.version)
    {
        unsafe { *out_version = version };
        return 0;
    }
    if !components().contains(&component) {
        return PARAMETER_ERROR;
    }
    unsafe { *out_version = DEFAULT_COMPONENT_VERSION };
    0
}

extern "C" fn component_instance_can_do(instance: usize, _selector: i16) -> u8 {
    let exists = with_graph(|state| state.units.contains_key(&instance));
    u8::from(exists)
}

extern "C" fn component_instance_get_component(instance: usize) -> usize {
    with_graph(|state| {
        let unit = state.units.get(&instance)?;
        if unit.component_handle != 0 {
            return Some(unit.component_handle);
        }
        components()
            .iter()
            .copied()
            .find(|&handle| unsafe { *(handle as *const [u32; 5]) }[..3] == unit.description[..3])
    })
    .unwrap_or(0)
}

extern "C" fn component_register(description: *const u32, name: Id, version: u32, _factory: usize) -> usize {
    if description.is_null() {
        return 0;
    }
    let mut words = [0u32; 5];
    words.copy_from_slice(unsafe { std::slice::from_raw_parts(description, 5) });
    let handle = leak(words);
    let label = if name != 0 {
        string::get(name)
    } else {
        "Custom AudioComponent".to_string()
    };
    REGISTERED_COMPONENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(RegisteredComponent {
            handle,
            description: words,
            name: label,
            version,
        });
    handle
}

extern "C" fn music_device_midi_event(unit: usize, _status: u32, _data1: u32, _data2: u32, _offset: u32) -> i32 {
    if with_graph(|state| state.units.contains_key(&unit)) {
        0
    } else {
        INVALID_PROPERTY
    }
}

extern "C" fn music_device_sysex(unit: usize, data: *const u8, length: u32) -> i32 {
    if length > 0 && data.is_null() {
        return PARAMETER_ERROR;
    }
    if with_graph(|state| state.units.contains_key(&unit)) {
        0
    } else {
        INVALID_PROPERTY
    }
}

extern "C" fn music_device_start_note(
    unit: usize,
    _instrument: u32,
    _group: u32,
    out_note_id: *mut u32,
    _offset: u32,
    params: *const u8,
) -> i32 {
    if params.is_null() {
        return PARAMETER_ERROR;
    }
    if !with_graph(|state| state.units.contains_key(&unit)) {
        return INVALID_PROPERTY;
    }
    let note_id = NEXT_NOTE_INSTANCE.fetch_add(1, Ordering::Relaxed);
    if !out_note_id.is_null() {
        unsafe { *out_note_id = note_id };
    }
    0
}

extern "C" fn music_device_stop_note(unit: usize, _group: u32, _note_id: u32, _offset: u32) -> i32 {
    if with_graph(|state| state.units.contains_key(&unit)) {
        0
    } else {
        INVALID_PROPERTY
    }
}

extern "C" fn ca_show_file(_object: usize, _file: usize) {}
