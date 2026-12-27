//! AHAP dictionary parsing, AHAP dictionary exporting, and `.ahap` file/JSON pattern readers.
//!
//! Used by `super::{pattern, engine}` for `initWithDictionary:error:`,
//! `initWithContentsOfURL:error:`, `exportDictionaryAndReturnError:`, `playPatternFromURL:error:`,
//! and `playPatternFromData:error:`.
//!
//! Uses `super::{engine, pattern}`, `super`'s error helpers,
//! `crate::apple::core_data::{collections, data, string}`, `crate::apple::services::paths`,
//! `crate::apple::shared::counted`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: AHAP version constant, URL/data readers, AHAP dictionary parser,
//! AHAP dictionary exporter, and private lookup/number helpers.

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::Mutex;

use super::pattern::{
    CurvePointSpec, DynamicParameterSpec, EventParameterSpec, EventSpec, ParameterCurveSpec, PatternSpec,
};
use super::{
    clear_error, engine, write_error, ERROR_FILE_NOT_FOUND, ERROR_INVALID_PATTERN_DATA,
    ERROR_INVALID_PATTERN_DICTIONARY,
};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::paths;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

const AHAP_VERSION: f64 = 1.0;

/// Reads a pattern from AHAP JSON in `NSData`, writing an error when it cannot.
pub(super) fn spec_from_data(bytes_object: Id, out_error: *mut Id) -> Option<PatternSpec> {
    if bytes_object == 0 {
        write_error(out_error, ERROR_INVALID_PATTERN_DATA, "Pattern data cannot be nil.");
        return None;
    }
    let dictionary = decode_json_dictionary(bytes_object, out_error)?;
    match parse_ahap_dictionary(dictionary) {
        Ok(spec) => {
            clear_error(out_error);
            Some(spec)
        }
        Err(reason) => {
            write_error(out_error, ERROR_INVALID_PATTERN_DICTIONARY, &reason);
            None
        }
    }
}

/// Reads a pattern from the AHAP file at `url`, writing an error when it cannot.
pub(super) fn spec_from_url(url: Id, out_error: *mut Id) -> Option<PatternSpec> {
    let missing = |message: &str| {
        write_error(out_error, ERROR_FILE_NOT_FOUND, message);
        None
    };
    if url == 0 {
        return missing("AHAP URL cannot be nil.");
    }
    let path_object = runtime::send(url, "path", &[]);
    if path_object == 0 {
        return missing("AHAP URL has no file path.");
    }
    let Ok(null_terminated_path) = CString::new(string::get(path_object)) else {
        return missing("AHAP URL path contains a NUL byte.");
    };
    let host_null_path = unsafe { paths::host_path_bytes(null_terminated_path.as_ptr()) };
    let Ok(host_path) = host_null_path.to_str() else {
        return missing("AHAP file path is not valid UTF-8.");
    };
    let Ok(bytes) = std::fs::read(host_path) else {
        return missing(&format!("Could not read haptic pattern file at {host_path}."));
    };
    let file_data = data::make(&bytes);
    let spec = spec_from_data(file_data, out_error);
    counted::release(file_data);
    spec
}

/// Parses an AHAP `NSDictionary` (`Version`, `Pattern` entries) into a `PatternSpec`.
pub(super) fn parse_ahap_dictionary(dictionary: Id) -> Result<PatternSpec, String> {
    if dictionary == 0 || !collections::is_dictionary(dictionary) {
        return Err("AHAP root must be a dictionary.".into());
    }
    let pattern_array = dictionary_lookup(dictionary, "Pattern");
    if pattern_array == 0 || !collections::is_array(pattern_array) {
        return Err("AHAP dictionary is missing a Pattern array.".into());
    }
    let mut spec = PatternSpec::default();
    for entry in collections::array_items(pattern_array) {
        if entry == 0 || !collections::is_dictionary(entry) {
            continue;
        }
        let event_dict = dictionary_lookup(entry, "Event");
        if event_dict != 0 && collections::is_dictionary(event_dict) {
            spec.events.push(parse_event_entry(event_dict)?);
            continue;
        }
        let parameter_dict = dictionary_lookup(entry, "Parameter");
        if parameter_dict != 0 && collections::is_dictionary(parameter_dict) {
            if let Some(dynamic_parameter) = parse_dynamic_entry(parameter_dict) {
                spec.dynamic_parameters.push(dynamic_parameter);
            }
            continue;
        }
        let curve_dict = dictionary_lookup(entry, "ParameterCurve");
        if curve_dict != 0 && collections::is_dictionary(curve_dict) {
            if let Some(curve) = parse_curve_entry(curve_dict) {
                spec.parameter_curves.push(curve);
            }
        }
    }
    Ok(spec)
}

/// A dictionary inside the pattern's, which holds it from then on.
fn inner(pairs: &[(Id, Id)]) -> Id {
    crate::apple::shared::counted::autorelease(collections::dictionary_from(pairs))
}

/// Serializes `spec` into an Apple AHAP `NSDictionary`.
pub(super) fn export_ahap_dictionary(spec: &PatternSpec) -> Id {
    let mut entries = Vec::new();
    for event in &spec.events {
        let mut event_pairs = vec![
            (string::hand_out("EventType"), string::hand_out(&event.event_type)),
            (string::hand_out("Time"), collections::number_float(event.relative_time)),
        ];
        if event.duration > 0.0 {
            event_pairs.push((
                string::hand_out("EventDuration"),
                collections::number_float(event.duration),
            ));
        }
        if let Some(path) = event.audio_resource_id.and_then(engine::audio_resource_path) {
            if !path.is_empty() {
                event_pairs.push((string::hand_out("EventWaveformPath"), string::hand_out(&path)));
            }
        }
        if !event.parameters.is_empty() {
            let parameter_dicts: Vec<Id> = event
                .parameters
                .iter()
                .map(|parameter| {
                    inner(&[
                        (
                            string::hand_out("ParameterID"),
                            string::hand_out(&parameter.parameter_id),
                        ),
                        (
                            string::hand_out("ParameterValue"),
                            collections::number_float(f64::from(parameter.value)),
                        ),
                    ])
                })
                .collect();
            event_pairs.push((
                string::hand_out("EventParameters"),
                collections::array_autoreleased(&parameter_dicts),
            ));
        }
        let event_dict = inner(&event_pairs);
        entries.push(inner(&[(string::hand_out("Event"), event_dict)]));
    }
    for parameter in &spec.dynamic_parameters {
        let parameter_dict = inner(&[
            (
                string::hand_out("ParameterID"),
                string::hand_out(&parameter.parameter_id),
            ),
            (
                string::hand_out("ParameterValue"),
                collections::number_float(f64::from(parameter.value)),
            ),
            (
                string::hand_out("Time"),
                collections::number_float(parameter.relative_time),
            ),
        ]);
        entries.push(inner(&[(string::hand_out("Parameter"), parameter_dict)]));
    }
    for curve in &spec.parameter_curves {
        let point_dicts: Vec<Id> = curve
            .control_points
            .iter()
            .map(|point| {
                inner(&[
                    (string::hand_out("Time"), collections::number_float(point.relative_time)),
                    (
                        string::hand_out("ParameterValue"),
                        collections::number_float(f64::from(point.value)),
                    ),
                ])
            })
            .collect();
        let curve_dict = inner(&[
            (string::hand_out("ParameterID"), string::hand_out(&curve.parameter_id)),
            (string::hand_out("Time"), collections::number_float(curve.relative_time)),
            (
                string::hand_out("ParameterCurveControlPoints"),
                collections::array_autoreleased(&point_dicts),
            ),
        ]);
        entries.push(inner(&[(string::hand_out("ParameterCurve"), curve_dict)]));
    }
    collections::dictionary_from(&[
        (string::hand_out("Version"), collections::number_float(AHAP_VERSION)),
        (string::hand_out("Pattern"), collections::array_autoreleased(&entries)),
    ])
}

fn decode_json_dictionary(bytes_object: Id, out_error: *mut Id) -> Option<Id> {
    let json_class = runtime::class_named("NSJSONSerialization");
    let mut json_error: Id = 0;
    let dictionary = runtime::send(
        json_class,
        "JSONObjectWithData:options:error:",
        &[bytes_object, 0, &mut json_error as *mut Id as usize],
    );
    if dictionary == 0 || !collections::is_dictionary(dictionary) {
        if !out_error.is_null() {
            if json_error != 0 {
                unsafe { *out_error = json_error };
            } else {
                write_error(
                    out_error,
                    ERROR_INVALID_PATTERN_DATA,
                    "Haptic pattern data is not a valid JSON dictionary.",
                );
            }
        }
        return None;
    }
    Some(dictionary)
}

fn parse_event_entry(event_dict: Id) -> Result<EventSpec, String> {
    let event_type_object = dictionary_lookup(event_dict, "EventType");
    if event_type_object == 0 {
        return Err("AHAP Event entry is missing EventType.".into());
    }
    let relative_time = number_or_default(dictionary_lookup(event_dict, "Time"), 0.0);
    let duration = number_or_default(dictionary_lookup(event_dict, "EventDuration"), 0.0);
    let mut parameters = Vec::new();
    let parameter_list = dictionary_lookup(event_dict, "EventParameters");
    if parameter_list != 0 && collections::is_array(parameter_list) {
        for item in collections::array_items(parameter_list) {
            if item == 0 || !collections::is_dictionary(item) {
                continue;
            }
            let id_object = dictionary_lookup(item, "ParameterID");
            if id_object == 0 {
                continue;
            }
            let value = number_or_default(dictionary_lookup(item, "ParameterValue"), 0.0) as f32;
            parameters.push(EventParameterSpec {
                parameter_id: string::get(id_object),
                value,
            });
        }
    }
    Ok(EventSpec {
        event_type: string::get(event_type_object),
        relative_time,
        duration,
        audio_resource_id: None,
        parameters,
    })
}

fn parse_dynamic_entry(parameter_dict: Id) -> Option<DynamicParameterSpec> {
    let id_object = dictionary_lookup(parameter_dict, "ParameterID");
    if id_object == 0 {
        return None;
    }
    Some(DynamicParameterSpec {
        parameter_id: string::get(id_object),
        value: number_or_default(dictionary_lookup(parameter_dict, "ParameterValue"), 0.0) as f32,
        relative_time: number_or_default(dictionary_lookup(parameter_dict, "Time"), 0.0),
    })
}

fn parse_curve_entry(curve_dict: Id) -> Option<ParameterCurveSpec> {
    let id_object = dictionary_lookup(curve_dict, "ParameterID");
    if id_object == 0 {
        return None;
    }
    let relative_time = number_or_default(dictionary_lookup(curve_dict, "Time"), 0.0);
    let mut control_points = Vec::new();
    let points = dictionary_lookup(curve_dict, "ParameterCurveControlPoints");
    if points != 0 && collections::is_array(points) {
        for point in collections::array_items(points) {
            if point == 0 || !collections::is_dictionary(point) {
                continue;
            }
            control_points.push(CurvePointSpec {
                relative_time: number_or_default(dictionary_lookup(point, "Time"), 0.0),
                value: number_or_default(dictionary_lookup(point, "ParameterValue"), 0.0) as f32,
            });
        }
    }
    Some(ParameterCurveSpec {
        parameter_id: string::get(id_object),
        relative_time,
        control_points,
    })
}

fn dictionary_lookup(dictionary: Id, key: &'static str) -> Id {
    // Strings are never freed, so each key is made once rather than on every lookup.
    static KEYS: Mutex<Option<HashMap<&'static str, Id>>> = Mutex::new(None);
    let made = *KEYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(key)
        .or_insert_with(|| string::make(key));
    collections::dictionary_get(dictionary, made)
}

fn number_or_default(object: Id, default: f64) -> f64 {
    if object != 0 && collections::is_number(object) {
        collections::number_as_f64(object)
    } else {
        default
    }
}
