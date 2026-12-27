//! `AVMusicEvent`, `AVMIDINoteEvent`, and `AVMIDIChannelEvent` subclasses for `AVAudioSequencer`.
//!
//! Used by `super::{extended_events, midi_file, music_track, register}` to hold the shared
//! `EventPayload` table and register note and channel MIDI event classes.
//!
//! Uses `crate::apple::shared::{counted, object, properties}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `EventPayload`, shared payload table, `register`, payload helpers, and
//! note/channel event Objective-C methods.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;

#[derive(Clone, Debug)]
pub(super) enum EventPayload {
    MidiNote {
        channel: u32,
        key: u32,
        velocity: u32,
        duration: f64,
    },
    ControlChange {
        channel: u32,
        message_type: isize,
        value: u32,
    },
    PolyPressure {
        channel: u32,
        key: u32,
        pressure: u32,
    },
    ProgramChange {
        channel: u32,
        program_number: u32,
    },
    ChannelPressure {
        channel: u32,
        pressure: u32,
    },
    PitchBend {
        channel: u32,
        value: u32,
    },
    Sysex {
        bytes: Vec<u8>,
    },
    Meta {
        meta_type: isize,
        bytes: Vec<u8>,
    },
    User {
        bytes: Vec<u8>,
    },
    ExtendedNote {
        midi_note: f32,
        velocity: f32,
        instrument_id: u32,
        group_id: u32,
        duration: f64,
    },
    Parameter {
        parameter_id: u32,
        scope: u32,
        element: u32,
        value: f32,
    },
    Preset {
        scope: u32,
        element: u32,
        dictionary: Id,
    },
    Tempo {
        tempo: f64,
    },
}

static EVENT_PAYLOADS: Mutex<Option<HashMap<Id, EventPayload>>> = Mutex::new(None);

fn payloads() -> MutexGuard<'static, Option<HashMap<Id, EventPayload>>> {
    EVENT_PAYLOADS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Registers `AVMusicEvent` and all fourteen event subclasses.
pub(super) fn register() {
    let _base = define_class("AVMusicEvent", "NSObject", OBJECT_INSTANCE_SIZE);

    let note = define_class("AVMIDINoteEvent", "AVMusicEvent", OBJECT_INSTANCE_SIZE);
    methods(
        note,
        &[
            ("initWithChannel:key:velocity:duration:", note_init as usize),
            ("channel", note_channel as usize),
            ("setChannel:", note_set_channel as usize),
            ("key", note_key as usize),
            ("setKey:", note_set_key as usize),
            ("velocity", note_velocity as usize),
            ("setVelocity:", note_set_velocity as usize),
            ("duration", note_duration as usize),
            ("setDuration:", note_set_duration as usize),
        ],
    );

    let channel_event = define_class("AVMIDIChannelEvent", "AVMusicEvent", OBJECT_INSTANCE_SIZE);
    methods(
        channel_event,
        &[
            ("channel", channel_event_channel as usize),
            ("setChannel:", channel_event_set_channel as usize),
        ],
    );

    let control = define_class("AVMIDIControlChangeEvent", "AVMIDIChannelEvent", OBJECT_INSTANCE_SIZE);
    methods(
        control,
        &[
            ("initWithChannel:messageType:value:", control_init as usize),
            ("messageType", control_message_type as usize),
            ("value", control_value as usize),
        ],
    );

    let poly = define_class("AVMIDIPolyPressureEvent", "AVMIDIChannelEvent", OBJECT_INSTANCE_SIZE);
    methods(
        poly,
        &[
            ("initWithChannel:key:pressure:", poly_init as usize),
            ("key", poly_key as usize),
            ("setKey:", poly_set_key as usize),
            ("pressure", poly_pressure as usize),
            ("setPressure:", poly_set_pressure as usize),
        ],
    );

    let program = define_class("AVMIDIProgramChangeEvent", "AVMIDIChannelEvent", OBJECT_INSTANCE_SIZE);
    methods(
        program,
        &[
            ("initWithChannel:programNumber:", program_init as usize),
            ("programNumber", program_number as usize),
            ("setProgramNumber:", program_set_number as usize),
        ],
    );

    let pressure = define_class("AVMIDIChannelPressureEvent", "AVMIDIChannelEvent", OBJECT_INSTANCE_SIZE);
    methods(
        pressure,
        &[
            ("initWithChannel:pressure:", channel_pressure_init as usize),
            ("pressure", channel_pressure_value as usize),
            ("setPressure:", channel_pressure_set_value as usize),
        ],
    );

    let bend = define_class("AVMIDIPitchBendEvent", "AVMIDIChannelEvent", OBJECT_INSTANCE_SIZE);
    methods(
        bend,
        &[
            ("initWithChannel:value:", pitch_bend_init as usize),
            ("value", pitch_bend_value as usize),
            ("setValue:", pitch_bend_set_value as usize),
        ],
    );
}

/// Returns a cloned copy of the event payload for `event_object`, if registered.
pub(super) fn payload_of(event_object: Id) -> Option<EventPayload> {
    payloads().as_ref()?.get(&event_object).cloned()
}

/// Allocates a retained `AVMusicEvent` object wrapping `payload`.
pub(super) fn create_event_object(payload: EventPayload) -> Id {
    let class_name = match &payload {
        EventPayload::MidiNote { .. } => "AVMIDINoteEvent",
        EventPayload::ControlChange { .. } => "AVMIDIControlChangeEvent",
        EventPayload::PolyPressure { .. } => "AVMIDIPolyPressureEvent",
        EventPayload::ProgramChange { .. } => "AVMIDIProgramChangeEvent",
        EventPayload::ChannelPressure { .. } => "AVMIDIChannelPressureEvent",
        EventPayload::PitchBend { .. } => "AVMIDIPitchBendEvent",
        EventPayload::Sysex { .. } => "AVMIDISysexEvent",
        EventPayload::Meta { .. } => "AVMIDIMetaEvent",
        EventPayload::User { .. } => "AVMusicUserEvent",
        EventPayload::ExtendedNote { .. } => "AVExtendedNoteOnEvent",
        EventPayload::Parameter { .. } => "AVParameterEvent",
        EventPayload::Preset { .. } => "AVAUPresetEvent",
        EventPayload::Tempo { .. } => "AVExtendedTempoEvent",
    };
    let instance = runtime::alloc_instance(runtime::class_named(class_name));
    if let EventPayload::Preset { dictionary, .. } = &payload {
        property_set_object(instance, "presetDictionary", *dictionary);
    }
    store_payload(instance, payload);
    instance
}

pub(super) fn store_payload(object: Id, payload: EventPayload) {
    payloads().get_or_insert_with(HashMap::new).insert(object, payload);
    if !counted::is_tracked(object) {
        counted::track(object, |gone| {
            payloads().as_mut().and_then(|table| table.remove(&gone));
        });
    }
}

pub(super) fn with_payload_mut<R>(object: Id, action: impl FnOnce(&mut EventPayload) -> R) -> Option<R> {
    payloads().as_mut().and_then(|table| table.get_mut(&object)).map(action)
}

extern "C" fn note_init(this: Id, _: Sel, channel: u32, key: u32, velocity: u32, duration: f64) -> Id {
    store_payload(
        this,
        EventPayload::MidiNote {
            channel,
            key,
            velocity,
            duration,
        },
    );
    this
}

extern "C" fn note_channel(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::MidiNote { channel, .. }) => channel,
        _ => 0,
    }
}

extern "C" fn note_set_channel(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::MidiNote { channel, .. } = payload {
            *channel = value;
        }
    });
}

extern "C" fn note_key(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::MidiNote { key, .. }) => key,
        _ => 0,
    }
}

extern "C" fn note_set_key(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::MidiNote { key, .. } = payload {
            *key = value;
        }
    });
}

extern "C" fn note_velocity(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::MidiNote { velocity, .. }) => velocity,
        _ => 0,
    }
}

extern "C" fn note_set_velocity(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::MidiNote { velocity, .. } = payload {
            *velocity = value;
        }
    });
}

extern "C" fn note_duration(this: Id, _: Sel) -> f64 {
    match payload_of(this) {
        Some(EventPayload::MidiNote { duration, .. }) => duration,
        _ => 0.0,
    }
}

extern "C" fn note_set_duration(this: Id, _: Sel, value: f64) {
    with_payload_mut(this, |payload| {
        if let EventPayload::MidiNote { duration, .. } = payload {
            *duration = value;
        }
    });
}

extern "C" fn channel_event_channel(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(
            EventPayload::ControlChange { channel, .. }
            | EventPayload::PolyPressure { channel, .. }
            | EventPayload::ProgramChange { channel, .. }
            | EventPayload::ChannelPressure { channel, .. }
            | EventPayload::PitchBend { channel, .. },
        ) => channel,
        _ => property_get(this, "channel").unwrap_or(0) as u32,
    }
}

extern "C" fn channel_event_set_channel(this: Id, _: Sel, value: u32) {
    property_set(this, "channel", u64::from(value));
    with_payload_mut(this, |payload| match payload {
        EventPayload::ControlChange { channel, .. }
        | EventPayload::PolyPressure { channel, .. }
        | EventPayload::ProgramChange { channel, .. }
        | EventPayload::ChannelPressure { channel, .. }
        | EventPayload::PitchBend { channel, .. } => *channel = value,
        _ => {}
    });
}

extern "C" fn control_init(this: Id, _: Sel, channel: u32, message_type: isize, value: u32) -> Id {
    store_payload(
        this,
        EventPayload::ControlChange {
            channel,
            message_type,
            value,
        },
    );
    this
}

extern "C" fn control_message_type(this: Id, _: Sel) -> isize {
    match payload_of(this) {
        Some(EventPayload::ControlChange { message_type, .. }) => message_type,
        _ => 0,
    }
}

extern "C" fn control_value(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::ControlChange { value, .. }) => value,
        _ => 0,
    }
}

extern "C" fn poly_init(this: Id, _: Sel, channel: u32, key: u32, pressure: u32) -> Id {
    store_payload(this, EventPayload::PolyPressure { channel, key, pressure });
    this
}

extern "C" fn poly_key(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::PolyPressure { key, .. }) => key,
        _ => 0,
    }
}

extern "C" fn poly_set_key(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::PolyPressure { key, .. } = payload {
            *key = value;
        }
    });
}

extern "C" fn poly_pressure(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::PolyPressure { pressure, .. }) => pressure,
        _ => 0,
    }
}

extern "C" fn poly_set_pressure(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::PolyPressure { pressure, .. } = payload {
            *pressure = value;
        }
    });
}

extern "C" fn program_init(this: Id, _: Sel, channel: u32, program_number: u32) -> Id {
    store_payload(
        this,
        EventPayload::ProgramChange {
            channel,
            program_number,
        },
    );
    this
}

extern "C" fn program_number(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::ProgramChange { program_number, .. }) => program_number,
        _ => 0,
    }
}

extern "C" fn program_set_number(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::ProgramChange { program_number, .. } = payload {
            *program_number = value;
        }
    });
}

extern "C" fn channel_pressure_init(this: Id, _: Sel, channel: u32, pressure: u32) -> Id {
    store_payload(this, EventPayload::ChannelPressure { channel, pressure });
    this
}

extern "C" fn channel_pressure_value(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::ChannelPressure { pressure, .. }) => pressure,
        _ => 0,
    }
}

extern "C" fn channel_pressure_set_value(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::ChannelPressure { pressure, .. } = payload {
            *pressure = value;
        }
    });
}

extern "C" fn pitch_bend_init(this: Id, _: Sel, channel: u32, value: u32) -> Id {
    store_payload(this, EventPayload::PitchBend { channel, value });
    this
}

extern "C" fn pitch_bend_value(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::PitchBend { value, .. }) => value,
        _ => 0x2000,
    }
}

extern "C" fn pitch_bend_set_value(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::PitchBend { value: stored, .. } = payload {
            *stored = value;
        }
    });
}
