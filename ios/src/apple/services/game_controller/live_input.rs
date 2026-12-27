//! `GCControllerLiveInput`, `GCControllerInputState`, and `GCPhysicalInputElementCollection`.
//!
//! Used by `super::{register, devices, update_button, update_axis, update_dpad}` to back
//! `-[GCController input]`, live physical input element collections, snapshots (`-capture`), and
//! queued state diffs (`-nextInputState`).
//!
//! Uses `super::{devices, dispatch_on_queue, elements, live_elements, profiles, INSTANCE_SIZE}`,
//! `crate::apple::core_data::{collections, run_loop, string}`,
//! `crate::apple::shared::{counted, handler_blocks, object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: storage keys and state tables, `register`, live input creation and
//! host input notifications, snapshot/diff builders, and Objective-C methods.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use super::{devices, dispatch_on_queue, elements, live_elements, profiles, INSTANCE_SIZE};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::shared::counted;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{define_class, methods, register_empty_protocol};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const KEY_LIVE_INPUT: &str = "gcControllerLiveInput";
const KEY_DEVICE: &str = "gcLiveDevice";
const KEY_QUEUE: &str = "gcLiveQueue";
const KEY_TIMESTAMP: &str = "gcLiveTimestamp";
const KEY_QUEUE_DEPTH: &str = "gcLiveQueueDepth";

const HANDLER_ELEMENT_CHANGED: &str = "gcLiveElementChangedHandler";
const HANDLER_STATE_AVAILABLE: &str = "gcLiveStateAvailableHandler";

const CHANGE_UNKNOWN: isize = -1;
const CHANGE_NONE: isize = 0;
const CHANGE_CHANGED: isize = 1;

#[derive(Default)]
struct CollectionData {
    ordered: Vec<Id>,
    by_name: HashMap<String, Id>,
}

#[derive(Default)]
struct StateData {
    elements: Id,
    buttons: Id,
    axes: Id,
    switches: Id,
    dpads: Id,
    ordered_entries: Vec<(String, ElementGroup, Id)>,
    changed_names: Vec<String>,
    buffered_diffs: VecDeque<Id>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ElementGroup {
    Button,
    Axis,
    DirectionPad,
}

static COLLECTIONS: Mutex<Option<HashMap<Id, CollectionData>>> = Mutex::new(None);
static STATES: Mutex<Option<HashMap<Id, StateData>>> = Mutex::new(None);

/// Registers `GCPhysicalInputElementCollection`, `GCControllerInputState`, and `GCControllerLiveInput`.
pub(super) fn register() {
    live_elements::register();

    let state_protocol = register_empty_protocol("GCDevicePhysicalInputState");
    let input_protocol = register_empty_protocol("GCDevicePhysicalInput");
    let diff_protocol = register_empty_protocol("GCDevicePhysicalInputStateDiff");

    let collection = define_class("GCPhysicalInputElementCollection", "NSObject", INSTANCE_SIZE);
    methods(
        collection,
        &[
            ("count", collection_count as usize),
            ("elementEnumerator", collection_enumerator as usize),
            ("objectForKeyedSubscript:", collection_subscript as usize),
        ],
    );

    let state = define_class("GCControllerInputState", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(state, &[state_protocol, diff_protocol]);
    methods(
        state,
        &[
            ("device", state_device as usize),
            ("lastEventTimestamp", state_last_timestamp as usize),
            ("lastEventLatency", state_last_latency as usize),
            ("elements", state_elements as usize),
            ("buttons", state_buttons as usize),
            ("axes", state_axes as usize),
            ("switches", state_switches as usize),
            ("dpads", state_dpads as usize),
            ("objectForKeyedSubscript:", state_subscript as usize),
            ("changeForElement:", state_change_for_element as usize),
            ("changedElements", state_changed_elements as usize),
        ],
    );

    let live = define_class("GCControllerLiveInput", "GCControllerInputState", INSTANCE_SIZE);
    runtime::add_protocols(live, &[input_protocol, state_protocol]);
    methods(
        live,
        &[
            ("unmappedInput", live_unmapped_input as usize),
            ("queue", live_queue as usize),
            ("setQueue:", live_set_queue as usize),
            ("elementValueDidChangeHandler", live_element_handler as usize),
            ("setElementValueDidChangeHandler:", live_set_element_handler as usize),
            ("inputStateAvailableHandler", live_state_available_handler as usize),
            (
                "setInputStateAvailableHandler:",
                live_set_state_available_handler as usize,
            ),
            ("inputStateQueueDepth", live_queue_depth as usize),
            ("setInputStateQueueDepth:", live_set_queue_depth as usize),
            ("capture", live_capture as usize),
            ("nextInputState", live_next_state as usize),
        ],
    );
}

/// Returns or lazily builds `controller`'s `GCControllerLiveInput`.
pub(super) fn live_input_for(controller: Id) -> Id {
    if controller == 0 {
        return 0;
    }
    let existing = property_get(controller, KEY_LIVE_INPUT).unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let live = runtime::alloc_instance(runtime::class_named("GCControllerLiveInput"));
    property_set(live, KEY_DEVICE, controller as u64);
    property_set(live, KEY_QUEUE_DEPTH, 1);

    let profile = runtime::send(controller, "physicalInputProfile", &[]);
    let (legacy_buttons, legacy_axes, legacy_dpads) = profiles::profile_element_entries(profile);

    let mut entries = Vec::new();
    let mut all_elements = CollectionData::default();
    let mut buttons_collection = CollectionData::default();
    let mut axes_collection = CollectionData::default();
    let switches_collection = CollectionData::default();
    let mut dpads_collection = CollectionData::default();

    for (name, legacy) in legacy_dpads {
        let aliases = live_elements::aliases_for(&name, legacy);
        let localized = runtime::send(legacy, "localizedName", &[]);
        let symbol = runtime::send(legacy, "sfSymbolsName", &[]);
        let analog = runtime::send(legacy, "isAnalog", &[]) & 1 != 0;
        let element = live_elements::make_live_dpad(aliases, localized, symbol, analog);
        add_collection_entry(&mut all_elements, &name, aliases, element);
        add_collection_entry(&mut dpads_collection, &name, aliases, element);
        entries.push((name, ElementGroup::DirectionPad, element));
    }

    for (name, legacy) in legacy_buttons {
        if elements::element_parent(legacy) != 0 {
            continue;
        }
        let aliases = live_elements::aliases_for(&name, legacy);
        let localized = runtime::send(legacy, "localizedName", &[]);
        let symbol = runtime::send(legacy, "sfSymbolsName", &[]);
        let analog = runtime::send(legacy, "isAnalog", &[]) & 1 != 0;
        let element = live_elements::make_live_button(aliases, localized, symbol, analog);
        add_collection_entry(&mut all_elements, &name, aliases, element);
        add_collection_entry(&mut buttons_collection, &name, aliases, element);
        entries.push((name, ElementGroup::Button, element));
    }

    for (name, legacy) in legacy_axes {
        if elements::element_parent(legacy) != 0 {
            continue;
        }
        let aliases = live_elements::aliases_for(&name, legacy);
        let localized = runtime::send(legacy, "localizedName", &[]);
        let symbol = runtime::send(legacy, "sfSymbolsName", &[]);
        let analog = runtime::send(legacy, "isAnalog", &[]) & 1 != 0;
        let element = live_elements::make_live_axis(aliases, localized, symbol, analog);
        add_collection_entry(&mut all_elements, &name, aliases, element);
        add_collection_entry(&mut axes_collection, &name, aliases, element);
        entries.push((name, ElementGroup::Axis, element));
    }

    let state = StateData {
        elements: wrap_collection(all_elements),
        buttons: wrap_collection(buttons_collection),
        axes: wrap_collection(axes_collection),
        switches: wrap_collection(switches_collection),
        dpads: wrap_collection(dpads_collection),
        ordered_entries: entries,
        changed_names: Vec::new(),
        buffered_diffs: VecDeque::new(),
    };
    STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(live, state);
    property_set_new(controller, KEY_LIVE_INPUT, live);
    live
}

/// Propagates a host button update into `controller`'s live input if it has been accessed.
pub(super) fn notify_button(controller: Id, input_name: &str, value: f32, pressed: bool, touched: bool, queue: Id) {
    let live = property_get(controller, KEY_LIVE_INPUT).unwrap_or(0) as Id;
    if live == 0 {
        return;
    }
    let Some((canonical, element)) = find_live_element(live, input_name, ElementGroup::Button) else {
        return;
    };
    let timestamp = run_loop::media_time();
    if let Some(fire_inputs) = live_elements::update_live_button(element, value, pressed, touched, timestamp) {
        finish_live_update(live, canonical, element, timestamp, queue, fire_inputs);
    }
}

/// Propagates a host axis update into `controller`'s live input if it has been accessed.
pub(super) fn notify_axis(controller: Id, input_name: &str, value: f32, queue: Id) {
    let live = property_get(controller, KEY_LIVE_INPUT).unwrap_or(0) as Id;
    if live == 0 {
        return;
    }
    let Some((canonical, element)) = find_live_element(live, input_name, ElementGroup::Axis) else {
        return;
    };
    let timestamp = run_loop::media_time();
    if let Some(fire_inputs) = live_elements::update_live_axis(element, value, timestamp) {
        finish_live_update(live, canonical, element, timestamp, queue, fire_inputs);
    }
}

/// Propagates a host direction-pad update into `controller`'s live input if it has been accessed.
pub(super) fn notify_dpad(controller: Id, input_name: &str, x: f32, y: f32, queue: Id) {
    let live = property_get(controller, KEY_LIVE_INPUT).unwrap_or(0) as Id;
    if live == 0 {
        return;
    }
    let Some((canonical, element)) = find_live_element(live, input_name, ElementGroup::DirectionPad) else {
        return;
    };
    let timestamp = run_loop::media_time();
    if let Some(fire_inputs) = live_elements::update_live_dpad(element, x, y, timestamp) {
        finish_live_update(live, canonical, element, timestamp, queue, fire_inputs);
    }
}

fn finish_live_update(
    live: Id,
    canonical: String,
    element: Id,
    timestamp: f64,
    fallback_queue: Id,
    fire_inputs: Box<dyn FnOnce() + Send>,
) {
    property_set(live, KEY_TIMESTAMP, timestamp.to_bits());
    let depth = live_queue_depth(live, 0).max(1) as usize;
    let should_signal_available = if handler_blocks::get(live, HANDLER_STATE_AVAILABLE) != 0 || depth > 1 {
        let diff = build_snapshot(live, vec![canonical]);
        let mut table = STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(state) = table.as_mut().and_then(|map| map.get_mut(&live)) {
            let was_empty = state.buffered_diffs.is_empty();
            while state.buffered_diffs.len() >= depth {
                if let Some(old) = state.buffered_diffs.pop_front() {
                    counted::release(old);
                }
            }
            state.buffered_diffs.push_back(diff);
            was_empty
        } else {
            counted::release(diff);
            false
        }
    } else {
        false
    };

    let target_queue = match property_get(live, KEY_QUEUE).unwrap_or(0) as Id {
        0 => fallback_queue,
        chosen => chosen,
    };
    let work = move || {
        fire_inputs();
        invoke_element_changed(live, element);
        if should_signal_available {
            invoke_state_available(live);
        }
    };
    if target_queue == 0 {
        work();
    } else {
        dispatch_on_queue(target_queue, Box::new(work));
    }
}

fn find_live_element(live: Id, input_name: &str, group: ElementGroup) -> Option<(String, Id)> {
    let table = STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = table.as_ref()?.get(&live)?;
    let canonical = canonical_name_for(input_name);
    for (name, kind, element) in &state.ordered_entries {
        if *kind == group && (name == input_name || name == canonical) {
            return Some((name.clone(), *element));
        }
    }
    None
}

fn canonical_name_for(name: &str) -> &str {
    match name {
        "buttonA" => "Button A",
        "buttonB" => "Button B",
        "buttonX" => "Button X",
        "buttonY" => "Button Y",
        "buttonMenu" => "Button Menu",
        "buttonOptions" => "Button Options",
        "buttonHome" => "Button Home",
        "leftShoulder" => "Left Shoulder",
        "rightShoulder" => "Right Shoulder",
        "leftTrigger" => "Left Trigger",
        "rightTrigger" => "Right Trigger",
        "leftThumbstickButton" => "Left Thumbstick Button",
        "rightThumbstickButton" => "Right Thumbstick Button",
        "dpad" => "Direction Pad",
        "leftThumbstick" => "Left Thumbstick",
        "rightThumbstick" => "Right Thumbstick",
        other => other,
    }
}

fn add_collection_entry(collection: &mut CollectionData, primary: &str, aliases: Id, element: Id) {
    collection.ordered.push(element);
    collection.by_name.insert(primary.to_string(), element);
    if aliases != 0 {
        let objects = runtime::send(aliases, "allObjects", &[]);
        for alias in collections::array_items(objects) {
            collection.by_name.insert(string::get(alias), element);
        }
    }
}

fn wrap_collection(data: CollectionData) -> Id {
    let collection = runtime::alloc_instance(runtime::class_named("GCPhysicalInputElementCollection"));
    COLLECTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(collection, data);
    collection
}

fn build_snapshot(source: Id, changed_names: Vec<String>) -> Id {
    let entries: Vec<(String, ElementGroup, Id)> = {
        let table = STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .as_ref()
            .and_then(|map| map.get(&source))
            .map(|state| state.ordered_entries.clone())
            .unwrap_or_default()
    };

    let mut cloned_entries = Vec::with_capacity(entries.len());
    let mut all_elements = CollectionData::default();
    let mut buttons_collection = CollectionData::default();
    let mut axes_collection = CollectionData::default();
    let switches_collection = CollectionData::default();
    let mut dpads_collection = CollectionData::default();

    for (name, group, original) in entries {
        let copy = live_elements::clone_element(original);
        let aliases = runtime::send(copy, "aliases", &[]);
        add_collection_entry(&mut all_elements, &name, aliases, copy);
        match group {
            ElementGroup::Button => add_collection_entry(&mut buttons_collection, &name, aliases, copy),
            ElementGroup::Axis => add_collection_entry(&mut axes_collection, &name, aliases, copy),
            ElementGroup::DirectionPad => add_collection_entry(&mut dpads_collection, &name, aliases, copy),
        }
        cloned_entries.push((name, group, copy));
    }

    let snapshot = runtime::alloc_instance(runtime::class_named("GCControllerInputState"));
    property_set(snapshot, KEY_DEVICE, property_get(source, KEY_DEVICE).unwrap_or(0));
    property_set(
        snapshot,
        KEY_TIMESTAMP,
        property_get(source, KEY_TIMESTAMP).unwrap_or(0),
    );
    STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            snapshot,
            StateData {
                elements: wrap_collection(all_elements),
                buttons: wrap_collection(buttons_collection),
                axes: wrap_collection(axes_collection),
                switches: wrap_collection(switches_collection),
                dpads: wrap_collection(dpads_collection),
                ordered_entries: cloned_entries,
                changed_names,
                buffered_diffs: VecDeque::new(),
            },
        );
    snapshot
}

fn invoke_element_changed(live: Id, element: Id) {
    let block = handler_blocks::copy_for_call(live, HANDLER_ELEMENT_CHANGED);
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, live, element);
    handler_blocks::release(block);
}

fn invoke_state_available(live: Id) {
    let block = handler_blocks::copy_for_call(live, HANDLER_STATE_AVAILABLE);
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, live);
    handler_blocks::release(block);
}

extern "C" fn collection_count(this: Id, _: Sel) -> usize {
    COLLECTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0, |data| data.ordered.len())
}

extern "C" fn collection_enumerator(this: Id, _: Sel) -> Id {
    let items: Vec<Id> = COLLECTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map(|data| data.ordered.clone())
        .unwrap_or_default();
    let list = collections::array_from(&items);
    let enumerator = runtime::send(list, "objectEnumerator", &[]);
    counted::release(list);
    enumerator
}

extern "C" fn collection_subscript(this: Id, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    let name = string::get(key);
    COLLECTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .and_then(|data| {
            data.by_name
                .get(&name)
                .or_else(|| data.by_name.get(canonical_name_for(&name)))
                .copied()
        })
        .unwrap_or(0)
}

extern "C" fn state_device(this: Id, _: Sel) -> Id {
    property_get(this, KEY_DEVICE).unwrap_or(0) as Id
}

extern "C" fn state_last_timestamp(this: Id, _: Sel) -> f64 {
    property_get(this, KEY_TIMESTAMP).map_or(0.0, f64::from_bits)
}

extern "C" fn state_last_latency(_this: Id, _: Sel) -> f64 {
    0.0
}

fn state_collection(this: Id, select: fn(&StateData) -> Id) -> Id {
    STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0, select)
}

extern "C" fn state_elements(this: Id, _: Sel) -> Id {
    state_collection(this, |state| state.elements)
}

extern "C" fn state_buttons(this: Id, _: Sel) -> Id {
    state_collection(this, |state| state.buttons)
}

extern "C" fn state_axes(this: Id, _: Sel) -> Id {
    state_collection(this, |state| state.axes)
}

extern "C" fn state_switches(this: Id, _: Sel) -> Id {
    state_collection(this, |state| state.switches)
}

extern "C" fn state_dpads(this: Id, _: Sel) -> Id {
    state_collection(this, |state| state.dpads)
}

extern "C" fn state_subscript(this: Id, _: Sel, key: Id) -> Id {
    let elements_collection = state_elements(this, 0);
    if elements_collection == 0 {
        return 0;
    }
    collection_subscript(elements_collection, 0, key)
}

extern "C" fn state_change_for_element(this: Id, _: Sel, element: Id) -> isize {
    if element == 0 {
        return CHANGE_UNKNOWN;
    }
    let aliases_set = runtime::send(element, "aliases", &[]);
    let alias_names: Vec<String> = if aliases_set != 0 {
        collections::array_items(runtime::send(aliases_set, "allObjects", &[]))
            .into_iter()
            .map(string::get)
            .collect()
    } else {
        Vec::new()
    };
    let table = STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.as_ref().and_then(|map| map.get(&this)) else {
        return CHANGE_UNKNOWN;
    };
    let known = state
        .ordered_entries
        .iter()
        .any(|(name, _, item)| *item == element || alias_names.iter().any(|alias| alias == name));
    if !known {
        return CHANGE_UNKNOWN;
    }
    let changed = state.changed_names.iter().any(|name| {
        alias_names.iter().any(|alias| alias == name)
            || state
                .ordered_entries
                .iter()
                .any(|(entry_name, _, item)| entry_name == name && *item == element)
    });
    if changed {
        CHANGE_CHANGED
    } else {
        CHANGE_NONE
    }
}

extern "C" fn state_changed_elements(this: Id, _: Sel) -> Id {
    let changed: Vec<Id> = {
        let table = STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .as_ref()
            .and_then(|map| map.get(&this))
            .map(|state| {
                state
                    .changed_names
                    .iter()
                    .filter_map(|name| {
                        state
                            .ordered_entries
                            .iter()
                            .find(|(entry_name, _, _)| entry_name == name)
                            .map(|(_, _, element)| *element)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let list = collections::array_from(&changed);
    let enumerator = runtime::send(list, "objectEnumerator", &[]);
    counted::release(list);
    enumerator
}

extern "C" fn live_unmapped_input(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn live_queue(this: Id, _: Sel) -> Id {
    match property_get(this, KEY_QUEUE).unwrap_or(0) as Id {
        0 => devices::controller_handler_queue(state_device(this, 0)),
        stored => stored,
    }
}

extern "C" fn live_set_queue(this: Id, _: Sel, queue: Id) {
    property_set_object(this, KEY_QUEUE, queue);
}

extern "C" fn live_element_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_ELEMENT_CHANGED)
}

extern "C" fn live_set_element_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_ELEMENT_CHANGED, block);
}

extern "C" fn live_state_available_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_STATE_AVAILABLE)
}

extern "C" fn live_set_state_available_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_STATE_AVAILABLE, block);
}

extern "C" fn live_queue_depth(this: Id, _: Sel) -> isize {
    property_get(this, KEY_QUEUE_DEPTH).map_or(1, |value| value as isize)
}

extern "C" fn live_set_queue_depth(this: Id, _: Sel, depth: isize) {
    property_set(this, KEY_QUEUE_DEPTH, depth.max(1) as u64);
}

extern "C" fn live_capture(this: Id, _: Sel) -> Id {
    counted::autorelease(build_snapshot(this, Vec::new()))
}

extern "C" fn live_next_state(this: Id, _: Sel) -> Id {
    let next = STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.get_mut(&this))
        .and_then(|state| state.buffered_diffs.pop_front());
    next.map_or(0, counted::autorelease)
}
