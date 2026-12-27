//! CoreMIDI Capability Inquiry (MIDI-CI) and `MIDI2DeviceInfo` classes.
//!
//! Used by `super::register` to expose `MIDI2DeviceInfo`, `MIDICIDeviceInfo`, `MIDICIProfile`,
//! `MIDICIProfileState`, `MIDICIDiscoveredNode`, `MIDICIDiscoveryManager`, `MIDICISession`,
//! `MIDICIResponder`, `MIDICIDevice`, and `MIDICIDeviceManager`.
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::shared::{counted,
//! done_blocks, handler_blocks, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: manager singletons, `register`, device info and profile methods, and
//! discovery/session/responder/device methods.

use std::sync::OnceLock;

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;

static SHARED_CI_DISCOVERY: OnceLock<Id> = OnceLock::new();
static SHARED_CI_DEVICE_MANAGER: OnceLock<Id> = OnceLock::new();

/// Registers `MIDI2DeviceInfo` and all MIDI-CI classes.
pub(super) fn register() {
    register_midi_ci();
}

fn register_midi_ci() {
    let device_info_two = define_class("MIDI2DeviceInfo", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        device_info_two,
        &[
            (
                "initWithManufacturerID:family:modelNumber:revisionLevel:",
                device_info_two_init as usize,
            ),
            ("manufacturerID", device_info_two_manufacturer as usize),
            ("family", device_info_two_family as usize),
            ("modelNumber", device_info_two_model as usize),
            ("revisionLevel", device_info_two_revision as usize),
        ],
    );

    let ci_device_info = define_class("MIDICIDeviceInfo", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        ci_device_info,
        &[
            (
                "initWithDestination:manufacturer:family:model:revision:",
                ci_device_info_init as usize,
            ),
            ("manufacturerID", ci_device_info_manufacturer as usize),
            ("family", ci_device_info_family as usize),
            ("modelNumber", ci_device_info_model as usize),
            ("revisionLevel", ci_device_info_revision as usize),
            ("midiDestination", ci_device_info_destination as usize),
        ],
    );

    let ci_profile = define_class("MIDICIProfile", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        ci_profile,
        &[
            ("initWithData:", ci_profile_init_data as usize),
            ("initWithData:name:", ci_profile_init_data_name as usize),
            ("name", ci_profile_name as usize),
            ("profileID", ci_profile_id as usize),
        ],
    );

    let ci_profile_state = define_class("MIDICIProfileState", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        ci_profile_state,
        &[
            (
                "initWithChannel:enabledProfiles:disabledProfiles:",
                ci_profile_state_init_channel as usize,
            ),
            (
                "initWithEnabledProfiles:disabledProfiles:",
                ci_profile_state_init as usize,
            ),
            ("midiChannel", ci_profile_state_channel as usize),
            ("enabledProfiles", ci_profile_state_enabled as usize),
            ("disabledProfiles", ci_profile_state_disabled as usize),
        ],
    );

    let ci_node = define_class("MIDICIDiscoveredNode", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        ci_node,
        &[
            ("destination", ci_node_destination as usize),
            ("deviceInfo", ci_node_device_info as usize),
            ("supportsProfiles", ci_node_supports_profiles as usize),
            ("supportsProperties", ci_node_supports_properties as usize),
            ("maximumSysExSize", ci_node_max_sysex as usize),
        ],
    );

    let ci_discovery = define_class("MIDICIDiscoveryManager", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(ci_discovery, &[("sharedInstance", shared_ci_discovery as usize)]);
    methods(ci_discovery, &[("discoverWithHandler:", ci_discover as usize)]);

    let ci_session = define_class("MIDICISession", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        ci_session,
        &[
            (
                "initWithDiscoveredNode:dataReadyHandler:disconnectHandler:",
                ci_session_init as usize,
            ),
            ("midiDestination", ci_session_destination as usize),
            ("supportsProfileCapability", ci_session_supports_profiles as usize),
            ("supportsPropertyCapability", ci_session_supports_properties as usize),
            ("deviceInfo", ci_session_device_info as usize),
            ("maxSysExSize", ci_session_max_sysex as usize),
            ("maxPropertyRequests", ci_session_max_property_requests as usize),
            ("profileStateForChannel:", ci_session_profile_state as usize),
            ("enableProfile:onChannel:error:", ci_session_enable_profile as usize),
            ("disableProfile:onChannel:error:", ci_session_disable_profile as usize),
            ("sendProfile:onChannel:profileData:", ci_session_send_profile as usize),
            ("profileChangedCallback", ci_session_profile_callback as usize),
            ("setProfileChangedCallback:", ci_session_set_profile_callback as usize),
            ("profileSpecificDataHandler", ci_session_profile_data_handler as usize),
            (
                "setProfileSpecificDataHandler:",
                ci_session_set_profile_data_handler as usize,
            ),
        ],
    );

    let ci_responder = define_class("MIDICIResponder", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        ci_responder,
        &[
            (
                "initWithDeviceInfo:profileDelegate:profileStates:supportProperties:",
                ci_responder_init as usize,
            ),
            ("initiators", ci_responder_initiators as usize),
            ("profileDelegate", ci_responder_delegate as usize),
            ("deviceInfo", ci_responder_device_info as usize),
            (
                "notifyProfile:onChannel:isEnabled:",
                ci_responder_notify_profile as usize,
            ),
            ("sendProfile:onChannel:profileData:", ci_responder_send_profile as usize),
            ("start", ci_responder_start as usize),
            ("stop", ci_responder_stop as usize),
        ],
    );

    let ci_device = define_class("MIDICIDevice", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        ci_device,
        &[
            ("deviceInfo", ci_device_info_getter as usize),
            ("MUID", ci_device_muid as usize),
            ("supportsProtocolNegotiation", return_false as usize),
            ("supportsProfileConfiguration", return_false as usize),
            ("supportsPropertyExchange", return_false as usize),
            ("supportsProcessInquiry", return_false as usize),
            ("maxSysExSize", ci_device_zero_usize as usize),
            ("maxPropertyExchangeRequests", ci_device_zero_usize as usize),
            ("deviceType", ci_device_zero_u8 as usize),
            ("profiles", empty_array as usize),
        ],
    );

    let ci_device_manager = define_class("MIDICIDeviceManager", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        ci_device_manager,
        &[("sharedInstance", shared_ci_device_manager as usize)],
    );
    methods(ci_device_manager, &[("discoveredCIDevices", empty_array as usize)]);
}

fn clear_error(error_out: *mut Id) {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
}

extern "C" fn return_false(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn empty_array(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn prop_string_name(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "name").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("")
    }
}

extern "C" fn shared_ci_device_manager(_: Class, _: Sel) -> Id {
    *SHARED_CI_DEVICE_MANAGER.get_or_init(|| runtime::alloc_instance(runtime::class_named("MIDICIDeviceManager")))
}

extern "C" fn device_info_two_init(this: Id, _: Sel, manufacturer: u32, family: u16, model: u16, revision: u32) -> Id {
    property_set(this, "manufacturerID", u64::from(manufacturer));
    property_set(this, "family", u64::from(family));
    property_set(this, "modelNumber", u64::from(model));
    property_set(this, "revisionLevel", u64::from(revision));
    this
}

extern "C" fn device_info_two_manufacturer(this: Id, _: Sel) -> u32 {
    property_get(this, "manufacturerID").unwrap_or(0) as u32
}

extern "C" fn device_info_two_family(this: Id, _: Sel) -> u16 {
    property_get(this, "family").unwrap_or(0) as u16
}

extern "C" fn device_info_two_model(this: Id, _: Sel) -> u16 {
    property_get(this, "modelNumber").unwrap_or(0) as u16
}

extern "C" fn device_info_two_revision(this: Id, _: Sel) -> u32 {
    property_get(this, "revisionLevel").unwrap_or(0) as u32
}

extern "C" fn ci_device_info_init(
    this: Id,
    _: Sel,
    destination: u32,
    manufacturer: Id,
    family: Id,
    model: Id,
    revision: Id,
) -> Id {
    property_set(this, "midiDestination", u64::from(destination));
    property_set_object(this, "manufacturerID", manufacturer);
    property_set_object(this, "family", family);
    property_set_object(this, "modelNumber", model);
    property_set_object(this, "revisionLevel", revision);
    this
}

extern "C" fn ci_device_info_manufacturer(this: Id, _: Sel) -> Id {
    property_get(this, "manufacturerID").unwrap_or(0) as Id
}

extern "C" fn ci_device_info_family(this: Id, _: Sel) -> Id {
    property_get(this, "family").unwrap_or(0) as Id
}

extern "C" fn ci_device_info_model(this: Id, _: Sel) -> Id {
    property_get(this, "modelNumber").unwrap_or(0) as Id
}

extern "C" fn ci_device_info_revision(this: Id, _: Sel) -> Id {
    property_get(this, "revisionLevel").unwrap_or(0) as Id
}

extern "C" fn ci_device_info_destination(this: Id, _: Sel) -> u32 {
    property_get(this, "midiDestination").unwrap_or(0) as u32
}

extern "C" fn ci_profile_init_data(this: Id, selector: Sel, raw_data: Id) -> Id {
    ci_profile_init_data_name(this, selector, raw_data, string::make(""))
}

extern "C" fn ci_profile_init_data_name(this: Id, _: Sel, raw_data: Id, name: Id) -> Id {
    property_set_object(this, "profileID", raw_data);
    property_set_object(this, "name", name);
    this
}

extern "C" fn ci_profile_name(this: Id, _: Sel) -> Id {
    prop_string_name(this, 0)
}

extern "C" fn ci_profile_id(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "profileID").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        counted::autorelease(data::make(&[0; 5]))
    }
}

extern "C" fn ci_profile_state_init(this: Id, selector: Sel, enabled: Id, disabled: Id) -> Id {
    ci_profile_state_init_channel(this, selector, 0x7F, enabled, disabled)
}

extern "C" fn ci_profile_state_init_channel(this: Id, _: Sel, channel: u8, enabled: Id, disabled: Id) -> Id {
    property_set(this, "midiChannel", u64::from(channel));
    let enabled_copy = collections::array_from(&collections::array_items(enabled));
    property_set_object(this, "enabledProfiles", enabled_copy);
    counted::release(enabled_copy);
    let disabled_copy = collections::array_from(&collections::array_items(disabled));
    property_set_object(this, "disabledProfiles", disabled_copy);
    counted::release(disabled_copy);
    this
}

extern "C" fn ci_profile_state_channel(this: Id, _: Sel) -> u8 {
    property_get(this, "midiChannel").unwrap_or(0x7F) as u8
}

extern "C" fn ci_profile_state_enabled(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "enabledProfiles").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn ci_profile_state_disabled(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "disabledProfiles").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn ci_node_destination(this: Id, _: Sel) -> u32 {
    property_get(this, "destination").unwrap_or(0) as u32
}

extern "C" fn ci_node_device_info(this: Id, _: Sel) -> Id {
    property_get(this, "deviceInfo").unwrap_or(0) as Id
}

extern "C" fn ci_node_supports_profiles(this: Id, _: Sel) -> bool {
    property_get(this, "supportsProfiles").unwrap_or(0) != 0
}

extern "C" fn ci_node_supports_properties(this: Id, _: Sel) -> bool {
    property_get(this, "supportsProperties").unwrap_or(0) != 0
}

extern "C" fn ci_node_max_sysex(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "maximumSysExSize").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::number_int(512)
    }
}

extern "C" fn shared_ci_discovery(_: Class, _: Sel) -> Id {
    *SHARED_CI_DISCOVERY.get_or_init(|| runtime::alloc_instance(runtime::class_named("MIDICIDiscoveryManager")))
}

extern "C" fn ci_discover(_: Id, _: Sel, handler: usize) {
    let empty = collections::array_from(&[]);
    done_blocks::tell_words(handler, [empty, 0, 0], vec![empty]);
}

extern "C" fn ci_session_init(this: Id, _: Sel, discovered_node: Id, data_ready: usize, disconnect: usize) -> Id {
    if discovered_node != 0 {
        let dest = runtime::send(discovered_node, "destination", &[]);
        let info = runtime::send(discovered_node, "deviceInfo", &[]);
        property_set(this, "midiDestination", dest as u64);
        property_set_object(this, "deviceInfo", info);
    }
    handler_blocks::set(this, "disconnectHandler", disconnect);
    done_blocks::tell(data_ready, &[]);
    this
}

extern "C" fn ci_session_destination(this: Id, _: Sel) -> u32 {
    property_get(this, "midiDestination").unwrap_or(0) as u32
}

extern "C" fn ci_session_supports_profiles(this: Id, _: Sel) -> bool {
    property_get(this, "supportsProfiles").unwrap_or(1) != 0
}

extern "C" fn ci_session_supports_properties(this: Id, _: Sel) -> bool {
    property_get(this, "supportsProperties").unwrap_or(0) != 0
}

extern "C" fn ci_session_device_info(this: Id, _: Sel) -> Id {
    property_get(this, "deviceInfo").unwrap_or(0) as Id
}

extern "C" fn ci_session_max_sysex(_: Id, _: Sel) -> Id {
    collections::number_int(512)
}

extern "C" fn ci_session_max_property_requests(_: Id, _: Sel) -> Id {
    collections::number_int(1)
}

extern "C" fn ci_session_profile_state(_: Id, _: Sel, channel: u8) -> Id {
    let empty = collections::array_from(&[]);
    let state = runtime::send(
        runtime::alloc_instance(runtime::class_named("MIDICIProfileState")),
        "initWithChannel:enabledProfiles:disabledProfiles:",
        &[usize::from(channel), empty, empty],
    );
    counted::release(empty);
    counted::autorelease(state)
}

extern "C" fn ci_session_enable_profile(_: Id, _: Sel, _profile: Id, _channel: u8, error_out: *mut Id) -> bool {
    clear_error(error_out);
    true
}

extern "C" fn ci_session_disable_profile(_: Id, _: Sel, _profile: Id, _channel: u8, error_out: *mut Id) -> bool {
    clear_error(error_out);
    true
}

extern "C" fn ci_session_send_profile(_: Id, _: Sel, _profile: Id, _channel: u8, _data: Id) -> bool {
    true
}

extern "C" fn ci_session_profile_callback(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "profileChangedCallback")
}

extern "C" fn ci_session_set_profile_callback(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "profileChangedCallback", block);
}

extern "C" fn ci_session_profile_data_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "profileSpecificDataHandler")
}

extern "C" fn ci_session_set_profile_data_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "profileSpecificDataHandler", block);
}

extern "C" fn ci_responder_init(
    this: Id,
    _: Sel,
    device_info: Id,
    delegate: Id,
    profile_states: Id,
    support_properties: bool,
) -> Id {
    property_set_object(this, "deviceInfo", device_info);
    property_set(this, "profileDelegate", delegate as u64);
    let copied = collections::array_from(&collections::array_items(profile_states));
    property_set_object(this, "profileStates", copied);
    counted::release(copied);
    property_set(this, "supportProperties", u64::from(support_properties));
    this
}

extern "C" fn ci_responder_initiators(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn ci_responder_delegate(this: Id, _: Sel) -> Id {
    property_get(this, "profileDelegate").unwrap_or(0) as Id
}

extern "C" fn ci_responder_device_info(this: Id, _: Sel) -> Id {
    property_get(this, "deviceInfo").unwrap_or(0) as Id
}

extern "C" fn ci_responder_notify_profile(_: Id, _: Sel, _profile: Id, _channel: u8, _enabled: bool) -> bool {
    true
}

extern "C" fn ci_responder_send_profile(_: Id, _: Sel, _profile: Id, _channel: u8, _data: Id) -> bool {
    true
}

extern "C" fn ci_responder_start(this: Id, _: Sel) -> bool {
    property_set(this, "started", 1);
    true
}

extern "C" fn ci_responder_stop(this: Id, _: Sel) {
    property_set(this, "started", 0);
}

extern "C" fn ci_device_info_getter(this: Id, _: Sel) -> Id {
    property_get(this, "deviceInfo").unwrap_or(0) as Id
}

extern "C" fn ci_device_muid(this: Id, _: Sel) -> u32 {
    property_get(this, "MUID").unwrap_or(0) as u32
}

extern "C" fn ci_device_zero_usize(_: Id, _: Sel) -> usize {
    0
}

extern "C" fn ci_device_zero_u8(_: Id, _: Sel) -> u8 {
    0
}
