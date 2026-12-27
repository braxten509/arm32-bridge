//! `AUAudioUnitBus`, `AUAudioUnitBusArray`, presets, V2 bridge, binaural renderer, message channel.
//!
//! Used by `super::{register, unit_extensions}` so audio hosts and plugins can allocate and
//! enumerate busses, manage presets, wrap V2 Audio Units, and open message channels.
//!
//! Uses `crate::apple::audio::engine::formats`, `crate::apple::core_data::collections`,
//! `crate::apple::shared::{counted, handler_blocks, object, properties, stubs}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: fast-enumeration struct, `register`, `default_bus`, and Objective-C
//! methods for bus, bus-array, preset, V2 bridge, binaural renderer, and message channel classes.

use crate::apple::audio::engine::formats;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
pub(super) const BUS_TYPE_INPUT: isize = 1;
pub(super) const BUS_TYPE_OUTPUT: isize = 2;
const DEFAULT_SAMPLE_RATE: f64 = 44_100.0;
const DEFAULT_CHANNELS: u32 = 2;
const PROPERTY_NOT_WRITABLE: isize = -10865;

#[repr(C)]
struct FastEnumerationState {
    state: usize,
    items_pointer: *mut Id,
    mutations_pointer: *mut usize,
    extra: [usize; 5],
}

/// Registers `AUAudioUnitBus`, `AUAudioUnitBusArray`, preset, bridge, binaural, and message channel.
pub(super) fn register() {
    register_bus_classes();
    register_preset_bridge_and_helpers();
}

fn register_bus_classes() {
    let bus = define_class("AUAudioUnitBus", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        bus,
        &[
            ("initWithFormat:error:", bus_init_with_format as usize),
            ("format", bus_format as usize),
            ("setFormat:error:", bus_set_format as usize),
            ("shouldAllocateBuffer", bus_should_allocate_buffer as usize),
            ("setShouldAllocateBuffer:", bus_set_should_allocate_buffer as usize),
            ("isEnabled", bus_is_enabled as usize),
            ("setEnabled:", bus_set_enabled as usize),
            ("name", bus_name as usize),
            ("setName:", bus_set_name as usize),
            ("index", bus_index as usize),
            ("busType", bus_type as usize),
            ("ownerAudioUnit", bus_owner as usize),
            ("supportedChannelLayoutTags", bus_supported_layout_tags as usize),
            ("supportedChannelCounts", bus_supported_channel_counts as usize),
            ("setSupportedChannelCounts:", bus_set_supported_channel_counts as usize),
            ("maximumChannelCount", bus_max_channel_count as usize),
            ("setMaximumChannelCount:", bus_set_max_channel_count as usize),
            ("contextPresentationLatency", bus_context_presentation_latency as usize),
            (
                "setContextPresentationLatency:",
                bus_set_context_presentation_latency as usize,
            ),
        ],
    );

    let bus_array = define_class("AUAudioUnitBusArray", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        bus_array,
        &[
            ("initWithAudioUnit:busType:busses:", bus_array_init_with_busses as usize),
            ("initWithAudioUnit:busType:", bus_array_init as usize),
            ("count", bus_array_count as usize),
            ("objectAtIndexedSubscript:", bus_array_object_at as usize),
            ("isCountChangeable", bus_array_is_count_changeable as usize),
            ("setBusCount:error:", bus_array_set_count as usize),
            ("replaceBusses:", bus_array_replace_busses as usize),
            (
                "addObserverToAllBusses:forKeyPath:options:context:",
                bus_array_add_observer as usize,
            ),
            (
                "removeObserverFromAllBusses:forKeyPath:context:",
                bus_array_remove_observer as usize,
            ),
            ("ownerAudioUnit", bus_array_owner as usize),
            ("busType", bus_array_type as usize),
            (
                "countByEnumeratingWithState:objects:count:",
                bus_array_fast_enumerate as usize,
            ),
        ],
    );
}

fn register_preset_bridge_and_helpers() {
    let preset = define_class("AUAudioUnitPreset", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        preset,
        &[
            ("number", preset_number as usize),
            ("setNumber:", preset_set_number as usize),
            ("name", preset_name as usize),
            ("setName:", preset_set_name as usize),
        ],
    );

    let bridge = define_class("AUAudioUnitV2Bridge", "AUAudioUnit", OBJECT_INSTANCE_SIZE);
    methods(bridge, &[("audioUnit", bridge_audio_unit as usize)]);

    let binaural = define_class("AUHeadTrackingBinauralRenderer", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        binaural,
        &[
            ("isDisabled", stubs::return_true as usize),
            ("isHeadTracking", stubs::return_false as usize),
            ("deviceUID", stubs::return_nil as usize),
        ],
    );

    let message_channel = define_class("_AUMessageChannel", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        message_channel,
        &[
            ("callAudioUnit:", message_channel_call_unit as usize),
            ("callHostBlock", message_channel_host_block as usize),
            ("setCallHostBlock:", message_channel_set_host_block as usize),
        ],
    );
}

define_property!(
    bus_should_allocate_buffer,
    bus_set_should_allocate_buffer,
    "shouldAllocateBuffer",
    bool,
    true
);
define_property!(bus_is_enabled, bus_set_enabled, "isEnabled", bool, false);
define_property!(bus_name, bus_set_name, "name", copy, 0);
extern "C" fn bus_max_channel_count(this: Id, _: Sel) -> u32 {
    property_get(this, "maximumChannelCount").unwrap_or(u64::from(u32::MAX)) as u32
}

extern "C" fn bus_set_max_channel_count(this: Id, _: Sel, value: u32) {
    property_set(this, "maximumChannelCount", u64::from(value));
}
define_property!(
    bus_context_presentation_latency,
    bus_set_context_presentation_latency,
    "contextPresentationLatency",
    f64,
    0.0
);
define_property!(preset_number, preset_set_number, "number", isize, 0);
define_property!(preset_name, preset_set_name, "name", copy, 0);

fn clear_error(error_out: *mut Id) {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
}

pub(super) fn default_bus(owner: Id, bus_type: isize, index: usize) -> Id {
    let format = formats::make_format(formats::standard(DEFAULT_SAMPLE_RATE, DEFAULT_CHANNELS));
    let bus = runtime::alloc_instance(runtime::class_named("AUAudioUnitBus"));
    property_set_object(bus, "format", format);
    property_set(bus, "ownerAudioUnit", owner as u64);
    property_set(bus, "busType", bus_type as u64);
    property_set(bus, "index", index as u64);
    property_set(bus, "maximumChannelCount", 0);
    bus
}

extern "C" fn bus_init_with_format(this: Id, _: Sel, format: Id, error_out: *mut Id) -> Id {
    clear_error(error_out);
    if format == 0 {
        return 0;
    }
    property_set_object(this, "format", format);
    this
}

extern "C" fn bus_format(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "format").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        formats::make_format(formats::standard(DEFAULT_SAMPLE_RATE, DEFAULT_CHANNELS))
    }
}

extern "C" fn bus_set_format(this: Id, _: Sel, format: Id, error_out: *mut Id) -> bool {
    clear_error(error_out);
    if format == 0 {
        return false;
    }
    property_set_object(this, "format", format);
    true
}

extern "C" fn bus_index(this: Id, _: Sel) -> usize {
    property_get(this, "index").unwrap_or(0) as usize
}

extern "C" fn bus_type(this: Id, _: Sel) -> isize {
    property_get(this, "busType").unwrap_or(BUS_TYPE_OUTPUT as u64) as isize
}

extern "C" fn bus_owner(this: Id, _: Sel) -> Id {
    property_get(this, "ownerAudioUnit").unwrap_or(0) as Id
}

extern "C" fn bus_supported_layout_tags(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn bus_supported_channel_counts(this: Id, _: Sel) -> Id {
    property_get(this, "supportedChannelCounts").unwrap_or(0) as Id
}

extern "C" fn bus_set_supported_channel_counts(this: Id, _: Sel, counts: Id) {
    let stored = if counts != 0 {
        collections::array_from(&collections::array_items(counts))
    } else {
        0
    };
    property_set_object(this, "supportedChannelCounts", stored);
    if stored != 0 {
        counted::release(stored);
    }
}

extern "C" fn bus_array_init(this: Id, selector: Sel, owner: Id, bus_type: isize) -> Id {
    let empty = collections::array_from(&[]);
    let result = bus_array_init_with_busses(this, selector, owner, bus_type, empty);
    counted::release(empty);
    result
}

extern "C" fn bus_array_init_with_busses(this: Id, _: Sel, owner: Id, bus_type: isize, busses: Id) -> Id {
    property_set(this, "ownerAudioUnit", owner as u64);
    property_set(this, "busType", bus_type as u64);
    bus_array_replace_busses(this, 0, busses);
    this
}

extern "C" fn bus_array_count(this: Id, _: Sel) -> usize {
    collections::array_items(property_get(this, "busses").unwrap_or(0) as Id).len()
}

extern "C" fn bus_array_object_at(this: Id, _: Sel, index: usize) -> Id {
    let items = collections::array_items(property_get(this, "busses").unwrap_or(0) as Id);
    if let Some(&bus) = items.get(index) {
        return bus;
    }
    collections::raise_named(
        "NSRangeException",
        format!("index {index} beyond bounds [0 .. {}]", items.len()),
    );
    0
}

extern "C" fn bus_array_is_count_changeable(this: Id, _: Sel) -> bool {
    property_get(this, "countChangeable").unwrap_or(0) != 0
}

extern "C" fn bus_array_set_count(this: Id, _: Sel, count: usize, error_out: *mut Id) -> bool {
    clear_error(error_out);
    if !bus_array_is_count_changeable(this, 0) {
        if !error_out.is_null() {
            let error = runtime::send(
                runtime::class_named("NSError"),
                "errorWithDomain:code:userInfo:",
                &[string::make("NSOSStatusErrorDomain"), PROPERTY_NOT_WRITABLE as usize, 0],
            );
            unsafe { *error_out = error };
        }
        return false;
    }
    let owner = bus_array_owner(this, 0);
    let kind = bus_array_type(this, 0);
    let mut items = collections::array_items(property_get(this, "busses").unwrap_or(0) as Id);
    while items.len() < count {
        let added = default_bus(owner, kind, items.len());
        items.push(added);
        counted::autorelease(added);
    }
    items.truncate(count);
    let stored = collections::array_from(&items);
    property_set_object(this, "busses", stored);
    counted::release(stored);
    true
}

extern "C" fn bus_array_replace_busses(this: Id, _: Sel, busses: Id) {
    let owner = bus_array_owner(this, 0);
    let kind = bus_array_type(this, 0);
    let items = collections::array_items(busses);
    for (index, &bus) in items.iter().enumerate() {
        property_set(bus, "ownerAudioUnit", owner as u64);
        property_set(bus, "busType", kind as u64);
        property_set(bus, "index", index as u64);
    }
    let stored = collections::array_from(&items);
    property_set_object(this, "busses", stored);
    counted::release(stored);
}

extern "C" fn bus_array_add_observer(this: Id, _: Sel, observer: Id, key_path: Id, options: usize, context: usize) {
    for bus in collections::array_items(property_get(this, "busses").unwrap_or(0) as Id) {
        runtime::send(
            bus,
            "addObserver:forKeyPath:options:context:",
            &[observer, key_path, options, context],
        );
    }
}

extern "C" fn bus_array_remove_observer(this: Id, _: Sel, observer: Id, key_path: Id, context: usize) {
    for bus in collections::array_items(property_get(this, "busses").unwrap_or(0) as Id) {
        runtime::send(
            bus,
            "removeObserver:forKeyPath:context:",
            &[observer, key_path, context],
        );
    }
}

extern "C" fn bus_array_owner(this: Id, _: Sel) -> Id {
    property_get(this, "ownerAudioUnit").unwrap_or(0) as Id
}

extern "C" fn bus_array_type(this: Id, _: Sel) -> isize {
    property_get(this, "busType").unwrap_or(BUS_TYPE_OUTPUT as u64) as isize
}

extern "C" fn bus_array_fast_enumerate(
    this: Id,
    _: Sel,
    state: *mut FastEnumerationState,
    buffer: *mut Id,
    length: usize,
) -> usize {
    if state.is_null() || buffer.is_null() || length == 0 {
        return 0;
    }
    let items = collections::array_items(property_get(this, "busses").unwrap_or(0) as Id);
    unsafe {
        let start = (*state).state;
        if start >= items.len() {
            return 0;
        }
        let count = (items.len() - start).min(length);
        for index in 0..count {
            *buffer.add(index) = items[start + index];
        }
        (*state).state = start + count;
        (*state).items_pointer = buffer;
        (*state).mutations_pointer = &mut (*state).extra[0];
        count
    }
}

extern "C" fn bridge_audio_unit(this: Id, _: Sel) -> usize {
    super::older_unit_rendering::older_unit(this)
}

extern "C" fn message_channel_call_unit(_: Id, _: Sel, _message: Id) -> Id {
    collections::dictionary_from(&[])
}

extern "C" fn message_channel_host_block(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "callHostBlock")
}

extern "C" fn message_channel_set_host_block(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "callHostBlock", block);
}
