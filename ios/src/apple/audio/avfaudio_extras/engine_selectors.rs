//! Remaining modern selectors on existing AVFAudio engine, node, format, and session classes.
//!
//! Used by `super::register` to fill modern error-returning, MIDI connection, voice-processing,
//! and realtime-safe selectors on existing AVFAudio engine and session classes.
//!
//! Uses `crate::apple::core_data::data`, `crate::apple::media::core_media`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `VoiceDuckingConfig` struct, `register`, engine/node/player/format/session
//! selector implementations.

use crate::apple::core_data::data;
use crate::apple::media::core_media;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::{counted, handler_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};

#[repr(C)]
#[derive(Clone, Copy)]
struct VoiceDuckingConfig {
    enable_advanced_ducking: u8,
    ducking_level: isize,
}

/// Installs missing modern selectors on existing AVFAudio engine and session classes.
pub(super) fn register() {
    register_engine_selectors();
    register_node_and_player_selectors();
    register_format_and_session_selectors();
}

fn register_engine_selectors() {
    let engine = runtime::class_named("AVAudioEngine");
    if engine == 0 {
        return;
    }
    methods(
        engine,
        &[
            ("connect:to:format:error:", engine_connect_error as usize),
            (
                "connect:to:fromBus:toBus:format:error:",
                engine_connect_buses_error as usize,
            ),
            (
                "connect:toConnectionPoints:fromBus:format:error:",
                engine_connect_points_error as usize,
            ),
            ("connectMIDI:to:format:block:", engine_connect_midi as usize),
            ("connectMIDI:to:format:eventListBlock:", engine_connect_midi as usize),
            ("connectMIDI:to:format:eventListProvider:", engine_connect_midi as usize),
            ("connectMIDI:toNodes:format:block:", engine_connect_midi as usize),
            (
                "connectMIDI:toNodes:format:eventListBlock:",
                engine_connect_midi as usize,
            ),
            (
                "connectMIDI:toNodes:format:eventListProvider:",
                engine_connect_midi as usize,
            ),
            ("disconnectMIDI:from:", engine_disconnect_midi_pair as usize),
            ("disconnectMIDI:fromNodes:", engine_disconnect_midi_pair as usize),
            ("disconnectMIDIInput:", engine_disconnect_midi_single as usize),
            ("disconnectMIDIOutput:", engine_disconnect_midi_single as usize),
        ],
    );
}

fn register_node_and_player_selectors() {
    let node = runtime::class_named("AVAudioNode");
    if node != 0 {
        methods(
            node,
            &[(
                "installTapOnBus:bufferSize:format:error:block:",
                node_install_tap_error as usize,
            )],
        );
    }

    let environment = runtime::class_named("AVAudioEnvironmentNode");
    if environment != 0 {
        methods(
            environment,
            &[
                ("isListenerHeadTrackingEnabled", env_head_tracking as usize),
                ("setListenerHeadTrackingEnabled:", env_set_head_tracking as usize),
            ],
        );
    }

    let input_node = runtime::class_named("AVAudioInputNode");
    if input_node != 0 {
        methods(
            input_node,
            &[
                ("isVoiceProcessingBypassed", input_vp_bypassed as usize),
                ("setVoiceProcessingBypassed:", input_set_vp_bypassed as usize),
                ("isVoiceProcessingAGCEnabled", input_vp_agc as usize),
                ("setVoiceProcessingAGCEnabled:", input_set_vp_agc as usize),
                ("isVoiceProcessingInputMuted", input_vp_muted as usize),
                ("setVoiceProcessingInputMuted:", input_set_vp_muted as usize),
                (
                    "voiceProcessingOtherAudioDuckingConfiguration",
                    input_ducking_config as usize,
                ),
                (
                    "setVoiceProcessingOtherAudioDuckingConfiguration:",
                    input_set_ducking_config as usize,
                ),
                (
                    "setManualRenderingInputPCMFormat:inputBlock:",
                    input_set_manual_block as usize,
                ),
                (
                    "setRealtimeSafeManualRenderingInputPCMFormat:inputBlock:",
                    input_set_manual_block as usize,
                ),
                (
                    "setMutedSpeechActivityEventListener:",
                    input_set_muted_speech_listener as usize,
                ),
            ],
        );
    }

    let player_node = runtime::class_named("AVAudioPlayerNode");
    if player_node != 0 {
        methods(
            player_node,
            &[
                ("playAndReturnError:", player_play_error as usize),
                ("playAtTime:error:", player_play_at_error as usize),
            ],
        );
    }

    let source_node = runtime::class_named("AVAudioSourceNode");
    if source_node != 0 {
        methods(
            source_node,
            &[
                ("initWithRealtimeSafeRenderBlock:", source_init_realtime as usize),
                (
                    "initWithFormat:realtimeSafeRenderBlock:",
                    source_init_format_realtime as usize,
                ),
            ],
        );
    }

    let sink_node = runtime::class_named("AVAudioSinkNode");
    if sink_node != 0 {
        methods(
            sink_node,
            &[("initWithRealtimeSafeReceiverBlock:", sink_init_realtime as usize)],
        );
    }
}

fn register_format_and_session_selectors() {
    let format = runtime::class_named("AVAudioFormat");
    if format != 0 {
        methods(
            format,
            &[
                (
                    "initWithCMAudioFormatDescription:",
                    format_init_from_cm_description as usize,
                ),
                ("initWithFormatDescription:", format_init_from_cm_description as usize),
            ],
        );
    }

    let session = runtime::class_named("AVAudioSession");
    if session != 0 {
        methods(
            session,
            &[
                (
                    "preferredInputNumberOfChannels",
                    session_preferred_input_channels as usize,
                ),
                (
                    "preferredOutputNumberOfChannels",
                    session_preferred_output_channels as usize,
                ),
            ],
        );
    }
}

fn clear_error(error_out: *mut Id) {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
}

extern "C" fn engine_connect_error(
    this: Id,
    _: Sel,
    node_one: Id,
    node_two: Id,
    format: Id,
    error_out: *mut Id,
) -> bool {
    clear_error(error_out);
    runtime::send(this, "connect:to:format:", &[node_one, node_two, format]);
    true
}

extern "C" fn engine_connect_buses_error(
    this: Id,
    _: Sel,
    node_one: Id,
    node_two: Id,
    bus_one: usize,
    bus_two: usize,
    format: Id,
    error_out: *mut Id,
) -> bool {
    clear_error(error_out);
    runtime::send(
        this,
        "connect:to:fromBus:toBus:format:",
        &[node_one, node_two, bus_one, bus_two, format],
    );
    true
}

extern "C" fn engine_connect_points_error(
    this: Id,
    _: Sel,
    source_node: Id,
    points: Id,
    source_bus: usize,
    format: Id,
    error_out: *mut Id,
) -> bool {
    clear_error(error_out);
    runtime::send(
        this,
        "connect:toConnectionPoints:fromBus:format:",
        &[source_node, points, source_bus, format],
    );
    true
}

extern "C" fn engine_connect_midi(this: Id, _: Sel, _source: Id, _destination: Id, _format: Id, block: usize) {
    if block != 0 {
        handler_blocks::set(this, "midiConnectionBlock", block);
    }
}

extern "C" fn engine_disconnect_midi_pair(_: Id, _: Sel, _source: Id, _destination: Id) {}

extern "C" fn engine_disconnect_midi_single(_: Id, _: Sel, _node: Id) {}

extern "C" fn node_install_tap_error(
    this: Id,
    _: Sel,
    bus: usize,
    buffer_size: u32,
    format: Id,
    error_out: *mut Id,
    block: usize,
) -> bool {
    clear_error(error_out);
    runtime::send(
        this,
        "installTapOnBus:bufferSize:format:block:",
        &[bus, buffer_size as usize, format, block],
    );
    true
}

extern "C" fn env_head_tracking(this: Id, _: Sel) -> bool {
    property_get(this, "listenerHeadTrackingEnabled").unwrap_or(0) != 0
}

extern "C" fn env_set_head_tracking(this: Id, _: Sel, enabled: bool) {
    property_set(this, "listenerHeadTrackingEnabled", u64::from(enabled));
}

extern "C" fn input_vp_bypassed(this: Id, _: Sel) -> bool {
    property_get(this, "voiceProcessingBypassed").unwrap_or(0) != 0
}

extern "C" fn input_set_vp_bypassed(this: Id, _: Sel, bypassed: bool) {
    property_set(this, "voiceProcessingBypassed", u64::from(bypassed));
}

extern "C" fn input_vp_agc(this: Id, _: Sel) -> bool {
    property_get(this, "voiceProcessingAGCEnabled").unwrap_or(1) != 0
}

extern "C" fn input_set_vp_agc(this: Id, _: Sel, enabled: bool) {
    property_set(this, "voiceProcessingAGCEnabled", u64::from(enabled));
}

extern "C" fn input_vp_muted(this: Id, _: Sel) -> bool {
    property_get(this, "voiceProcessingInputMuted").unwrap_or(0) != 0
}

extern "C" fn input_set_vp_muted(this: Id, _: Sel, muted: bool) {
    property_set(this, "voiceProcessingInputMuted", u64::from(muted));
}

extern "C" fn input_ducking_config(this: Id, _: Sel) -> VoiceDuckingConfig {
    VoiceDuckingConfig {
        enable_advanced_ducking: property_get(this, "duckingAdvanced").unwrap_or(0) as u8,
        ducking_level: property_get(this, "duckingLevel").unwrap_or(0) as isize,
    }
}

extern "C" fn input_set_ducking_config(this: Id, _: Sel, config: VoiceDuckingConfig) {
    property_set(this, "duckingAdvanced", u64::from(config.enable_advanced_ducking));
    property_set(this, "duckingLevel", config.ducking_level as u64);
}

extern "C" fn input_set_manual_block(this: Id, _: Sel, _format: Id, block: usize) -> bool {
    handler_blocks::set(this, "manualRenderingInputBlock", block);
    true
}

extern "C" fn input_set_muted_speech_listener(this: Id, _: Sel, block: usize) -> bool {
    handler_blocks::set(this, "mutedSpeechActivityEventListener", block);
    true
}

extern "C" fn player_play_error(this: Id, _: Sel, error_out: *mut Id) -> bool {
    clear_error(error_out);
    runtime::send(this, "play", &[]);
    true
}

extern "C" fn player_play_at_error(this: Id, _: Sel, when: Id, error_out: *mut Id) -> bool {
    clear_error(error_out);
    runtime::send(this, "playAtTime:", &[when]);
    true
}

extern "C" fn source_init_realtime(this: Id, _: Sel, block: usize) -> Id {
    runtime::send(this, "initWithRenderBlock:", &[block])
}

extern "C" fn source_init_format_realtime(this: Id, _: Sel, format: Id, block: usize) -> Id {
    runtime::send(this, "initWithFormat:renderBlock:", &[format, block])
}

extern "C" fn sink_init_realtime(this: Id, _: Sel, block: usize) -> Id {
    runtime::send(this, "initWithReceiverBlock:", &[block])
}

extern "C" fn format_init_from_cm_description(this: Id, _: Sel, description: Id) -> Id {
    let Some(sound) = core_media::sound_description(description) else {
        return 0;
    };
    let layout = channel_layout_from(&sound.layout);
    let made = runtime::send(
        this,
        "initWithStreamDescription:channelLayout:",
        &[std::ptr::from_ref(&sound.format) as usize, layout],
    ) as Id;
    counted::release(layout);
    if made != 0 && !sound.cookie.is_empty() {
        let cookie = data::make(&sound.cookie);
        runtime::send(made, "setMagicCookie:", &[cookie]);
        counted::release(cookie);
    }
    made
}

/// A new `AVAudioChannelLayout` for the bytes of an `AudioChannelLayout`, or 0 for none.
fn channel_layout_from(bytes: &[u8]) -> Id {
    // A tag, a bitmap and a count, then 20 bytes for each described channel.
    const HEAD_BYTES: usize = 12;
    const DESCRIPTION_BYTES: usize = 20;
    let word = |index: usize| {
        let place = bytes.get(index * 4..index * 4 + 4)?;
        Some(u32::from_le_bytes(place.try_into().ok()?))
    };
    let (Some(tag), Some(count)) = (word(0), word(2)) else {
        return 0;
    };
    let described = if tag == 0 { count as usize } else { 0 };
    if described.saturating_mul(DESCRIPTION_BYTES).saturating_add(HEAD_BYTES) > bytes.len() {
        return 0;
    }
    let mut words: Vec<u32> = (0..bytes.len() / 4).filter_map(word).collect();
    words.resize(words.len().max((HEAD_BYTES + DESCRIPTION_BYTES) / 4), 0);
    let layout = runtime::alloc_instance(runtime::class_named("AVAudioChannelLayout"));
    runtime::send(layout, "initWithLayout:", &[words.as_ptr() as usize]) as Id
}

extern "C" fn session_preferred_input_channels(this: Id, _: Sel) -> isize {
    property_get(this, "preferredInputNumberOfChannels").unwrap_or(0) as isize
}

extern "C" fn session_preferred_output_channels(this: Id, _: Sel) -> isize {
    property_get(this, "preferredOutputNumberOfChannels").unwrap_or(2) as isize
}
