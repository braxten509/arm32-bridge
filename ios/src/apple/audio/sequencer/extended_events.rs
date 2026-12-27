//! Extended `AVMusicEvent` subclasses: sysex, meta, user, extended note, parameter, preset, tempo.
//!
//! Used by `super::register` alongside `super::music_events` to register the remaining seven
//! `AVMusicEvent` subclasses.
//!
//! Uses `super::music_events`, `crate::apple::core_data::data`, `crate::apple::shared::{object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `DEFAULT_EXTENDED_INSTRUMENT`, `register`, and Objective-C event methods.

use super::music_events::{payload_of, store_payload, with_payload_mut, EventPayload};
use crate::apple::core_data::data;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
/// `AVExtendedNoteOnEventDefaultInstrument`.
pub const DEFAULT_EXTENDED_INSTRUMENT: u32 = u32::MAX;

/// Registers sysex, meta, user, extended note, parameter, preset, and tempo `AVMusicEvent` subclasses.
pub(super) fn register() {
    let sysex = define_class("AVMIDISysexEvent", "AVMusicEvent", OBJECT_INSTANCE_SIZE);
    methods(
        sysex,
        &[
            ("initWithData:", sysex_init as usize),
            ("sizeInBytes", sysex_size as usize),
        ],
    );

    let meta = define_class("AVMIDIMetaEvent", "AVMusicEvent", OBJECT_INSTANCE_SIZE);
    methods(
        meta,
        &[("initWithType:data:", meta_init as usize), ("type", meta_type as usize)],
    );

    let user = define_class("AVMusicUserEvent", "AVMusicEvent", OBJECT_INSTANCE_SIZE);
    methods(
        user,
        &[
            ("initWithData:", user_init as usize),
            ("sizeInBytes", user_size as usize),
        ],
    );

    let extended_note = define_class("AVExtendedNoteOnEvent", "AVMusicEvent", OBJECT_INSTANCE_SIZE);
    methods(
        extended_note,
        &[
            (
                "initWithMIDINote:velocity:groupID:duration:",
                extended_note_init_default as usize,
            ),
            (
                "initWithMIDINote:velocity:instrumentID:groupID:duration:",
                extended_note_init as usize,
            ),
            ("midiNote", extended_note_midi as usize),
            ("setMidiNote:", extended_note_set_midi as usize),
            ("velocity", extended_note_velocity as usize),
            ("setVelocity:", extended_note_set_velocity as usize),
            ("instrumentID", extended_note_instrument as usize),
            ("setInstrumentID:", extended_note_set_instrument as usize),
            ("groupID", extended_note_group as usize),
            ("setGroupID:", extended_note_set_group as usize),
            ("duration", extended_note_duration as usize),
            ("setDuration:", extended_note_set_duration as usize),
        ],
    );

    let parameter = define_class("AVParameterEvent", "AVMusicEvent", OBJECT_INSTANCE_SIZE);
    methods(
        parameter,
        &[
            ("initWithParameterID:scope:element:value:", parameter_init as usize),
            ("parameterID", parameter_id as usize),
            ("setParameterID:", parameter_set_id as usize),
            ("scope", parameter_scope as usize),
            ("setScope:", parameter_set_scope as usize),
            ("element", parameter_element as usize),
            ("setElement:", parameter_set_element as usize),
            ("value", parameter_value as usize),
            ("setValue:", parameter_set_value as usize),
        ],
    );

    let preset = define_class("AVAUPresetEvent", "AVMusicEvent", OBJECT_INSTANCE_SIZE);
    methods(
        preset,
        &[
            ("initWithScope:element:dictionary:", preset_init as usize),
            ("scope", preset_scope as usize),
            ("setScope:", preset_set_scope as usize),
            ("element", preset_element as usize),
            ("setElement:", preset_set_element as usize),
            ("presetDictionary", preset_dictionary as usize),
        ],
    );

    let tempo = define_class("AVExtendedTempoEvent", "AVMusicEvent", OBJECT_INSTANCE_SIZE);
    methods(
        tempo,
        &[
            ("initWithTempo:", tempo_init as usize),
            ("tempo", tempo_value as usize),
            ("setTempo:", tempo_set_value as usize),
        ],
    );
}

extern "C" fn sysex_init(this: Id, _: Sel, raw_data: Id) -> Id {
    let bytes = data::bytes(raw_data);
    store_payload(this, EventPayload::Sysex { bytes });
    this
}

extern "C" fn sysex_size(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::Sysex { bytes }) => bytes.len() as u32,
        _ => 0,
    }
}

extern "C" fn meta_init(this: Id, _: Sel, meta_type: isize, raw_data: Id) -> Id {
    let bytes = data::bytes(raw_data);
    store_payload(this, EventPayload::Meta { meta_type, bytes });
    this
}

extern "C" fn meta_type(this: Id, _: Sel) -> isize {
    match payload_of(this) {
        Some(EventPayload::Meta { meta_type, .. }) => meta_type,
        _ => 0,
    }
}

extern "C" fn user_init(this: Id, _: Sel, raw_data: Id) -> Id {
    let bytes = data::bytes(raw_data);
    store_payload(this, EventPayload::User { bytes });
    this
}

extern "C" fn user_size(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::User { bytes }) => bytes.len() as u32,
        _ => 0,
    }
}

extern "C" fn extended_note_init_default(
    this: Id,
    selector: Sel,
    midi_note: f32,
    velocity: f32,
    group_id: u32,
    duration: f64,
) -> Id {
    extended_note_init(
        this,
        selector,
        midi_note,
        velocity,
        DEFAULT_EXTENDED_INSTRUMENT,
        group_id,
        duration,
    )
}

extern "C" fn extended_note_init(
    this: Id,
    _: Sel,
    midi_note: f32,
    velocity: f32,
    instrument_id: u32,
    group_id: u32,
    duration: f64,
) -> Id {
    store_payload(
        this,
        EventPayload::ExtendedNote {
            midi_note,
            velocity,
            instrument_id,
            group_id,
            duration,
        },
    );
    this
}

extern "C" fn extended_note_midi(this: Id, _: Sel) -> f32 {
    match payload_of(this) {
        Some(EventPayload::ExtendedNote { midi_note, .. }) => midi_note,
        _ => 0.0,
    }
}

extern "C" fn extended_note_set_midi(this: Id, _: Sel, value: f32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::ExtendedNote { midi_note, .. } = payload {
            *midi_note = value;
        }
    });
}

extern "C" fn extended_note_velocity(this: Id, _: Sel) -> f32 {
    match payload_of(this) {
        Some(EventPayload::ExtendedNote { velocity, .. }) => velocity,
        _ => 0.0,
    }
}

extern "C" fn extended_note_set_velocity(this: Id, _: Sel, value: f32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::ExtendedNote { velocity, .. } = payload {
            *velocity = value;
        }
    });
}

extern "C" fn extended_note_instrument(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::ExtendedNote { instrument_id, .. }) => instrument_id,
        _ => DEFAULT_EXTENDED_INSTRUMENT,
    }
}

extern "C" fn extended_note_set_instrument(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::ExtendedNote { instrument_id, .. } = payload {
            *instrument_id = value;
        }
    });
}

extern "C" fn extended_note_group(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::ExtendedNote { group_id, .. }) => group_id,
        _ => 0,
    }
}

extern "C" fn extended_note_set_group(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::ExtendedNote { group_id, .. } = payload {
            *group_id = value;
        }
    });
}

extern "C" fn extended_note_duration(this: Id, _: Sel) -> f64 {
    match payload_of(this) {
        Some(EventPayload::ExtendedNote { duration, .. }) => duration,
        _ => 0.0,
    }
}

extern "C" fn extended_note_set_duration(this: Id, _: Sel, value: f64) {
    with_payload_mut(this, |payload| {
        if let EventPayload::ExtendedNote { duration, .. } = payload {
            *duration = value;
        }
    });
}

extern "C" fn parameter_init(this: Id, _: Sel, parameter_id: u32, scope: u32, element: u32, value: f32) -> Id {
    store_payload(
        this,
        EventPayload::Parameter {
            parameter_id,
            scope,
            element,
            value,
        },
    );
    this
}

extern "C" fn parameter_id(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::Parameter { parameter_id, .. }) => parameter_id,
        _ => 0,
    }
}

extern "C" fn parameter_set_id(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::Parameter { parameter_id, .. } = payload {
            *parameter_id = value;
        }
    });
}

extern "C" fn parameter_scope(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::Parameter { scope, .. }) => scope,
        _ => 0,
    }
}

extern "C" fn parameter_set_scope(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::Parameter { scope, .. } = payload {
            *scope = value;
        }
    });
}

extern "C" fn parameter_element(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::Parameter { element, .. }) => element,
        _ => 0,
    }
}

extern "C" fn parameter_set_element(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::Parameter { element, .. } = payload {
            *element = value;
        }
    });
}

extern "C" fn parameter_value(this: Id, _: Sel) -> f32 {
    match payload_of(this) {
        Some(EventPayload::Parameter { value, .. }) => value,
        _ => 0.0,
    }
}

extern "C" fn parameter_set_value(this: Id, _: Sel, value: f32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::Parameter { value: stored, .. } = payload {
            *stored = value;
        }
    });
}

extern "C" fn preset_init(this: Id, _: Sel, scope: u32, element: u32, dictionary: Id) -> Id {
    property_set_object(this, "presetDictionary", dictionary);
    store_payload(
        this,
        EventPayload::Preset {
            scope,
            element,
            dictionary,
        },
    );
    this
}

extern "C" fn preset_scope(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::Preset { scope, .. }) => scope,
        _ => 0,
    }
}

extern "C" fn preset_set_scope(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::Preset { scope, .. } = payload {
            *scope = value;
        }
    });
}

extern "C" fn preset_element(this: Id, _: Sel) -> u32 {
    match payload_of(this) {
        Some(EventPayload::Preset { element, .. }) => element,
        _ => 0,
    }
}

extern "C" fn preset_set_element(this: Id, _: Sel, value: u32) {
    with_payload_mut(this, |payload| {
        if let EventPayload::Preset { element, .. } = payload {
            *element = value;
        }
    });
}

extern "C" fn preset_dictionary(this: Id, _: Sel) -> Id {
    property_get(this, "presetDictionary").unwrap_or(0) as Id
}

extern "C" fn tempo_init(this: Id, _: Sel, tempo: f64) -> Id {
    store_payload(this, EventPayload::Tempo { tempo });
    this
}

extern "C" fn tempo_value(this: Id, _: Sel) -> f64 {
    match payload_of(this) {
        Some(EventPayload::Tempo { tempo }) => tempo,
        _ => 120.0,
    }
}

extern "C" fn tempo_set_value(this: Id, _: Sel, value: f64) {
    with_payload_mut(this, |payload| {
        if let EventPayload::Tempo { tempo } = payload {
            *tempo = value;
        }
    });
}
