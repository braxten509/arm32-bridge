//! CoreHaptics pattern model: events, event/dynamic parameters, parameter curves, and patterns.
//!
//! Used by `super::{register, engine, pattern_format, players, timeline}` to represent haptic
//! timelines constructed from Objective-C objects, AHAP dictionaries, or `.ahap` files.
//!
//! Uses `super::pattern_format`, `super`'s error helpers and constants,
//! `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: property keys, pattern specification structs, global pattern table,
//! `register`, internal extraction/storage helpers, and Objective-C method implementations.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::{
    clear_error, pattern_format, write_error, ERROR_INVALID_PATTERN_DICTIONARY, EVENT_AUDIO_CUSTOM, INSTANCE_SIZE,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{Id, Sel};

const KEY_PARAMETER_ID: &str = "chParameterId";
const KEY_VALUE: &str = "chValue";
const KEY_RELATIVE_TIME: &str = "chRelativeTime";
const KEY_CONTROL_POINTS: &str = "chControlPoints";
const KEY_EVENT_TYPE: &str = "chEventType";
const KEY_EVENT_PARAMETERS: &str = "chEventParameters";
const KEY_DURATION: &str = "chDuration";
const KEY_AUDIO_RESOURCE_ID: &str = "chAudioResourceId";

#[derive(Clone, Debug)]
pub(super) struct EventParameterSpec {
    pub parameter_id: String,
    pub value: f32,
}

#[derive(Clone, Debug)]
pub(super) struct DynamicParameterSpec {
    pub parameter_id: String,
    pub value: f32,
    pub relative_time: f64,
}

#[derive(Clone, Debug)]
pub(super) struct CurvePointSpec {
    pub relative_time: f64,
    pub value: f32,
}

#[derive(Clone, Debug)]
pub(super) struct ParameterCurveSpec {
    pub parameter_id: String,
    pub relative_time: f64,
    pub control_points: Vec<CurvePointSpec>,
}

#[derive(Clone, Debug)]
pub(super) struct EventSpec {
    pub event_type: String,
    pub relative_time: f64,
    pub duration: f64,
    pub audio_resource_id: Option<usize>,
    pub parameters: Vec<EventParameterSpec>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct PatternSpec {
    pub events: Vec<EventSpec>,
    pub dynamic_parameters: Vec<DynamicParameterSpec>,
    pub parameter_curves: Vec<ParameterCurveSpec>,
    pub duration: f64,
}

static PATTERNS: Mutex<Option<HashMap<Id, Arc<PatternSpec>>>> = Mutex::new(None);

/// Registers all CoreHaptics parameter, curve, event, and pattern classes.
pub(super) fn register() {
    let event_parameter = define_class("CHHapticEventParameter", "NSObject", INSTANCE_SIZE);
    methods(
        event_parameter,
        &[
            ("initWithParameterID:value:", event_parameter_init as usize),
            ("parameterID", read_parameter_id as usize),
            ("value", read_f32_value as usize),
            ("setValue:", set_f32_value as usize),
        ],
    );

    let dynamic_parameter = define_class("CHHapticDynamicParameter", "NSObject", INSTANCE_SIZE);
    methods(
        dynamic_parameter,
        &[
            (
                "initWithParameterID:value:relativeTime:",
                dynamic_parameter_init as usize,
            ),
            ("parameterID", read_parameter_id as usize),
            ("value", read_f32_value as usize),
            ("setValue:", set_f32_value as usize),
            ("relativeTime", read_relative_time as usize),
            ("setRelativeTime:", set_relative_time as usize),
        ],
    );

    let control_point = define_class("CHHapticParameterCurveControlPoint", "NSObject", INSTANCE_SIZE);
    methods(
        control_point,
        &[
            ("initWithRelativeTime:value:", control_point_init as usize),
            ("relativeTime", read_relative_time as usize),
            ("setRelativeTime:", set_relative_time as usize),
            ("value", read_f32_value as usize),
            ("setValue:", set_f32_value as usize),
        ],
    );

    let parameter_curve = define_class("CHHapticParameterCurve", "NSObject", INSTANCE_SIZE);
    methods(
        parameter_curve,
        &[
            (
                "initWithParameterID:controlPoints:relativeTime:",
                parameter_curve_init as usize,
            ),
            ("parameterID", read_parameter_id as usize),
            ("relativeTime", read_relative_time as usize),
            ("setRelativeTime:", set_relative_time as usize),
            ("controlPoints", curve_control_points as usize),
        ],
    );

    let event = define_class("CHHapticEvent", "NSObject", INSTANCE_SIZE);
    methods(
        event,
        &[
            (
                "initWithEventType:parameters:relativeTime:",
                event_init_transient as usize,
            ),
            (
                "initWithEventType:parameters:relativeTime:duration:",
                event_init_continuous as usize,
            ),
            (
                "initWithAudioResourceID:parameters:relativeTime:",
                event_init_audio as usize,
            ),
            (
                "initWithAudioResourceID:parameters:relativeTime:duration:",
                event_init_audio_duration as usize,
            ),
            ("type", event_type_getter as usize),
            ("eventParameters", event_parameters_getter as usize),
            ("relativeTime", read_relative_time as usize),
            ("setRelativeTime:", set_relative_time as usize),
            ("duration", read_duration as usize),
            ("setDuration:", set_duration as usize),
        ],
    );

    let pattern = define_class("CHHapticPattern", "NSObject", INSTANCE_SIZE);
    methods(
        pattern,
        &[
            (
                "initWithEvents:parameters:error:",
                pattern_init_events_parameters as usize,
            ),
            (
                "initWithEvents:parameterCurves:error:",
                pattern_init_events_curves as usize,
            ),
            ("initWithDictionary:error:", pattern_init_dictionary as usize),
            ("initWithContentsOfURL:error:", pattern_init_url as usize),
            ("exportDictionaryAndReturnError:", pattern_export_dictionary as usize),
            ("duration", pattern_duration as usize),
        ],
    );
}

/// Returns the parsed `PatternSpec` for a `CHHapticPattern` object, if valid.
pub(super) fn pattern_spec(pattern: Id) -> Option<Arc<PatternSpec>> {
    if pattern == 0 {
        return None;
    }
    PATTERNS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&pattern).cloned())
}

/// Stores `spec` under `pattern` after computing its total playback duration.
pub(super) fn store_pattern(pattern: Id, mut spec: PatternSpec) {
    spec.duration = compute_duration(&spec.events, &spec.dynamic_parameters, &spec.parameter_curves);
    PATTERNS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(pattern, Arc::new(spec));
}

/// Extracts `DynamicParameterSpec` entries from an `NSArray<CHHapticDynamicParameter *>`.
pub(super) fn extract_dynamic_parameters(array: Id) -> Vec<DynamicParameterSpec> {
    if array == 0 || !collections::is_array(array) {
        return Vec::new();
    }
    collections::array_items(array)
        .into_iter()
        .filter(|&item| item != 0)
        .map(|item| DynamicParameterSpec {
            parameter_id: read_string_property(item, KEY_PARAMETER_ID),
            value: read_f32_property(item, KEY_VALUE),
            relative_time: read_f64_property(item, KEY_RELATIVE_TIME),
        })
        .collect()
}

/// Extracts a `ParameterCurveSpec` from a `CHHapticParameterCurve` object.
pub(super) fn extract_parameter_curve(curve: Id) -> Option<ParameterCurveSpec> {
    if curve == 0 {
        return None;
    }
    let points_array = property_get(curve, KEY_CONTROL_POINTS).unwrap_or(0) as Id;
    let control_points = if points_array != 0 && collections::is_array(points_array) {
        collections::array_items(points_array)
            .into_iter()
            .filter(|&point| point != 0)
            .map(|point| CurvePointSpec {
                relative_time: read_f64_property(point, KEY_RELATIVE_TIME),
                value: read_f32_property(point, KEY_VALUE),
            })
            .collect()
    } else {
        Vec::new()
    };
    Some(ParameterCurveSpec {
        parameter_id: read_string_property(curve, KEY_PARAMETER_ID),
        relative_time: read_f64_property(curve, KEY_RELATIVE_TIME),
        control_points,
    })
}

/// Initializes a `CHHapticPattern` instance from an AHAP `NSDictionary`.
pub(super) extern "C" fn pattern_init_dictionary(this: Id, _: Sel, dictionary: Id, out_error: *mut Id) -> Id {
    match pattern_format::parse_ahap_dictionary(dictionary) {
        Ok(spec) => {
            clear_error(out_error);
            store_pattern(this, spec);
            this
        }
        Err(reason) => {
            write_error(out_error, ERROR_INVALID_PATTERN_DICTIONARY, &reason);
            0
        }
    }
}

/// Initializes a `CHHapticPattern` instance from an AHAP file `NSURL`.
pub(super) extern "C" fn pattern_init_url(this: Id, _: Sel, url: Id, out_error: *mut Id) -> Id {
    let Some(spec) = pattern_format::spec_from_url(url, out_error) else {
        return 0;
    };
    store_pattern(this, spec);
    this
}

fn read_string_property(object: Id, key: &'static str) -> String {
    let value = property_get(object, key).unwrap_or(0) as Id;
    if value == 0 {
        String::new()
    } else {
        string::get(value)
    }
}

fn read_f32_property(object: Id, key: &'static str) -> f32 {
    property_get(object, key).map_or(0.0, f64::from_bits) as f32
}

fn read_f64_property(object: Id, key: &'static str) -> f64 {
    property_get(object, key).map_or(0.0, f64::from_bits)
}

fn extract_events(array: Id) -> Vec<EventSpec> {
    if array == 0 || !collections::is_array(array) {
        return Vec::new();
    }
    collections::array_items(array)
        .into_iter()
        .filter(|&item| item != 0)
        .map(|item| {
            let parameter_array = property_get(item, KEY_EVENT_PARAMETERS).unwrap_or(0) as Id;
            let parameters = if parameter_array != 0 && collections::is_array(parameter_array) {
                collections::array_items(parameter_array)
                    .into_iter()
                    .filter(|&entry| entry != 0)
                    .map(|entry| EventParameterSpec {
                        parameter_id: read_string_property(entry, KEY_PARAMETER_ID),
                        value: read_f32_property(entry, KEY_VALUE),
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let resource = property_get(item, KEY_AUDIO_RESOURCE_ID).map(|value| value as usize);
            EventSpec {
                event_type: read_string_property(item, KEY_EVENT_TYPE),
                relative_time: read_f64_property(item, KEY_RELATIVE_TIME),
                duration: read_f64_property(item, KEY_DURATION),
                audio_resource_id: resource.filter(|&identifier| identifier != 0),
                parameters,
            }
        })
        .collect()
}

fn compute_duration(
    events: &[EventSpec],
    dynamic_parameters: &[DynamicParameterSpec],
    parameter_curves: &[ParameterCurveSpec],
) -> f64 {
    let mut maximum = 0.0f64;
    for event in events {
        maximum = maximum.max((event.relative_time + event.duration.max(0.0)).max(0.0));
    }
    for parameter in dynamic_parameters {
        maximum = maximum.max(parameter.relative_time.max(0.0));
    }
    for curve in parameter_curves {
        let mut curve_end = curve.relative_time.max(0.0);
        for point in &curve.control_points {
            curve_end = curve_end.max((curve.relative_time + point.relative_time.max(0.0)).max(0.0));
        }
        maximum = maximum.max(curve_end);
    }
    maximum
}

extern "C" fn event_parameter_init(this: Id, _: Sel, parameter_id: Id, value: f32) -> Id {
    property_set_object(this, KEY_PARAMETER_ID, parameter_id);
    property_set(this, KEY_VALUE, f64::from(value).to_bits());
    this
}

extern "C" fn dynamic_parameter_init(this: Id, _: Sel, parameter_id: Id, value: f32, relative_time: f64) -> Id {
    property_set_object(this, KEY_PARAMETER_ID, parameter_id);
    property_set(this, KEY_VALUE, f64::from(value).to_bits());
    property_set(this, KEY_RELATIVE_TIME, relative_time.to_bits());
    this
}

extern "C" fn control_point_init(this: Id, _: Sel, relative_time: f64, value: f32) -> Id {
    property_set(this, KEY_RELATIVE_TIME, relative_time.to_bits());
    property_set(this, KEY_VALUE, f64::from(value).to_bits());
    this
}

extern "C" fn parameter_curve_init(this: Id, _: Sel, parameter_id: Id, control_points: Id, relative_time: f64) -> Id {
    property_set_object(this, KEY_PARAMETER_ID, parameter_id);
    let points_copy = if control_points == 0 {
        collections::array_from(&[])
    } else {
        collections::array_from(&collections::array_items(control_points))
    };
    property_set_new(this, KEY_CONTROL_POINTS, points_copy);
    property_set(this, KEY_RELATIVE_TIME, relative_time.to_bits());
    this
}

extern "C" fn event_init_transient(this: Id, _: Sel, event_type: Id, parameters: Id, relative_time: f64) -> Id {
    event_init_continuous(this, 0, event_type, parameters, relative_time, 0.0)
}

extern "C" fn event_init_continuous(
    this: Id,
    _: Sel,
    event_type: Id,
    parameters: Id,
    relative_time: f64,
    duration: f64,
) -> Id {
    property_set_object(this, KEY_EVENT_TYPE, event_type);
    let list = if parameters == 0 {
        collections::array_from(&[])
    } else {
        collections::array_from(&collections::array_items(parameters))
    };
    property_set_new(this, KEY_EVENT_PARAMETERS, list);
    property_set(this, KEY_RELATIVE_TIME, relative_time.to_bits());
    property_set(this, KEY_DURATION, duration.max(0.0).to_bits());
    this
}

extern "C" fn event_init_audio(this: Id, _: Sel, resource_id: usize, parameters: Id, relative_time: f64) -> Id {
    event_init_audio_duration(this, 0, resource_id, parameters, relative_time, 0.0)
}

extern "C" fn event_init_audio_duration(
    this: Id,
    _: Sel,
    resource_id: usize,
    parameters: Id,
    relative_time: f64,
    duration: f64,
) -> Id {
    property_set(this, KEY_AUDIO_RESOURCE_ID, resource_id as u64);
    event_init_continuous(
        this,
        0,
        string::make(EVENT_AUDIO_CUSTOM),
        parameters,
        relative_time,
        duration,
    )
}

extern "C" fn read_parameter_id(this: Id, _: Sel) -> Id {
    property_get(this, KEY_PARAMETER_ID).unwrap_or(0) as Id
}

extern "C" fn read_f32_value(this: Id, _: Sel) -> f32 {
    read_f32_property(this, KEY_VALUE)
}

extern "C" fn read_relative_time(this: Id, _: Sel) -> f64 {
    read_f64_property(this, KEY_RELATIVE_TIME)
}

extern "C" fn read_duration(this: Id, _: Sel) -> f64 {
    read_f64_property(this, KEY_DURATION)
}

extern "C" fn set_f32_value(this: Id, _: Sel, value: f32) {
    property_set(this, KEY_VALUE, f64::from(value).to_bits());
}

extern "C" fn set_relative_time(this: Id, _: Sel, relative_time: f64) {
    property_set(this, KEY_RELATIVE_TIME, relative_time.to_bits());
}

extern "C" fn set_duration(this: Id, _: Sel, duration: f64) {
    property_set(this, KEY_DURATION, duration.max(0.0).to_bits());
}

extern "C" fn curve_control_points(this: Id, _: Sel) -> Id {
    let stored = property_get(this, KEY_CONTROL_POINTS).unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_from(&[])
    }
}

extern "C" fn event_type_getter(this: Id, _: Sel) -> Id {
    property_get(this, KEY_EVENT_TYPE).unwrap_or(0) as Id
}

extern "C" fn event_parameters_getter(this: Id, _: Sel) -> Id {
    let stored = property_get(this, KEY_EVENT_PARAMETERS).unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_from(&[])
    }
}

extern "C" fn pattern_init_events_parameters(this: Id, _: Sel, events: Id, parameters: Id, out_error: *mut Id) -> Id {
    clear_error(out_error);
    let spec = PatternSpec {
        events: extract_events(events),
        dynamic_parameters: extract_dynamic_parameters(parameters),
        parameter_curves: Vec::new(),
        duration: 0.0,
    };
    store_pattern(this, spec);
    this
}

extern "C" fn pattern_init_events_curves(this: Id, _: Sel, events: Id, curves: Id, out_error: *mut Id) -> Id {
    clear_error(out_error);
    let parameter_curves = if curves != 0 && collections::is_array(curves) {
        collections::array_items(curves)
            .into_iter()
            .filter_map(extract_parameter_curve)
            .collect()
    } else {
        Vec::new()
    };
    let spec = PatternSpec {
        events: extract_events(events),
        dynamic_parameters: Vec::new(),
        parameter_curves,
        duration: 0.0,
    };
    store_pattern(this, spec);
    this
}

extern "C" fn pattern_export_dictionary(this: Id, _: Sel, out_error: *mut Id) -> Id {
    let Some(spec) = pattern_spec(this) else {
        write_error(
            out_error,
            ERROR_INVALID_PATTERN_DICTIONARY,
            "Pattern has not been initialized.",
        );
        return 0;
    };
    clear_error(out_error);
    pattern_format::export_ahap_dictionary(&spec)
}

extern "C" fn pattern_duration(this: Id, _: Sel) -> f64 {
    pattern_spec(this).map_or(0.0, |spec| spec.duration)
}
