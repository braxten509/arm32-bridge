//! CoreMIDI MIDI 2.0 UMP endpoints, function blocks, and UMP CI profiles.
//!
//! Used by `super::register` to expose `MIDIUMPEndpoint`, `MIDIUMPMutableEndpoint`,
//! `MIDIUMPEndpointManager`, `MIDIUMPFunctionBlock`, `MIDIUMPMutableFunctionBlock`, and
//! `MIDIUMPCIProfile`, backed by virtual CoreMIDI source and destination endpoints.
//!
//! Uses `super::state`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: manager singleton and endpoint registry, `register`, function block
//! methods, endpoint methods, and UMP profile methods.

use std::sync::{Mutex, OnceLock};

use super::state::{create_virtual_destination, create_virtual_source};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;

static SHARED_UMP_ENDPOINT_MANAGER: OnceLock<Id> = OnceLock::new();
static REGISTERED_UMP_ENDPOINTS: Mutex<Vec<Id>> = Mutex::new(Vec::new());

/// Registers all MIDI 2.0 UMP endpoint, function block, and UMP profile classes.
pub(super) fn register() {
    register_midi_ump();
}

fn register_midi_ump() {
    let function_block = define_class("MIDIUMPFunctionBlock", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        function_block,
        &[
            ("name", prop_string_name as usize),
            ("functionBlockID", block_id as usize),
            ("direction", block_direction as usize),
            ("firstGroup", block_first_group as usize),
            ("totalGroupsSpanned", block_total_groups as usize),
            ("maxSysEx8Streams", block_max_sysex_streams as usize),
            ("MIDI1Info", block_midi_one_info as usize),
            ("UIHint", block_ui_hint as usize),
            ("UMPEndpoint", block_ump_endpoint as usize),
            ("midiCIDevice", block_ci_device as usize),
            ("isEnabled", block_is_enabled as usize),
        ],
    );

    let mutable_block = define_class(
        "MIDIUMPMutableFunctionBlock",
        "MIDIUMPFunctionBlock",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        mutable_block,
        &[
            (
                "initWithName:direction:firstGroup:totalGroupsSpanned:maxSysEx8Streams:MIDI1Info:UIHint:isEnabled:",
                mutable_block_init as usize,
            ),
            ("setEnabled:error:", mutable_block_set_enabled as usize),
            ("setName:error:", mutable_block_set_name as usize),
            (
                "reconfigureWithFirstGroup:direction:MIDI1Info:UIHint:error:",
                mutable_block_reconfigure as usize,
            ),
        ],
    );

    let endpoint = define_class("MIDIUMPEndpoint", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        endpoint,
        &[
            ("name", prop_string_name as usize),
            ("MIDIProtocol", endpoint_protocol as usize),
            ("supportedMIDIProtocols", endpoint_supported_protocols as usize),
            ("MIDIDestination", endpoint_destination as usize),
            ("MIDISource", endpoint_source as usize),
            ("deviceInfo", endpoint_device_info as usize),
            ("productInstanceID", endpoint_product_instance_id as usize),
            ("hasStaticFunctionBlocks", endpoint_has_static_blocks as usize),
            ("hasJRTSReceiveCapability", return_false as usize),
            ("hasJRTSTransmitCapability", return_false as usize),
            ("endpointType", endpoint_type as usize),
            ("functionBlocks", endpoint_function_blocks as usize),
        ],
    );

    let mutable_endpoint = define_class("MIDIUMPMutableEndpoint", "MIDIUMPEndpoint", OBJECT_INSTANCE_SIZE);
    methods(
        mutable_endpoint,
        &[
            (
                "initWithName:deviceInfo:productInstanceID:MIDIProtocol:destinationCallback:",
                mutable_endpoint_init as usize,
            ),
            ("mutableFunctionBlocks", mutable_endpoint_blocks as usize),
            ("setMutableFunctionBlocks:", mutable_endpoint_set_blocks as usize),
            ("isEnabled", mutable_endpoint_enabled as usize),
            ("setName:error:", mutable_endpoint_set_name as usize),
            (
                "registerFunctionBlocks:markAsStatic:error:",
                mutable_endpoint_register_blocks as usize,
            ),
            ("setEnabled:error:", mutable_endpoint_set_enabled as usize),
        ],
    );

    let endpoint_manager = define_class("MIDIUMPEndpointManager", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        endpoint_manager,
        &[("sharedInstance", shared_ump_endpoint_manager as usize)],
    );
    methods(endpoint_manager, &[("UMPEndpoints", ump_endpoints_list as usize)]);

    let ump_profile = define_class("MIDIUMPCIProfile", "MIDICIProfile", OBJECT_INSTANCE_SIZE);
    methods(
        ump_profile,
        &[
            ("profileType", ci_device_zero_u8 as usize),
            ("groupOffset", ump_profile_group_offset as usize),
            ("firstChannel", ump_profile_first_channel as usize),
            ("enabledChannelCount", ump_profile_enabled_channels as usize),
            ("totalChannelCount", ump_profile_total_channels as usize),
            ("isEnabled", ump_profile_is_enabled as usize),
            (
                "setProfileState:enabledChannelCount:error:",
                ump_profile_set_state as usize,
            ),
        ],
    );
}

fn clear_error(error_out: *mut Id) {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
}

extern "C" fn return_false(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn ci_device_zero_u8(_: Id, _: Sel) -> u8 {
    0
}

extern "C" fn prop_string_name(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "name").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("")
    }
}

extern "C" fn block_id(this: Id, _: Sel) -> u8 {
    property_get(this, "functionBlockID").unwrap_or(0) as u8
}

extern "C" fn block_direction(this: Id, _: Sel) -> i32 {
    property_get(this, "direction").unwrap_or(0) as i32
}

extern "C" fn block_first_group(this: Id, _: Sel) -> u8 {
    property_get(this, "firstGroup").unwrap_or(0) as u8
}

extern "C" fn block_total_groups(this: Id, _: Sel) -> u8 {
    property_get(this, "totalGroupsSpanned").unwrap_or(1) as u8
}

extern "C" fn block_max_sysex_streams(this: Id, _: Sel) -> u8 {
    property_get(this, "maxSysEx8Streams").unwrap_or(0) as u8
}

extern "C" fn block_midi_one_info(this: Id, _: Sel) -> i32 {
    property_get(this, "MIDI1Info").unwrap_or(0) as i32
}

extern "C" fn block_ui_hint(this: Id, _: Sel) -> i32 {
    property_get(this, "UIHint").unwrap_or(0) as i32
}

extern "C" fn block_ump_endpoint(this: Id, _: Sel) -> Id {
    property_get(this, "UMPEndpoint").unwrap_or(0) as Id
}

extern "C" fn block_ci_device(this: Id, _: Sel) -> Id {
    property_get(this, "midiCIDevice").unwrap_or(0) as Id
}

extern "C" fn block_is_enabled(this: Id, _: Sel) -> bool {
    property_get(this, "isEnabled").unwrap_or(0) != 0
}

#[allow(clippy::too_many_arguments)]
extern "C" fn mutable_block_init(
    this: Id,
    _: Sel,
    name: Id,
    direction: i32,
    first_group: u8,
    total_groups: u8,
    max_sysex_streams: u8,
    midi_one_info: i32,
    ui_hint: i32,
    is_enabled: bool,
) -> Id {
    property_set_object(this, "name", name);
    property_set(this, "direction", direction as u64);
    property_set(this, "firstGroup", u64::from(first_group));
    property_set(this, "totalGroupsSpanned", u64::from(total_groups));
    property_set(this, "maxSysEx8Streams", u64::from(max_sysex_streams));
    property_set(this, "MIDI1Info", midi_one_info as u64);
    property_set(this, "UIHint", ui_hint as u64);
    property_set(this, "isEnabled", u64::from(is_enabled));
    this
}

extern "C" fn mutable_block_set_enabled(this: Id, _: Sel, enabled: bool, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set(this, "isEnabled", u64::from(enabled));
    true
}

extern "C" fn mutable_block_set_name(this: Id, _: Sel, name: Id, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set_object(this, "name", name);
    true
}

extern "C" fn mutable_block_reconfigure(
    this: Id,
    _: Sel,
    first_group: u8,
    direction: i32,
    midi_one_info: i32,
    ui_hint: i32,
    error_out: *mut Id,
) -> bool {
    clear_error(error_out);
    property_set(this, "firstGroup", u64::from(first_group));
    property_set(this, "direction", direction as u64);
    property_set(this, "MIDI1Info", midi_one_info as u64);
    property_set(this, "UIHint", ui_hint as u64);
    true
}

extern "C" fn endpoint_protocol(this: Id, _: Sel) -> i32 {
    property_get(this, "MIDIProtocol").unwrap_or(1) as i32
}

extern "C" fn endpoint_supported_protocols(this: Id, _: Sel) -> u8 {
    property_get(this, "supportedMIDIProtocols").unwrap_or(1) as u8
}

extern "C" fn endpoint_destination(this: Id, _: Sel) -> u32 {
    property_get(this, "MIDIDestination").unwrap_or(0) as u32
}

extern "C" fn endpoint_source(this: Id, _: Sel) -> u32 {
    property_get(this, "MIDISource").unwrap_or(0) as u32
}

extern "C" fn endpoint_device_info(this: Id, _: Sel) -> Id {
    property_get(this, "deviceInfo").unwrap_or(0) as Id
}

extern "C" fn endpoint_product_instance_id(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "productInstanceID").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("")
    }
}

extern "C" fn endpoint_has_static_blocks(this: Id, _: Sel) -> bool {
    property_get(this, "hasStaticFunctionBlocks").unwrap_or(0) != 0
}

extern "C" fn endpoint_type(this: Id, _: Sel) -> u8 {
    property_get(this, "endpointType").unwrap_or(0) as u8
}

extern "C" fn endpoint_function_blocks(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "functionBlocks").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn mutable_endpoint_init(
    this: Id,
    _: Sel,
    name: Id,
    device_info: Id,
    product_instance_id: Id,
    protocol: i32,
    destination_callback: usize,
) -> Id {
    let label = string::get(name);
    let source = create_virtual_source(&label, protocol);
    let destination = create_virtual_destination(&label, protocol, destination_callback);
    property_set_object(this, "name", name);
    property_set_object(this, "deviceInfo", device_info);
    property_set_object(this, "productInstanceID", product_instance_id);
    property_set(this, "MIDIProtocol", protocol as u64);
    property_set(this, "MIDISource", u64::from(source));
    property_set(this, "MIDIDestination", u64::from(destination));
    counted::keep(this);
    REGISTERED_UMP_ENDPOINTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(this);
    this
}

extern "C" fn mutable_endpoint_blocks(this: Id, _: Sel) -> Id {
    endpoint_function_blocks(this, 0)
}

extern "C" fn mutable_endpoint_set_blocks(this: Id, _: Sel, blocks: Id) {
    let items = collections::array_items(blocks);
    for (index, &block) in items.iter().enumerate() {
        property_set(block, "UMPEndpoint", this as u64);
        property_set(block, "functionBlockID", index as u64);
    }
    let stored = collections::array_from(&items);
    property_set_object(this, "functionBlocks", stored);
    counted::release(stored);
}

extern "C" fn mutable_endpoint_enabled(this: Id, _: Sel) -> bool {
    property_get(this, "isEnabled").unwrap_or(0) != 0
}

extern "C" fn mutable_endpoint_set_name(this: Id, _: Sel, name: Id, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set_object(this, "name", name);
    true
}

extern "C" fn mutable_endpoint_register_blocks(
    this: Id,
    _: Sel,
    blocks: Id,
    mark_as_static: bool,
    error_out: *mut Id,
) -> bool {
    clear_error(error_out);
    property_set(this, "hasStaticFunctionBlocks", u64::from(mark_as_static));
    mutable_endpoint_set_blocks(this, 0, blocks);
    true
}

extern "C" fn mutable_endpoint_set_enabled(this: Id, _: Sel, enabled: bool, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set(this, "isEnabled", u64::from(enabled));
    true
}

extern "C" fn shared_ump_endpoint_manager(_: Class, _: Sel) -> Id {
    *SHARED_UMP_ENDPOINT_MANAGER.get_or_init(|| runtime::alloc_instance(runtime::class_named("MIDIUMPEndpointManager")))
}

extern "C" fn ump_endpoints_list(_: Id, _: Sel) -> Id {
    let items = REGISTERED_UMP_ENDPOINTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    collections::array_autoreleased(&items)
}

extern "C" fn ump_profile_group_offset(this: Id, _: Sel) -> u8 {
    property_get(this, "groupOffset").unwrap_or(0) as u8
}

extern "C" fn ump_profile_first_channel(this: Id, _: Sel) -> u8 {
    property_get(this, "firstChannel").unwrap_or(0) as u8
}

extern "C" fn ump_profile_enabled_channels(this: Id, _: Sel) -> u16 {
    property_get(this, "enabledChannelCount").unwrap_or(0) as u16
}

extern "C" fn ump_profile_total_channels(this: Id, _: Sel) -> u16 {
    property_get(this, "totalChannelCount").unwrap_or(1) as u16
}

extern "C" fn ump_profile_is_enabled(this: Id, _: Sel) -> bool {
    property_get(this, "isEnabled").unwrap_or(0) != 0
}

extern "C" fn ump_profile_set_state(
    this: Id,
    _: Sel,
    enabled: bool,
    enabled_channel_count: u16,
    error_out: *mut Id,
) -> bool {
    clear_error(error_out);
    property_set(this, "isEnabled", u64::from(enabled));
    property_set(this, "enabledChannelCount", u64::from(enabled_channel_count));
    true
}
