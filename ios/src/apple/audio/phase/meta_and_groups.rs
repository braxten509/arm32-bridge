//! PHASE definitions, meta parameters, sound groups, group presets, and duckers.
//!
//! Used by `super::{engine_mixer, mixers_and_nodes, mod}` to represent parameter definitions,
//! runtime number/string meta parameters, mix groups (gain/rate/mute/solo), group presets, and
//! dynamic duckers.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: identifier generator, `register`, definition and meta-parameter methods,
//! `PHASEGroup` and `PHASEGroupPreset` methods, and `PHASEDucker` methods.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;

static NEXT_IDENTIFIER: AtomicUsize = AtomicUsize::new(1);

/// Generates a unique UUID-shaped identifier `NSString` when a PHASE definition lacks one.
pub(super) fn ensure_identifier(object: Id, provided: Id) -> Id {
    let target = if provided != 0 {
        provided
    } else {
        let number = NEXT_IDENTIFIER.fetch_add(1, Ordering::Relaxed);
        string::make(&format!("00000000-0000-0000-0000-{number:012x}"))
    };
    property_set_object(object, "identifier", target);
    target
}

/// Registers `PHASEDefinition`, meta parameter definitions/instances, groups, presets, and duckers.
pub(super) fn register() {
    register_meta_parameters();
    register_groups_and_duckers();
}

fn register_meta_parameters() {
    let definition = define_class("PHASEDefinition", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(definition, &[("identifier", object_identifier as usize)]);

    let meta_def = define_class("PHASEMetaParameterDefinition", "PHASEDefinition", OBJECT_INSTANCE_SIZE);
    methods(meta_def, &[("value", object_value as usize)]);

    let number_def = define_class(
        "PHASENumberMetaParameterDefinition",
        "PHASEMetaParameterDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        number_def,
        &[
            ("initWithValue:", number_def_init as usize),
            ("initWithValue:identifier:", number_def_init_id as usize),
            ("initWithValue:minimum:maximum:", number_def_init_range as usize),
            (
                "initWithValue:minimum:maximum:identifier:",
                number_def_init_range_id as usize,
            ),
            ("minimum", number_minimum as usize),
            ("maximum", number_maximum as usize),
        ],
    );

    let string_def = define_class(
        "PHASEStringMetaParameterDefinition",
        "PHASEMetaParameterDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        string_def,
        &[
            ("initWithValue:", string_def_init as usize),
            ("initWithValue:identifier:", string_def_init_id as usize),
        ],
    );

    let mapped_def = define_class(
        "PHASEMappedMetaParameterDefinition",
        "PHASENumberMetaParameterDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        mapped_def,
        &[
            (
                "initWithInputMetaParameterDefinition:envelope:",
                mapped_def_init as usize,
            ),
            (
                "initWithInputMetaParameterDefinition:envelope:identifier:",
                mapped_def_init_id as usize,
            ),
            ("envelope", mapped_def_envelope as usize),
            ("inputMetaParameterDefinition", mapped_def_input as usize),
        ],
    );

    let meta = define_class("PHASEMetaParameter", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        meta,
        &[
            ("identifier", object_identifier as usize),
            ("value", object_value as usize),
            ("setValue:", object_set_value as usize),
        ],
    );

    let number_meta = define_class("PHASENumberMetaParameter", "PHASEMetaParameter", OBJECT_INSTANCE_SIZE);
    methods(
        number_meta,
        &[
            ("minimum", number_minimum as usize),
            ("maximum", number_maximum as usize),
            ("fadeToValue:duration:", number_meta_fade as usize),
        ],
    );

    let _string_meta = define_class("PHASEStringMetaParameter", "PHASEMetaParameter", OBJECT_INSTANCE_SIZE);
}

fn register_groups_and_duckers() {
    let group = define_class("PHASEGroup", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        group,
        &[
            ("initWithIdentifier:", group_init as usize),
            ("identifier", object_identifier as usize),
            ("registerWithEngine:", group_register_engine as usize),
            ("unregisterFromEngine", group_unregister_engine as usize),
            ("mute", group_mute as usize),
            ("unmute", group_unmute as usize),
            ("isMuted", group_is_muted as usize),
            ("solo", group_solo as usize),
            ("unsolo", group_unsolo as usize),
            ("isSoloed", group_is_soloed as usize),
            ("gain", group_gain as usize),
            ("setGain:", group_set_gain as usize),
            ("rate", group_rate as usize),
            ("setRate:", group_set_rate as usize),
            ("fadeGain:duration:curveType:", group_fade_gain as usize),
            ("fadeRate:duration:curveType:", group_fade_rate as usize),
        ],
    );

    let setting = define_class("PHASEGroupPresetSetting", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        setting,
        &[
            (
                "initWithGain:rate:gainCurveType:rateCurveType:",
                preset_setting_init as usize,
            ),
            ("gain", preset_setting_gain as usize),
            ("rate", preset_setting_rate as usize),
            ("gainCurveType", preset_setting_gain_curve as usize),
            ("rateCurveType", preset_setting_rate_curve as usize),
        ],
    );

    let preset = define_class("PHASEGroupPreset", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        preset,
        &[
            (
                "initWithEngine:settings:timeToTarget:timeToReset:",
                group_preset_init as usize,
            ),
            ("settings", group_preset_settings as usize),
            ("timeToTarget", group_preset_time_to_target as usize),
            ("timeToReset", group_preset_time_to_reset as usize),
            ("activate", group_preset_activate as usize),
            (
                "activateWithTimeToTargetOverride:",
                group_preset_activate_override as usize,
            ),
            ("deactivate", group_preset_deactivate as usize),
            (
                "deactivateWithTimeToResetOverride:",
                group_preset_deactivate_override as usize,
            ),
        ],
    );

    let ducker = define_class("PHASEDucker", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        ducker,
        &[
            (
                "initWithEngine:sourceGroups:targetGroups:gain:attackTime:releaseTime:attackCurve:releaseCurve:",
                ducker_init as usize,
            ),
            ("activate", ducker_activate as usize),
            ("deactivate", ducker_deactivate as usize),
            ("isActive", ducker_is_active as usize),
            ("sourceGroups", ducker_source_groups as usize),
            ("targetGroups", ducker_target_groups as usize),
            ("gain", ducker_gain as usize),
            ("attackTime", ducker_attack_time as usize),
            ("releaseTime", ducker_release_time as usize),
            ("attackCurve", ducker_attack_curve as usize),
            ("releaseCurve", ducker_release_curve as usize),
            ("identifier", object_identifier as usize),
        ],
    );
}

/// Instantiates a runtime `PHASEMetaParameter` from a definition object.
pub(super) fn instantiate_meta_parameter(definition: Id) -> Id {
    if definition == 0 {
        return 0;
    }
    let string_class = runtime::class_named("PHASEStringMetaParameterDefinition");
    let is_string = string_class != 0 && runtime::send(definition, "isKindOfClass:", &[string_class]) != 0;
    let instance = if is_string {
        runtime::alloc_instance(runtime::class_named("PHASEStringMetaParameter"))
    } else {
        let number = runtime::alloc_instance(runtime::class_named("PHASENumberMetaParameter"));
        property_set(number, "minimum", number_minimum(definition, 0).to_bits());
        property_set(number, "maximum", number_maximum(definition, 0).to_bits());
        number
    };
    let identifier = object_identifier(definition, 0);
    property_set_object(instance, "identifier", identifier);
    let value = object_value(definition, 0);
    property_set_object(instance, "value", value);
    instance
}

extern "C" fn group_gain(this: Id, _: Sel) -> f64 {
    property_get(this, "gain").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn group_set_gain(this: Id, _: Sel, value: f64) {
    property_set(this, "gain", value.clamp(0.0, 1.0).to_bits());
}

extern "C" fn group_rate(this: Id, _: Sel) -> f64 {
    property_get(this, "rate").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn group_set_rate(this: Id, _: Sel, value: f64) {
    property_set(this, "rate", value.clamp(0.25, 4.0).to_bits());
}

extern "C" fn object_identifier(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "identifier").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        ensure_identifier(this, 0)
    }
}

extern "C" fn object_value(this: Id, _: Sel) -> Id {
    property_get(this, "value").unwrap_or(0) as Id
}

extern "C" fn object_set_value(this: Id, _: Sel, value: Id) {
    property_set_object(this, "value", value);
}

extern "C" fn number_def_init(this: Id, selector: Sel, value: f64) -> Id {
    number_def_init_range_id(this, selector, value, f64::NEG_INFINITY, f64::INFINITY, 0)
}

extern "C" fn number_def_init_id(this: Id, selector: Sel, value: f64, identifier: Id) -> Id {
    number_def_init_range_id(this, selector, value, f64::NEG_INFINITY, f64::INFINITY, identifier)
}

extern "C" fn number_def_init_range(this: Id, selector: Sel, value: f64, minimum: f64, maximum: f64) -> Id {
    number_def_init_range_id(this, selector, value, minimum, maximum, 0)
}

extern "C" fn number_def_init_range_id(this: Id, _: Sel, value: f64, minimum: f64, maximum: f64, identifier: Id) -> Id {
    if minimum > maximum || value < minimum || value > maximum {
        counted::release(this);
        return 0;
    }
    ensure_identifier(this, identifier);
    property_set_object(this, "value", collections::number_float(value));
    property_set(this, "minimum", minimum.to_bits());
    property_set(this, "maximum", maximum.to_bits());
    this
}

extern "C" fn number_minimum(this: Id, _: Sel) -> f64 {
    property_get(this, "minimum")
        .map(f64::from_bits)
        .unwrap_or(f64::NEG_INFINITY)
}

extern "C" fn number_maximum(this: Id, _: Sel) -> f64 {
    property_get(this, "maximum")
        .map(f64::from_bits)
        .unwrap_or(f64::INFINITY)
}

extern "C" fn string_def_init(this: Id, selector: Sel, value: Id) -> Id {
    string_def_init_id(this, selector, value, 0)
}

extern "C" fn string_def_init_id(this: Id, _: Sel, value: Id, identifier: Id) -> Id {
    ensure_identifier(this, identifier);
    property_set_object(this, "value", value);
    this
}

extern "C" fn mapped_def_init(this: Id, selector: Sel, input: Id, envelope: Id) -> Id {
    mapped_def_init_id(this, selector, input, envelope, 0)
}

extern "C" fn mapped_def_init_id(this: Id, _: Sel, input: Id, envelope: Id, identifier: Id) -> Id {
    ensure_identifier(this, identifier);
    property_set_object(this, "inputMetaParameterDefinition", input);
    property_set_object(this, "envelope", envelope);
    this
}

extern "C" fn mapped_def_envelope(this: Id, _: Sel) -> Id {
    property_get(this, "envelope").unwrap_or(0) as Id
}

extern "C" fn mapped_def_input(this: Id, _: Sel) -> Id {
    property_get(this, "inputMetaParameterDefinition").unwrap_or(0) as Id
}

extern "C" fn number_meta_fade(this: Id, _: Sel, value: f64, _duration: f64) {
    let minimum = number_minimum(this, 0);
    let maximum = number_maximum(this, 0);
    let clamped = value.clamp(minimum, maximum);
    property_set_object(this, "value", collections::number_float(clamped));
}

extern "C" fn group_init(this: Id, _: Sel, identifier: Id) -> Id {
    ensure_identifier(this, identifier);
    property_set(this, "gain", 1.0f64.to_bits());
    property_set(this, "rate", 1.0f64.to_bits());
    this
}

extern "C" fn group_register_engine(this: Id, _: Sel, engine: Id) {
    property_set(this, "engine", engine as u64);
    super::engine_mixer::register_group_in_engine(engine, this);
}

extern "C" fn group_unregister_engine(this: Id, _: Sel) {
    let engine = property_get(this, "engine").unwrap_or(0) as Id;
    if engine != 0 {
        super::engine_mixer::unregister_group_from_engine(engine, this);
        property_set(this, "engine", 0);
    }
}

extern "C" fn group_mute(this: Id, _: Sel) {
    property_set(this, "isMuted", 1);
}

extern "C" fn group_unmute(this: Id, _: Sel) {
    property_set(this, "isMuted", 0);
}

extern "C" fn group_is_muted(this: Id, _: Sel) -> bool {
    property_get(this, "isMuted").unwrap_or(0) != 0
}

extern "C" fn group_solo(this: Id, _: Sel) {
    property_set(this, "isSoloed", 1);
}

extern "C" fn group_unsolo(this: Id, _: Sel) {
    property_set(this, "isSoloed", 0);
}

extern "C" fn group_is_soloed(this: Id, _: Sel) -> bool {
    property_get(this, "isSoloed").unwrap_or(0) != 0
}

extern "C" fn group_fade_gain(this: Id, _: Sel, gain: f64, _duration: f64, _curve: isize) {
    property_set(this, "gain", gain.clamp(0.0, 1.0).to_bits());
}

extern "C" fn group_fade_rate(this: Id, _: Sel, rate: f64, _duration: f64, _curve: isize) {
    property_set(this, "rate", rate.clamp(0.25, 4.0).to_bits());
}

extern "C" fn preset_setting_init(this: Id, _: Sel, gain: f64, rate: f64, gain_curve: isize, rate_curve: isize) -> Id {
    property_set(this, "gain", gain.clamp(0.0, 1.0).to_bits());
    property_set(this, "rate", rate.clamp(0.25, 4.0).to_bits());
    property_set(this, "gainCurveType", gain_curve as u64);
    property_set(this, "rateCurveType", rate_curve as u64);
    this
}

extern "C" fn preset_setting_gain(this: Id, _: Sel) -> f64 {
    property_get(this, "gain").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn preset_setting_rate(this: Id, _: Sel) -> f64 {
    property_get(this, "rate").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn preset_setting_gain_curve(this: Id, _: Sel) -> isize {
    property_get(this, "gainCurveType").unwrap_or(0) as isize
}

extern "C" fn preset_setting_rate_curve(this: Id, _: Sel) -> isize {
    property_get(this, "rateCurveType").unwrap_or(0) as isize
}

extern "C" fn group_preset_init(
    this: Id,
    _: Sel,
    engine: Id,
    settings: Id,
    time_to_target: f64,
    time_to_reset: f64,
) -> Id {
    property_set(this, "engine", engine as u64);
    property_set_object(this, "settings", settings);
    // Apple's `PHASEGroupPreset` swaps `timeToTarget` and `timeToReset`.
    property_set(this, "timeToTarget", time_to_reset.to_bits());
    property_set(this, "timeToReset", time_to_target.to_bits());
    this
}

extern "C" fn group_preset_settings(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "settings").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::dictionary_from(&[])
    }
}

extern "C" fn group_preset_time_to_target(this: Id, _: Sel) -> f64 {
    property_get(this, "timeToTarget").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn group_preset_time_to_reset(this: Id, _: Sel) -> f64 {
    property_get(this, "timeToReset").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn group_preset_activate(this: Id, _: Sel) {
    let engine = property_get(this, "engine").unwrap_or(0) as Id;
    super::engine_mixer::set_active_group_preset(engine, this);
}

extern "C" fn group_preset_activate_override(this: Id, selector: Sel, _override_time: f64) {
    group_preset_activate(this, selector);
}

extern "C" fn group_preset_deactivate(this: Id, _: Sel) {
    let engine = property_get(this, "engine").unwrap_or(0) as Id;
    super::engine_mixer::set_active_group_preset(engine, 0);
}

extern "C" fn group_preset_deactivate_override(this: Id, selector: Sel, _override_time: f64) {
    group_preset_deactivate(this, selector);
}

#[allow(clippy::too_many_arguments)]
extern "C" fn ducker_init(
    this: Id,
    _: Sel,
    engine: Id,
    source_groups: Id,
    target_groups: Id,
    gain: f64,
    attack_time: f64,
    release_time: f64,
    attack_curve: isize,
    release_curve: isize,
) -> Id {
    ensure_identifier(this, 0);
    property_set(this, "engine", engine as u64);
    property_set_object(this, "sourceGroups", source_groups);
    property_set_object(this, "targetGroups", target_groups);
    property_set(this, "gain", gain.clamp(0.0, 1.0).to_bits());
    property_set(this, "attackTime", attack_time.max(0.0).to_bits());
    property_set(this, "releaseTime", release_time.max(0.0).to_bits());
    property_set(this, "attackCurve", attack_curve as u64);
    property_set(this, "releaseCurve", release_curve as u64);
    super::engine_mixer::register_ducker_in_engine(engine, this);
    this
}

extern "C" fn ducker_activate(this: Id, _: Sel) {
    property_set(this, "isActive", 1);
}

extern "C" fn ducker_deactivate(this: Id, _: Sel) {
    property_set(this, "isActive", 0);
}

extern "C" fn ducker_is_active(this: Id, _: Sel) -> bool {
    property_get(this, "isActive").unwrap_or(0) != 0
}

extern "C" fn ducker_source_groups(this: Id, _: Sel) -> Id {
    property_get(this, "sourceGroups").unwrap_or(0) as Id
}

extern "C" fn ducker_target_groups(this: Id, _: Sel) -> Id {
    property_get(this, "targetGroups").unwrap_or(0) as Id
}

extern "C" fn ducker_gain(this: Id, _: Sel) -> f64 {
    property_get(this, "gain").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn ducker_attack_time(this: Id, _: Sel) -> f64 {
    property_get(this, "attackTime").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn ducker_release_time(this: Id, _: Sel) -> f64 {
    property_get(this, "releaseTime").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn ducker_attack_curve(this: Id, _: Sel) -> isize {
    property_get(this, "attackCurve").unwrap_or(0) as isize
}

extern "C" fn ducker_release_curve(this: Id, _: Sel) -> isize {
    property_get(this, "releaseCurve").unwrap_or(0) as isize
}
