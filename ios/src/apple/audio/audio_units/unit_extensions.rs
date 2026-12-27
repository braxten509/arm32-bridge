//! Extended `AUAudioUnit` methods: instantiation, busses, presets, state, MIDI, and hardware I/O.
//!
//! Used by `super::register` to install all remaining public AudioToolbox methods on `AUAudioUnit`.
//!
//! Uses `super::{busses, older_unit_rendering}`, `crate::apple::audio::avfaudio_extras::components`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, done_blocks,
//! handler_blocks, object, properties, stubs}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: observer/preset/description tables, `register`, property accessors, and
//! `AUAudioUnit` Objective-C methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use super::busses::{default_bus, BUS_TYPE_INPUT, BUS_TYPE_OUTPUT};
use super::older_unit_rendering;
use super::unit_parameters::{parameters_for_subtype, tail_time_for, UnitParameterInfo};
use crate::apple::audio::avfaudio_extras::components::{
    matching_records, register_custom_component, ComponentDescription,
};
use crate::apple::audio::engine;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

static RENDER_OBSERVERS: Mutex<Option<HashMap<Id, Vec<(usize, usize)>>>> = Mutex::new(None);
static NEXT_RENDER_TOKEN: AtomicUsize = AtomicUsize::new(1);
static COMPONENT_DESCRIPTIONS: Mutex<Option<HashMap<Id, ComponentDescription>>> = Mutex::new(None);

/// Registers extended `AUAudioUnit` class and instance methods.
pub(super) fn register() {
    register_audio_unit_extensions();
}

fn register_audio_unit_extensions() {
    let unit = runtime::class_named("AUAudioUnit");
    if unit == 0 {
        return;
    }
    class_methods(
        unit,
        &[
            (
                "instantiateWithComponentDescription:options:completionHandler:",
                unit_instantiate as usize,
            ),
            (
                "registerSubclass:asComponentDescription:name:version:",
                unit_register_subclass as usize,
            ),
        ],
    );
    methods(
        unit,
        &[
            (
                "initWithComponentDescription:options:error:",
                unit_init_with_description_options as usize,
            ),
            (
                "initWithComponentDescription:error:",
                unit_init_with_description as usize,
            ),
            ("componentDescription", unit_component_description as usize),
            ("component", unit_component as usize),
            ("inputBusses", unit_input_busses as usize),
            ("outputBusses", unit_output_busses as usize),
            ("renderBlock", unit_render_block as usize),
            ("internalRenderBlock", unit_internal_render_block as usize),
            ("scheduleParameterBlock", unit_schedule_parameter_block as usize),
            ("tokenByAddingRenderObserver:", unit_add_render_observer as usize),
            ("removeRenderObserver:", unit_remove_render_observer as usize),
            ("setRenderResourcesAllocated:", unit_set_allocated as usize),
            ("shouldChangeToFormat:forBus:", unit_should_change_format as usize),
            ("channelCapabilities", unit_channel_capabilities as usize),
            ("channelMap", unit_channel_map as usize),
            ("setChannelMap:", unit_set_channel_map as usize),
            ("isRenderingOffline", unit_rendering_offline as usize),
            ("setRenderingOffline:", unit_set_rendering_offline as usize),
            ("canProcessInPlace", stubs::return_true as usize),
            ("renderQuality", unit_render_quality as usize),
            ("setRenderQuality:", unit_set_render_quality as usize),
            ("allParameterValues", stubs::return_true as usize),
            ("isMusicDeviceOrEffect", unit_is_music_device as usize),
            ("virtualMIDICableCount", unit_zero_isize as usize),
            ("scheduleMIDIEventBlock", stubs::return_nil as usize),
            ("scheduleMIDIEventListBlock", stubs::return_nil as usize),
            ("MIDIOutputNames", unit_empty_array as usize),
            ("MIDIOutputEventBlock", unit_midi_output_block as usize),
            ("setMIDIOutputEventBlock:", unit_set_midi_output_block as usize),
            ("MIDIOutputEventListBlock", unit_midi_output_list_block as usize),
            ("setMIDIOutputEventListBlock:", unit_set_midi_output_list_block as usize),
            ("MIDIOutputBufferSizeHint", unit_midi_buffer_hint as usize),
            ("setMIDIOutputBufferSizeHint:", unit_set_midi_buffer_hint as usize),
            ("AudioUnitMIDIProtocol", unit_midi_protocol as usize),
            ("hostMIDIProtocol", unit_host_midi_protocol as usize),
            ("setHostMIDIProtocol:", unit_set_host_midi_protocol as usize),
            ("supportsMPE", stubs::return_false as usize),
            ("providesUserInterface", stubs::return_false as usize),
            ("parametersForOverviewWithCount:", unit_overview_parameters as usize),
            ("contextName", unit_context_name as usize),
            ("setContextName:", unit_set_context_name as usize),
            ("canPerformInput", stubs::return_false as usize),
            ("canPerformOutput", stubs::return_true as usize),
            ("isInputEnabled", unit_input_enabled as usize),
            ("setInputEnabled:", unit_set_input_enabled as usize),
            ("isOutputEnabled", unit_output_enabled as usize),
            ("setOutputEnabled:", unit_set_output_enabled as usize),
            ("outputProvider", unit_output_provider as usize),
            ("setOutputProvider:", unit_set_output_provider as usize),
            ("inputHandler", unit_input_handler as usize),
            ("setInputHandler:", unit_set_input_handler as usize),
            ("deviceID", unit_zero_u32 as usize),
            ("setDeviceID:error:", unit_reject_device as usize),
            ("deviceInputLatency", unit_zero_f64 as usize),
            ("deviceOutputLatency", unit_zero_f64 as usize),
            ("isRunning", unit_is_running as usize),
            ("startHardwareAndReturnError:", unit_start_hardware as usize),
            ("stopHardware", unit_stop_hardware as usize),
            ("musicalContextBlock", unit_musical_context as usize),
            ("setMusicalContextBlock:", unit_set_musical_context as usize),
            ("transportStateBlock", unit_transport_state as usize),
            ("setTransportStateBlock:", unit_set_transport_state as usize),
            ("profileChangedBlock", unit_profile_changed as usize),
            ("setProfileChangedBlock:", unit_set_profile_changed as usize),
            ("profileStateForCable:channel:", unit_profile_state as usize),
            ("enableProfile:cable:onChannel:error:", unit_accept_profile as usize),
            ("disableProfile:cable:onChannel:error:", unit_accept_profile as usize),
            ("messageChannelFor:", unit_message_channel as usize),
            ("migrateFromPlugin", unit_empty_array as usize),
            ("osWorkgroup", stubs::return_nil as usize),
            ("renderContextObserver", stubs::return_nil as usize),
        ],
    );
}

define_property!(
    unit_rendering_offline,
    unit_set_rendering_offline,
    "renderingOffline",
    bool,
    false
);
define_property!(
    unit_render_quality,
    unit_set_render_quality,
    "renderQuality",
    isize,
    127
);
define_property!(
    unit_midi_buffer_hint,
    unit_set_midi_buffer_hint,
    "midiBufferHint",
    isize,
    0
);
define_property!(
    unit_host_midi_protocol,
    unit_set_host_midi_protocol,
    "hostMIDIProtocol",
    i32,
    1
);
define_property!(unit_context_name, unit_set_context_name, "contextName", copy, 0);
define_property!(unit_input_enabled, unit_set_input_enabled, "inputEnabled", bool, false);
define_property!(
    unit_output_enabled,
    unit_set_output_enabled,
    "outputEnabled",
    bool,
    true
);

fn clear_error(error_out: *mut Id) {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
}

extern "C" fn unit_register_subclass(
    _: Class,
    _: Sel,
    subclass: Class,
    description: ComponentDescription,
    name: Id,
    version: u32,
) {
    register_custom_component(description, string::get(name), version, subclass);
}

extern "C" fn unit_instantiate(_: Class, _: Sel, description: ComponentDescription, options: u32, completion: usize) {
    let matching = matching_records(description);
    let target_class = matching
        .first()
        .filter(|record| record.registered_class != 0)
        .map(|record| record.registered_class)
        .unwrap_or_else(|| runtime::class_named("AUAudioUnitV2Bridge"));
    let allocated = runtime::alloc_instance(target_class);
    let mut error: Id = 0;
    let init_selector = runtime::sel("initWithComponentDescription:options:error:");
    let initialized = if let Some(implementation) = runtime::imp_for(allocated, init_selector) {
        let initializer: extern "C" fn(Id, Sel, ComponentDescription, u32, *mut Id) -> Id =
            unsafe { std::mem::transmute(implementation) };
        initializer(allocated, init_selector, description, options, &mut error)
    } else {
        allocated
    };
    done_blocks::tell_words(completion, [initialized, error, 0], vec![initialized]);
}

extern "C" fn unit_init_with_description(
    this: Id,
    selector: Sel,
    description: ComponentDescription,
    error_out: *mut Id,
) -> Id {
    unit_init_with_description_options(this, selector, description, 0, error_out)
}

extern "C" fn unit_init_with_description_options(
    this: Id,
    _: Sel,
    description: ComponentDescription,
    _options: u32,
    error_out: *mut Id,
) -> Id {
    clear_error(error_out);
    COMPONENT_DESCRIPTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(this, description);
    this
}

extern "C" fn unit_component_description(this: Id, _: Sel) -> ComponentDescription {
    stated_description(this)
        .or_else(|| engine_unit_description(this))
        .unwrap_or_default()
}

/// The description the unit was made with; none for an engine node's own unit.
fn stated_description(this: Id) -> Option<ComponentDescription> {
    COMPONENT_DESCRIPTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).copied())
}

fn engine_unit_description(this: Id) -> Option<ComponentDescription> {
    let [component_type, component_sub_type, component_manufacturer] = engine::unit_object_kind(this)?;
    Some(ComponentDescription {
        component_type,
        component_sub_type,
        component_manufacturer,
        ..ComponentDescription::default()
    })
}

extern "C" fn unit_component(this: Id, _: Sel) -> usize {
    let description = unit_component_description(this, 0);
    matching_records(description)
        .first()
        .map(|record| record.handle)
        .unwrap_or(0)
}

fn ensure_bus_array(this: Id, key: &'static str, bus_type: isize) -> Id {
    let existing = property_get(this, key).unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let bus = default_bus(this, bus_type, 0);
    let list = collections::array_from(&[bus]);
    counted::release(bus);
    let array = runtime::alloc_instance(runtime::class_named("AUAudioUnitBusArray"));
    let initialized = runtime::send(
        array,
        "initWithAudioUnit:busType:busses:",
        &[this, bus_type as usize, list],
    );
    counted::release(list);
    property_set_object(this, key, initialized);
    counted::release(initialized);
    initialized
}

extern "C" fn unit_input_busses(this: Id, _: Sel) -> Id {
    ensure_bus_array(this, "inputBusses", BUS_TYPE_INPUT)
}

extern "C" fn unit_output_busses(this: Id, _: Sel) -> Id {
    ensure_bus_array(this, "outputBusses", BUS_TYPE_OUTPUT)
}

extern "C" fn unit_render_block(this: Id, _: Sel) -> usize {
    older_unit_rendering::render_block(this)
}

extern "C" fn unit_internal_render_block(this: Id, _: Sel) -> usize {
    older_unit_rendering::internal_render_block(this)
}

/// Returns the description of `this`, whether standalone or owned by an engine node.
pub(super) fn description_of_unit(this: Id) -> ComponentDescription {
    unit_component_description(this, 0)
}

/// Reports whether `this` was created with an explicit `AudioComponentDescription`.
pub(super) fn has_stated_description(this: Id) -> bool {
    stated_description(this).is_some()
}

/// Returns `(audioUnitName, componentName, manufacturerName)` for a standalone `AUAudioUnit`.
pub(crate) fn standalone_name_parts(this: Id) -> Option<(String, String, String)> {
    let description = stated_description(this)?;
    let record = matching_records(description).into_iter().next()?;
    let full = format!("{}: {}", record.manufacturer_name, record.name);
    Some((record.name, full, record.manufacturer_name))
}

/// Returns the default `tailTime` for a standalone `AUAudioUnit`.
pub(crate) fn standalone_tail_time(this: Id) -> Option<f64> {
    let description = stated_description(this)?;
    Some(tail_time_for(
        description.component_type,
        description.component_sub_type,
    ))
}

/// Returns the built-in global parameters for a standalone `AUAudioUnit`.
pub(crate) fn standalone_tree_entries(this: Id) -> Option<Vec<UnitParameterInfo>> {
    let description = stated_description(this)?;
    Some(parameters_for_subtype(
        description.component_type,
        description.component_sub_type,
    ))
}

/// The description of a unit that the system makes itself, not a subclass of the app's.
pub(super) fn system_component_description(this: Id) -> Option<ComponentDescription> {
    // Not an engine node's unit: the engine renders those itself.
    let description = stated_description(this)?;
    if description.component_type == 0 {
        return None;
    }
    let of_the_app = matching_records(description)
        .first()
        .is_some_and(|record| record.registered_class != 0);
    (!of_the_app).then_some(description)
}

extern "C" fn unit_schedule_parameter_block(_: Id, _: Sel) -> usize {
    0
}

extern "C" fn unit_add_render_observer(this: Id, _: Sel, observer_block: usize) -> isize {
    if observer_block == 0 {
        return 0;
    }
    let token = NEXT_RENDER_TOKEN.fetch_add(1, Ordering::Relaxed);
    let copied = block_copy(observer_block as *mut BlockHeader) as usize;
    RENDER_OBSERVERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .push((token, copied));
    token as isize
}

extern "C" fn unit_remove_render_observer(this: Id, _: Sel, token: isize) {
    let mut removed = Vec::new();
    if let Some(list) = RENDER_OBSERVERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
    {
        list.retain(|&(entry_token, block)| {
            if entry_token == token as usize {
                removed.push(block);
                false
            } else {
                true
            }
        });
    }
    for block in removed {
        block_release(block as *mut BlockHeader);
    }
}

extern "C" fn unit_set_allocated(this: Id, _: Sel, allocated: bool) {
    property_set(this, "allocated", u64::from(allocated));
}

extern "C" fn unit_should_change_format(_: Id, _: Sel, _format: Id, _bus: Id) -> bool {
    true
}

extern "C" fn unit_channel_capabilities(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[collections::number_int(-1), collections::number_int(-1)])
}

extern "C" fn unit_channel_map(this: Id, _: Sel) -> Id {
    property_get(this, "channelMap").unwrap_or(0) as Id
}

extern "C" fn unit_set_channel_map(this: Id, _: Sel, map: Id) {
    let stored = if map != 0 {
        collections::array_from(&collections::array_items(map))
    } else {
        0
    };
    property_set_object(this, "channelMap", stored);
    if stored != 0 {
        counted::release(stored);
    }
}

extern "C" fn unit_is_music_device(this: Id, _: Sel) -> bool {
    let kind = unit_component_description(this, 0).component_type;
    kind == u32::from_be_bytes(*b"aumu") || kind == u32::from_be_bytes(*b"aumf")
}

extern "C" fn unit_zero_isize(_: Id, _: Sel) -> isize {
    0
}

extern "C" fn unit_zero_u32(_: Id, _: Sel) -> u32 {
    0
}

extern "C" fn unit_zero_f64(_: Id, _: Sel) -> f64 {
    0.0
}

extern "C" fn unit_empty_array(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn unit_midi_protocol(_: Id, _: Sel) -> i32 {
    1
}

extern "C" fn unit_midi_output_block(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "MIDIOutputEventBlock")
}

extern "C" fn unit_set_midi_output_block(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "MIDIOutputEventBlock", block);
}

extern "C" fn unit_midi_output_list_block(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "MIDIOutputEventListBlock")
}

extern "C" fn unit_set_midi_output_list_block(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "MIDIOutputEventListBlock", block);
}

extern "C" fn unit_overview_parameters(this: Id, _: Sel, count: isize) -> Id {
    let tree = runtime::send(this, "parameterTree", &[]);
    if tree == 0 || count <= 0 {
        return collections::array_autoreleased(&[]);
    }
    let all = collections::array_items(runtime::send(tree, "allParameters", &[]));
    let addresses: Vec<Id> = all
        .into_iter()
        .take(count as usize)
        .map(|parameter| collections::number_int(runtime::send(parameter, "address", &[]) as i64))
        .collect();
    collections::array_autoreleased(&addresses)
}

extern "C" fn unit_output_provider(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "outputProvider")
}

extern "C" fn unit_set_output_provider(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "outputProvider", block);
}

extern "C" fn unit_input_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "inputHandler")
}

extern "C" fn unit_set_input_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "inputHandler", block);
}

extern "C" fn unit_reject_device(_: Id, _: Sel, _device_id: u32, error_out: *mut Id) -> bool {
    clear_error(error_out);
    false
}

extern "C" fn unit_is_running(this: Id, _: Sel) -> bool {
    property_get(this, "hardwareRunning").unwrap_or(0) != 0
}

extern "C" fn unit_start_hardware(this: Id, _: Sel, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set(this, "hardwareRunning", 1);
    true
}

extern "C" fn unit_stop_hardware(this: Id, _: Sel) {
    property_set(this, "hardwareRunning", 0);
}

extern "C" fn unit_musical_context(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "musicalContextBlock")
}

extern "C" fn unit_set_musical_context(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "musicalContextBlock", block);
}

extern "C" fn unit_transport_state(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "transportStateBlock")
}

extern "C" fn unit_set_transport_state(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "transportStateBlock", block);
}

extern "C" fn unit_profile_changed(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "profileChangedBlock")
}

extern "C" fn unit_set_profile_changed(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "profileChangedBlock", block);
}

extern "C" fn unit_profile_state(_: Id, _: Sel, _cable: u8, channel: u8) -> Id {
    let class = runtime::class_named("MIDICIProfileState");
    if class == 0 {
        return 0;
    }
    let empty = collections::array_from(&[]);
    let state = runtime::send(
        runtime::alloc_instance(class),
        "initWithChannel:enabledProfiles:disabledProfiles:",
        &[usize::from(channel), empty, empty],
    );
    counted::release(empty);
    counted::autorelease(state)
}

extern "C" fn unit_accept_profile(_: Id, _: Sel, _profile: Id, _cable: u8, _channel: u8, error_out: *mut Id) -> bool {
    clear_error(error_out);
    true
}

extern "C" fn unit_message_channel(this: Id, _: Sel, channel_name: Id) -> Id {
    let channel = runtime::alloc_instance(runtime::class_named("_AUMessageChannel"));
    property_set_object(channel, "channelName", channel_name);
    property_set(channel, "ownerAudioUnit", this as u64);
    counted::autorelease(channel)
}
