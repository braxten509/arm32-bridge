//! `AVAudioSession` descriptions, capabilities, contexts, and missing session selectors.
//!
//! Used by `super::register` to implement channel and data-source descriptions, Bluetooth
//! microphone capabilities, interruption/deactivation/resumption contexts, and missing
//! `AVAudioSession` / `AVAudioSessionPortDescription` selectors.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted,
//! done_blocks, object, properties, stubs}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, description/context methods, and
//! `AVAudioSession` extension methods.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
/// `AVAudioSessionPromptStyleNormal`, the four letters `nrml`.
const PROMPT_STYLE_NORMAL: usize = 0x6e72_6d6c;
const CHANNEL_LABEL_LEFT: u32 = 1;
const CHANNEL_LABEL_RIGHT: u32 = 2;

/// Registers `AVAudioSession` descriptions, capabilities, contexts, and extension selectors.
pub(super) fn register() {
    register_session_descriptions_and_contexts();
    register_session_extras();
}

fn register_session_descriptions_and_contexts() {
    let channel = define_class("AVAudioSessionChannelDescription", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        channel,
        &[
            ("channelName", channel_name as usize),
            ("owningPortUID", channel_owning_port_uid as usize),
            ("channelNumber", channel_number as usize),
            ("channelLabel", channel_label as usize),
        ],
    );

    let data_source = define_class("AVAudioSessionDataSourceDescription", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        data_source,
        &[
            ("dataSourceID", data_source_id as usize),
            ("dataSourceName", data_source_name as usize),
            ("location", data_source_location as usize),
            ("orientation", data_source_orientation as usize),
            ("supportedPolarPatterns", data_source_supported_patterns as usize),
            ("selectedPolarPattern", data_source_selected_pattern as usize),
            ("preferredPolarPattern", data_source_preferred_pattern as usize),
            (
                "setPreferredPolarPattern:error:",
                data_source_set_preferred_pattern as usize,
            ),
        ],
    );

    let capability = define_class("AVAudioSessionCapability", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        capability,
        &[
            ("isSupported", capability_is_supported as usize),
            ("isEnabled", capability_is_enabled as usize),
        ],
    );

    let bluetooth_extension = define_class(
        "AVAudioSessionPortExtensionBluetoothMicrophone",
        "NSObject",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        bluetooth_extension,
        &[
            ("highQualityRecording", bluetooth_high_quality as usize),
            ("farFieldCapture", bluetooth_far_field as usize),
        ],
    );

    let interruption_context = define_class("AVAudioSessionInterruptionContext", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(interruption_context, &[("reason", context_reason as usize)]);

    let deactivation_context = define_class("AVAudioSessionDeactivationContext", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        deactivation_context,
        &[
            ("source", context_source as usize),
            ("interruptionContext", context_interruption as usize),
        ],
    );

    let resumption_context = define_class("AVAudioSessionResumptionContext", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        resumption_context,
        &[("recommendation", context_recommendation as usize)],
    );

    let port = runtime::class_named("AVAudioSessionPortDescription");
    if port != 0 {
        methods(
            port,
            &[
                ("channels", port_channels as usize),
                ("dataSources", port_data_sources as usize),
                ("selectedDataSource", stubs::return_nil as usize),
                ("preferredDataSource", port_preferred_data_source as usize),
                ("setPreferredDataSource:error:", port_set_preferred_data_source as usize),
                ("hasHardwareVoiceCallProcessing", stubs::return_false as usize),
                ("isSpatialAudioEnabled", stubs::return_false as usize),
                ("bluetoothMicrophoneExtension", stubs::return_nil as usize),
            ],
        );
    }
}

fn register_session_extras() {
    let session = runtime::class_named("AVAudioSession");
    if session == 0 {
        return;
    }
    methods(
        session,
        &[
            ("availableInputs", empty_array as usize),
            ("preferredInput", session_preferred_input as usize),
            ("setPreferredInput:error:", session_set_preferred_input as usize),
            ("promptStyle", session_prompt_style as usize),
            ("isOutputMuted", session_is_output_muted as usize),
            ("setOutputMuted:error:", session_set_output_muted as usize),
            (
                "activateWithOptions:completionHandler:",
                session_activate_with_completion as usize,
            ),
            (
                "deactivateWithOptions:completionHandler:",
                session_activate_with_completion as usize,
            ),
            ("renderingMode", session_zero_isize as usize),
            ("supportedOutputChannelLayouts", empty_array as usize),
            ("supportsMultichannelContent", session_multichannel as usize),
            (
                "setSupportsMultichannelContent:error:",
                session_set_multichannel as usize,
            ),
            ("isMicrophoneInjectionAvailable", stubs::return_false as usize),
            ("preferredMicrophoneInjectionMode", session_injection_mode as usize),
            (
                "setPreferredMicrophoneInjectionMode:error:",
                session_set_injection_mode as usize,
            ),
            (
                "prefersNoInterruptionsFromSystemAlerts",
                session_no_system_alerts as usize,
            ),
            (
                "setPrefersNoInterruptionsFromSystemAlerts:error:",
                session_set_no_system_alerts as usize,
            ),
            (
                "prefersInterruptionOnRouteDisconnect",
                session_interrupt_disconnect as usize,
            ),
            (
                "setPrefersInterruptionOnRouteDisconnect:error:",
                session_set_interrupt_disconnect as usize,
            ),
            ("isEchoCancelledInputAvailable", stubs::return_false as usize),
            ("isEchoCancelledInputEnabled", stubs::return_false as usize),
            ("prefersEchoCancelledInput", session_echo_cancelled as usize),
            (
                "setPrefersEchoCancelledInput:error:",
                session_set_echo_cancelled as usize,
            ),
            ("inputOrientation", session_zero_isize as usize),
            ("preferredInputOrientation", session_preferred_orientation as usize),
            (
                "setPreferredInputOrientation:error:",
                session_set_preferred_orientation as usize,
            ),
            ("setAggregatedIOPreference:error:", session_accept_usize_error as usize),
            (
                "allowHapticsAndSystemSoundsDuringRecording",
                session_allow_haptics as usize,
            ),
            (
                "setAllowHapticsAndSystemSoundsDuringRecording:error:",
                session_set_allow_haptics as usize,
            ),
        ],
    );
}

fn clear_error(error_out: *mut Id) {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
}

extern "C" fn empty_array(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn session_prompt_style(_: Id, _: Sel) -> usize {
    PROMPT_STYLE_NORMAL
}

extern "C" fn session_zero_isize(_: Id, _: Sel) -> isize {
    0
}

extern "C" fn channel_name(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "channelName").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("Channel")
    }
}

extern "C" fn channel_owning_port_uid(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "owningPortUID").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("Speaker")
    }
}

extern "C" fn channel_number(this: Id, _: Sel) -> usize {
    property_get(this, "channelNumber").unwrap_or(0) as usize
}

extern "C" fn channel_label(this: Id, _: Sel) -> u32 {
    property_get(this, "channelLabel").unwrap_or(0) as u32
}

extern "C" fn port_channels(this: Id, _: Sel) -> Id {
    let uid = runtime::send(this, "UID", &[]);
    let make_channel = |name: &str, number: usize, label: u32| -> Id {
        let channel = runtime::alloc_instance(runtime::class_named("AVAudioSessionChannelDescription"));
        property_set_object(channel, "channelName", string::make(name));
        property_set_object(channel, "owningPortUID", uid);
        property_set(channel, "channelNumber", number as u64);
        property_set(channel, "channelLabel", u64::from(label));
        counted::autorelease(channel)
    };
    let left = make_channel("Speaker 1", 0, CHANNEL_LABEL_LEFT);
    let right = make_channel("Speaker 2", 1, CHANNEL_LABEL_RIGHT);
    collections::array_autoreleased(&[left, right])
}

extern "C" fn port_data_sources(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn port_preferred_data_source(this: Id, _: Sel) -> Id {
    property_get(this, "preferredDataSource").unwrap_or(0) as Id
}

extern "C" fn port_set_preferred_data_source(this: Id, _: Sel, source: Id, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set_object(this, "preferredDataSource", source);
    true
}

extern "C" fn data_source_id(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "dataSourceID").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::number_int(0)
    }
}

extern "C" fn data_source_name(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "dataSourceName").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("Default")
    }
}

extern "C" fn data_source_location(this: Id, _: Sel) -> Id {
    property_get(this, "location").unwrap_or(0) as Id
}

extern "C" fn data_source_orientation(this: Id, _: Sel) -> Id {
    property_get(this, "orientation").unwrap_or(0) as Id
}

extern "C" fn data_source_supported_patterns(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "supportedPolarPatterns").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn data_source_selected_pattern(this: Id, _: Sel) -> Id {
    property_get(this, "selectedPolarPattern").unwrap_or(0) as Id
}

extern "C" fn data_source_preferred_pattern(this: Id, _: Sel) -> Id {
    property_get(this, "preferredPolarPattern").unwrap_or(0) as Id
}

extern "C" fn data_source_set_preferred_pattern(this: Id, _: Sel, pattern: Id, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set_object(this, "preferredPolarPattern", pattern);
    true
}

extern "C" fn capability_is_supported(this: Id, _: Sel) -> bool {
    property_get(this, "isSupported").unwrap_or(0) != 0
}

extern "C" fn capability_is_enabled(this: Id, _: Sel) -> bool {
    property_get(this, "isEnabled").unwrap_or(0) != 0
}

extern "C" fn bluetooth_high_quality(_: Id, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(runtime::class_named(
        "AVAudioSessionCapability",
    )))
}

extern "C" fn bluetooth_far_field(_: Id, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(runtime::class_named(
        "AVAudioSessionCapability",
    )))
}

extern "C" fn context_reason(this: Id, _: Sel) -> usize {
    property_get(this, "reason").unwrap_or(0) as usize
}

extern "C" fn context_source(this: Id, _: Sel) -> usize {
    property_get(this, "source").unwrap_or(0) as usize
}

extern "C" fn context_interruption(this: Id, _: Sel) -> Id {
    property_get(this, "interruptionContext").unwrap_or(0) as Id
}

extern "C" fn context_recommendation(this: Id, _: Sel) -> usize {
    property_get(this, "recommendation").unwrap_or(0) as usize
}

extern "C" fn session_preferred_input(this: Id, _: Sel) -> Id {
    property_get(this, "preferredInput").unwrap_or(0) as Id
}

extern "C" fn session_set_preferred_input(this: Id, _: Sel, input: Id, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set_object(this, "preferredInput", input);
    true
}

extern "C" fn session_is_output_muted(this: Id, _: Sel) -> bool {
    property_get(this, "isOutputMuted").unwrap_or(0) != 0
}

extern "C" fn session_set_output_muted(this: Id, _: Sel, muted: bool, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set(this, "isOutputMuted", u64::from(muted));
    true
}

extern "C" fn session_activate_with_completion(_: Id, _: Sel, _options: usize, completion: usize) {
    done_blocks::tell_words(completion, [1, 0, 0], Vec::new());
}

extern "C" fn session_multichannel(this: Id, _: Sel) -> bool {
    property_get(this, "supportsMultichannelContent").unwrap_or(0) != 0
}

extern "C" fn session_set_multichannel(this: Id, _: Sel, enabled: bool, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set(this, "supportsMultichannelContent", u64::from(enabled));
    true
}

extern "C" fn session_injection_mode(this: Id, _: Sel) -> isize {
    property_get(this, "preferredMicrophoneInjectionMode").unwrap_or(0) as isize
}

extern "C" fn session_set_injection_mode(this: Id, _: Sel, mode: isize, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set(this, "preferredMicrophoneInjectionMode", mode as u64);
    true
}

extern "C" fn session_no_system_alerts(this: Id, _: Sel) -> bool {
    property_get(this, "prefersNoInterruptionsFromSystemAlerts").unwrap_or(0) != 0
}

extern "C" fn session_set_no_system_alerts(this: Id, _: Sel, enabled: bool, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set(this, "prefersNoInterruptionsFromSystemAlerts", u64::from(enabled));
    true
}

extern "C" fn session_interrupt_disconnect(this: Id, _: Sel) -> bool {
    property_get(this, "prefersInterruptionOnRouteDisconnect").unwrap_or(0) != 0
}

extern "C" fn session_set_interrupt_disconnect(this: Id, _: Sel, enabled: bool, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set(this, "prefersInterruptionOnRouteDisconnect", u64::from(enabled));
    true
}

extern "C" fn session_echo_cancelled(this: Id, _: Sel) -> bool {
    property_get(this, "prefersEchoCancelledInput").unwrap_or(0) != 0
}

extern "C" fn session_set_echo_cancelled(this: Id, _: Sel, enabled: bool, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set(this, "prefersEchoCancelledInput", u64::from(enabled));
    true
}

extern "C" fn session_preferred_orientation(this: Id, _: Sel) -> isize {
    property_get(this, "preferredInputOrientation").unwrap_or(0) as isize
}

extern "C" fn session_set_preferred_orientation(this: Id, _: Sel, orientation: isize, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set(this, "preferredInputOrientation", orientation as u64);
    true
}

extern "C" fn session_accept_usize_error(_: Id, _: Sel, _value: usize, error_out: *mut Id) -> bool {
    clear_error(error_out);
    true
}

extern "C" fn session_allow_haptics(this: Id, _: Sel) -> bool {
    property_get(this, "allowHapticsAndSystemSoundsDuringRecording").unwrap_or(0) != 0
}

extern "C" fn session_set_allow_haptics(this: Id, _: Sel, enabled: bool, error_out: *mut Id) -> bool {
    clear_error(error_out);
    property_set(this, "allowHapticsAndSystemSoundsDuringRecording", u64::from(enabled));
    true
}
