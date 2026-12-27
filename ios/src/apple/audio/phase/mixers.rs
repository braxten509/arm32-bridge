//! PHASE spatial pipelines, mixer definitions, runtime mixers, and mixer parameters.
//!
//! Used by `super::{register, sound_events}` to configure spatial, ambient, and channel mixers
//! and bind source/listener scene objects to mixer identifiers.
//!
//! Uses `super::meta_and_groups::ensure_identifier`, `crate::apple::core_data::{collections,
//! string}`, `crate::apple::shared::{counted, object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `MixerBinding` and mixer parameter tables, `register`, `mixer_binding_for`,
//! and pipeline/mixer Objective-C methods.

// NEON vector types travel in vector registers here, which is what Apple's SIMD types do.
#![allow(improper_ctypes_definitions)]

use std::arch::aarch64::float32x4_t;
use std::collections::HashMap;
use std::sync::Mutex;

use super::meta_and_groups::ensure_identifier;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const PIPELINE_DIRECT_FLAG: usize = 1 << 0;
const PIPELINE_EARLY_FLAG: usize = 1 << 1;
const PIPELINE_LATE_FLAG: usize = 1 << 2;

#[derive(Clone)]
pub(super) struct MixerBinding {
    pub(super) source: Id,
    pub(super) listener: Id,
}

static MIXER_PARAMETERS: Mutex<Option<HashMap<Id, HashMap<String, MixerBinding>>>> = Mutex::new(None);
/// `simd_quatf` values: x, y, z and w.
static ORIENTATIONS: Mutex<Option<HashMap<Id, [f32; 4]>>> = Mutex::new(None);

/// Registers PHASE spatial pipeline, mixer definition, mixer, and mixer parameter classes.
pub(super) fn register() {
    register_mixers_and_pipelines();
}

/// Returns spatial/ambient source and listener bindings stored inside `parameters` for `identifier`.
pub(super) fn mixer_binding_for(parameters: Id, identifier: &str) -> Option<MixerBinding> {
    MIXER_PARAMETERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&parameters)?
        .get(identifier)
        .cloned()
}

fn register_mixers_and_pipelines() {
    let entry = define_class("PHASESpatialPipelineEntry", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        entry,
        &[
            ("sendLevel", entry_send_level as usize),
            ("setSendLevel:", entry_set_send_level as usize),
            ("sendLevelMetaParameterDefinition", entry_send_meta as usize),
            ("setSendLevelMetaParameterDefinition:", entry_set_send_meta as usize),
        ],
    );

    let pipeline = define_class("PHASESpatialPipeline", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        pipeline,
        &[
            ("initWithFlags:", pipeline_init_flags as usize),
            ("flags", pipeline_flags as usize),
            ("entries", pipeline_entries as usize),
        ],
    );

    let mixer_def = define_class("PHASEMixerDefinition", "PHASEDefinition", OBJECT_INSTANCE_SIZE);
    methods(
        mixer_def,
        &[
            ("gain", mixer_gain as usize),
            ("setGain:", mixer_set_gain as usize),
            ("gainMetaParameterDefinition", mixer_gain_meta_def as usize),
            ("setGainMetaParameterDefinition:", mixer_set_gain_meta_def as usize),
        ],
    );

    let spatial_def = define_class(
        "PHASESpatialMixerDefinition",
        "PHASEMixerDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        spatial_def,
        &[
            ("initWithSpatialPipeline:", spatial_def_init as usize),
            ("initWithSpatialPipeline:identifier:", spatial_def_init_id as usize),
            ("spatialPipeline", spatial_def_pipeline as usize),
            ("distanceModelParameters", spatial_distance_model as usize),
            ("setDistanceModelParameters:", spatial_set_distance_model as usize),
            ("listenerDirectivityModelParameters", spatial_listener_dir as usize),
            (
                "setListenerDirectivityModelParameters:",
                spatial_set_listener_dir as usize,
            ),
            ("sourceDirectivityModelParameters", spatial_source_dir as usize),
            ("setSourceDirectivityModelParameters:", spatial_set_source_dir as usize),
        ],
    );

    let ambient_def = define_class(
        "PHASEAmbientMixerDefinition",
        "PHASEMixerDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        ambient_def,
        &[
            ("initWithChannelLayout:orientation:", ambient_def_init as usize),
            (
                "initWithChannelLayout:orientation:identifier:",
                ambient_def_init_id as usize,
            ),
            ("orientation", ambient_orientation as usize),
            ("inputChannelLayout", mixer_channel_layout as usize),
        ],
    );

    let channel_def = define_class(
        "PHASEChannelMixerDefinition",
        "PHASEMixerDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        channel_def,
        &[
            ("initWithChannelLayout:", channel_def_init as usize),
            ("initWithChannelLayout:identifier:", channel_def_init_id as usize),
            ("inputChannelLayout", mixer_channel_layout as usize),
        ],
    );

    let mixer = define_class("PHASEMixer", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        mixer,
        &[
            ("identifier", mixer_identifier as usize),
            ("gain", mixer_gain as usize),
            ("gainMetaParameter", mixer_gain_meta as usize),
        ],
    );

    let parameters = define_class("PHASEMixerParameters", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        parameters,
        &[
            (
                "addSpatialMixerParametersWithIdentifier:source:listener:",
                mixer_params_add_spatial as usize,
            ),
            (
                "addAmbientMixerParametersWithIdentifier:listener:",
                mixer_params_add_ambient as usize,
            ),
        ],
    );
}

define_property!(entry_send_level, entry_set_send_level, "sendLevel", f64, 1.0);
define_property!(
    entry_send_meta,
    entry_set_send_meta,
    "sendLevelMetaParameterDefinition",
    id,
    0
);
extern "C" fn mixer_gain(this: Id, _: Sel) -> f64 {
    property_get(this, "gain").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn mixer_set_gain(this: Id, _: Sel, value: f64) {
    property_set(this, "gain", value.clamp(0.0, 1.0).to_bits());
}
define_property!(
    mixer_gain_meta_def,
    mixer_set_gain_meta_def,
    "gainMetaParameterDefinition",
    id,
    0
);
define_property!(
    spatial_distance_model,
    spatial_set_distance_model,
    "distanceModelParameters",
    id,
    0
);
define_property!(
    spatial_listener_dir,
    spatial_set_listener_dir,
    "listenerDirectivityModelParameters",
    id,
    0
);
define_property!(
    spatial_source_dir,
    spatial_set_source_dir,
    "sourceDirectivityModelParameters",
    id,
    0
);

extern "C" fn pipeline_init_flags(this: Id, _: Sel, flags: usize) -> Id {
    if flags == 0 {
        counted::release(this);
        return 0;
    }
    property_set(this, "flags", flags as u64);
    let mut pairs = Vec::new();
    let specs = [
        (PIPELINE_DIRECT_FLAG, "PHASEDirectPathTransmission", "directPath"),
        (PIPELINE_EARLY_FLAG, "PHASEEarlyReflections", "earlyReflections"),
        (PIPELINE_LATE_FLAG, "PHASELateReverb", "lateReverb"),
    ];
    for (bit, key, path) in specs {
        if flags & bit != 0 {
            let entry = runtime::alloc_instance(runtime::class_named("PHASESpatialPipelineEntry"));
            property_set(entry, "sendLevel", 1.0f64.to_bits());
            // The dictionary below keeps the entry alive; this is for reading its level.
            property_set(this, path, entry as u64);
            pairs.push((string::make(key), counted::autorelease(entry)));
        }
    }
    let dict = collections::dictionary_from(&pairs);
    property_set_object(this, "entries", dict);
    this
}

extern "C" fn pipeline_flags(this: Id, _: Sel) -> usize {
    property_get(this, "flags").unwrap_or(0) as usize
}

extern "C" fn pipeline_entries(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "entries").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::dictionary_from(&[])
    }
}

extern "C" fn spatial_def_init(this: Id, selector: Sel, pipeline: Id) -> Id {
    spatial_def_init_id(this, selector, pipeline, 0)
}

extern "C" fn spatial_def_init_id(this: Id, _: Sel, pipeline: Id, identifier: Id) -> Id {
    ensure_identifier(this, identifier);
    property_set_object(this, "spatialPipeline", pipeline);
    property_set(this, "gain", 1.0f64.to_bits());
    this
}

extern "C" fn spatial_def_pipeline(this: Id, _: Sel) -> Id {
    property_get(this, "spatialPipeline").unwrap_or(0) as Id
}

extern "C" fn ambient_def_init(this: Id, selector: Sel, layout: Id, orientation: float32x4_t) -> Id {
    ambient_def_init_id(this, selector, layout, orientation, 0)
}

extern "C" fn ambient_def_init_id(this: Id, _: Sel, layout: Id, orientation: float32x4_t, identifier: Id) -> Id {
    ensure_identifier(this, identifier);
    property_set_object(this, "inputChannelLayout", layout);
    property_set(this, "gain", 1.0f64.to_bits());
    // SAFETY: a vector register holds four floats in the same order.
    let numbers: [f32; 4] = unsafe { std::mem::transmute(orientation) };
    ORIENTATIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(this, numbers);
    this
}

extern "C" fn ambient_orientation(this: Id, _: Sel) -> float32x4_t {
    let numbers = ORIENTATIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).copied())
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    // SAFETY: as above.
    unsafe { std::mem::transmute(numbers) }
}

extern "C" fn channel_def_init(this: Id, selector: Sel, layout: Id) -> Id {
    channel_def_init_id(this, selector, layout, 0)
}

extern "C" fn channel_def_init_id(this: Id, _: Sel, layout: Id, identifier: Id) -> Id {
    ensure_identifier(this, identifier);
    property_set_object(this, "inputChannelLayout", layout);
    property_set(this, "gain", 1.0f64.to_bits());
    this
}

extern "C" fn mixer_channel_layout(this: Id, _: Sel) -> Id {
    property_get(this, "inputChannelLayout").unwrap_or(0) as Id
}

extern "C" fn mixer_identifier(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "identifier").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("")
    }
}

extern "C" fn mixer_gain_meta(this: Id, _: Sel) -> Id {
    property_get(this, "gainMetaParameter").unwrap_or(0) as Id
}

extern "C" fn mixer_params_add_spatial(this: Id, _: Sel, identifier: Id, source: Id, listener: Id) {
    let key = string::get(identifier);
    MIXER_PARAMETERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .insert(key, MixerBinding { source, listener });
}

extern "C" fn mixer_params_add_ambient(this: Id, _: Sel, identifier: Id, listener: Id) {
    let key = string::get(identifier);
    MIXER_PARAMETERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .insert(key, MixerBinding { source: 0, listener });
}
