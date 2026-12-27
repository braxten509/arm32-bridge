//! `PHASEEngine`: its lifecycle, groups, presets and duckers, and the plan of what it plays.
//!
//! Used by `super::{control, meta_and_groups, sound_events}` and `register`. Uses `super::{levels,
//! render, sound_events}`, `crate::apple::core_data::{collections, string}`, `crate::apple::shared::
//! {counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `EngineState` and the engine table, hooks for the other PHASE classes, the
//! plan, then `register` and the Objective-C methods.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use super::levels::{any_soloed, Surroundings};
use super::render::{Plan, Room};
use super::sound_events::{add_to_plan, end_events_of, events_of, RENDERING_STARTED, RENDERING_STOPPED};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const RENDERING_PAUSED: isize = 2;
/// `PHASEReverbPresetNone` (`'rNon'`).
const REVERB_NONE: isize = 1_917_742_958;

struct EngineState {
    rendering_state: isize,
    registry: Id,
    root_object: Id,
    groups: HashMap<String, Id>,
    known_duckers: Vec<Id>,
    duckers: Vec<Id>,
    active_group_preset: Id,
    room: Arc<Room>,
}

static ENGINES: Mutex<Option<HashMap<Id, EngineState>>> = Mutex::new(None);

fn engines() -> MutexGuard<'static, Option<HashMap<Id, EngineState>>> {
    ENGINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with_engine<R>(engine: Id, action: impl FnOnce(&mut EngineState) -> R) -> Option<R> {
    engines().as_mut().and_then(|table| table.get_mut(&engine)).map(action)
}

/// Registers `PHASEEngine`.
pub(super) fn register() {
    register_engine();
}

pub(super) fn engine_registry_of(engine: Id) -> Id {
    with_engine(engine, |state| state.registry).unwrap_or(0)
}

/// What the voices of an engine need to know about it.
pub(super) fn surroundings_of(engine: Id) -> Surroundings {
    let (root_object, groups) = with_engine(engine, |state| {
        (state.root_object, state.groups.values().copied().collect::<Vec<_>>())
    })
    .unwrap_or_default();
    Surroundings {
        root_object,
        units_per_meter: property_get(engine, "unitsPerMeter").map_or(1.0, f64::from_bits),
        any_solo: any_soloed(&groups),
    }
}

/// Everything the running engines play now.
pub(super) fn plan() -> Plan {
    let running: Vec<(Id, Arc<Room>)> = engines()
        .iter()
        .flatten()
        .filter(|(_, state)| state.rendering_state == RENDERING_STARTED)
        .map(|(&engine, state)| (engine, state.room.clone()))
        .collect();
    let mut plan = Plan::default();
    for (engine, room) in running {
        let index = plan.rooms.len();
        plan.rooms.push(room);
        add_to_plan(&mut plan, engine, index);
    }
    plan
}

pub(super) fn register_group_in_engine(engine: Id, group: Id) {
    let key = string::get(runtime::send(group, "identifier", &[]));
    counted::keep(group);
    let kept = with_engine(engine, |state| state.groups.insert(key, group));
    match kept {
        Some(Some(old)) => counted::release(old),
        Some(None) => {}
        None => counted::release(group),
    }
}

pub(super) fn unregister_group_from_engine(engine: Id, group: Id) {
    let key = string::get(runtime::send(group, "identifier", &[]));
    if let Some(old) = with_engine(engine, |state| state.groups.remove(&key)).flatten() {
        counted::release(old);
    }
}

pub(super) fn set_active_group_preset(engine: Id, preset: Id) {
    with_engine(engine, |state| state.active_group_preset = preset);
}

pub(super) fn register_ducker_in_engine(engine: Id, ducker: Id) {
    counted::keep(ducker);
    let added = with_engine(engine, |state| {
        let new = !state.known_duckers.contains(&ducker);
        if new {
            state.known_duckers.push(ducker);
        }
        new
    });
    if added != Some(true) {
        counted::release(ducker);
    }
}

/// Ends an engine that has no owner any more.
fn forget_engine(engine: Id) {
    end_events_of(engine);
    let removed = engines().as_mut().and_then(|table| table.remove(&engine));
    let Some(state) = removed else { return };
    super::control::changed();
    counted::release(state.root_object);
    counted::release(state.registry);
    for object in state.groups.into_values().chain(state.known_duckers) {
        counted::release(object);
    }
}

fn register_engine() {
    let engine = define_class("PHASEEngine", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        engine,
        &[
            ("initWithUpdateMode:", engine_init as usize),
            ("startAndReturnError:", engine_start as usize),
            ("pause", engine_pause as usize),
            ("stop", engine_stop as usize),
            ("update", engine_update as usize),
            ("outputSpatializationMode", engine_spatialization_mode as usize),
            ("setOutputSpatializationMode:", engine_set_spatialization_mode as usize),
            ("renderingState", engine_rendering_state as usize),
            ("rootObject", engine_root_object as usize),
            ("defaultMedium", engine_default_medium as usize),
            ("setDefaultMedium:", engine_set_default_medium as usize),
            ("defaultReverbPreset", engine_reverb_preset as usize),
            ("setDefaultReverbPreset:", engine_use_reverb_preset as usize),
            ("unitsPerSecond", engine_units_per_second as usize),
            ("setUnitsPerSecond:", engine_set_units_per_second as usize),
            ("unitsPerMeter", engine_units_per_meter as usize),
            ("setUnitsPerMeter:", engine_set_units_per_meter as usize),
            ("assetRegistry", engine_asset_registry as usize),
            ("soundEvents", engine_sound_events as usize),
            ("groups", engine_groups as usize),
            ("duckers", engine_duckers as usize),
            ("activeGroupPreset", engine_active_group_preset as usize),
            ("lastRenderTime", engine_last_render_time as usize),
        ],
    );
}

define_property!(
    engine_spatialization_mode,
    engine_set_spatialization_mode,
    "outputSpatializationMode",
    isize,
    0
);
define_property!(engine_default_medium, engine_set_default_medium, "defaultMedium", id, 0);
define_property!(
    engine_reverb_preset,
    engine_set_reverb_preset,
    "defaultReverbPreset",
    isize,
    REVERB_NONE
);

extern "C" fn engine_units_per_second(this: Id, _: Sel) -> f64 {
    property_get(this, "unitsPerSecond").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn engine_set_units_per_second(this: Id, _: Sel, value: f64) {
    property_set(this, "unitsPerSecond", value.max(0.0).to_bits());
}

extern "C" fn engine_units_per_meter(this: Id, _: Sel) -> f64 {
    property_get(this, "unitsPerMeter").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn engine_set_units_per_meter(this: Id, _: Sel, value: f64) {
    property_set(this, "unitsPerMeter", value.max(0.0).to_bits());
}

extern "C" fn engine_init(this: Id, _: Sel, update_mode: isize) -> Id {
    property_set(this, "updateMode", update_mode as u64);
    property_set(this, "defaultReverbPreset", REVERB_NONE as u64);
    property_set(this, "unitsPerSecond", 1.0f64.to_bits());
    property_set(this, "unitsPerMeter", 1.0f64.to_bits());
    let registry = runtime::alloc_instance(runtime::class_named("PHASEAssetRegistry"));
    let root_object = runtime::send(
        runtime::alloc_instance(runtime::class_named("PHASEObject")),
        "initWithEngine:",
        &[this],
    );
    let medium = runtime::send(
        runtime::alloc_instance(runtime::class_named("PHASEMedium")),
        "initWithEngine:preset:",
        &[this, 0],
    );
    property_set_object(this, "defaultMedium", medium);
    counted::release(medium);
    let state = EngineState {
        rendering_state: RENDERING_STOPPED,
        registry,
        root_object,
        groups: HashMap::new(),
        known_duckers: Vec::new(),
        duckers: Vec::new(),
        active_group_preset: 0,
        room: Room::new(crate::apple::audio::sound::output_rate() as f32),
    };
    engines().get_or_insert_with(HashMap::new).insert(this, state);
    if !counted::is_tracked(this) {
        counted::track(this, forget_engine);
    }
    this
}

fn set_rendering_state(engine: Id, to: isize) {
    with_engine(engine, |state| state.rendering_state = to);
    super::control::changed();
}

extern "C" fn engine_start(this: Id, _: Sel, error_out: *mut Id) -> bool {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
    crate::apple::audio::sound::start();
    set_rendering_state(this, RENDERING_STARTED);
    true
}

extern "C" fn engine_pause(this: Id, _: Sel) {
    let running = with_engine(this, |state| state.rendering_state) == Some(RENDERING_STARTED);
    if running {
        set_rendering_state(this, RENDERING_PAUSED);
    }
}

extern "C" fn engine_stop(this: Id, _: Sel) {
    set_rendering_state(this, RENDERING_STOPPED);
    end_events_of(this);
}

extern "C" fn engine_update(this: Id, _: Sel) {
    with_engine(this, |state| {
        state.duckers = state
            .known_duckers
            .iter()
            .copied()
            .filter(|&ducker| property_get(ducker, "isActive").unwrap_or(0) != 0)
            .collect();
    });
    super::control::changed();
}

extern "C" fn engine_use_reverb_preset(this: Id, selector: Sel, preset: isize) {
    engine_set_reverb_preset(this, selector, preset);
    with_engine(this, |state| {
        state.room.preset.store(preset, std::sync::atomic::Ordering::Relaxed);
    });
}

extern "C" fn engine_rendering_state(this: Id, _: Sel) -> isize {
    with_engine(this, |state| state.rendering_state).unwrap_or(RENDERING_STOPPED)
}

extern "C" fn engine_root_object(this: Id, _: Sel) -> Id {
    with_engine(this, |state| state.root_object).unwrap_or(0)
}

extern "C" fn engine_asset_registry(this: Id, _: Sel) -> Id {
    engine_registry_of(this)
}

extern "C" fn engine_sound_events(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&events_of(this))
}

extern "C" fn engine_groups(this: Id, _: Sel) -> Id {
    let named: Vec<(String, Id)> = with_engine(this, |state| {
        state.groups.iter().map(|(key, &group)| (key.clone(), group)).collect()
    })
    .unwrap_or_default();
    let pairs: Vec<(Id, Id)> = named.iter().map(|(key, group)| (string::make(key), *group)).collect();
    collections::dictionary_from(&pairs)
}

extern "C" fn engine_duckers(this: Id, _: Sel) -> Id {
    let items = with_engine(this, |state| state.duckers.clone()).unwrap_or_default();
    collections::array_autoreleased(&items)
}

extern "C" fn engine_active_group_preset(this: Id, _: Sel) -> Id {
    with_engine(this, |state| state.active_group_preset).unwrap_or(0)
}

extern "C" fn engine_last_render_time(this: Id, _: Sel) -> Id {
    let frames = with_engine(this, |state| {
        state.room.frames.load(std::sync::atomic::Ordering::Relaxed)
    })
    .unwrap_or(0);
    let rate = f64::from(crate::apple::audio::sound::output_rate());
    let time_class = runtime::class_named("AVAudioTime");
    if time_class == 0 {
        return 0;
    }
    let selector = runtime::sel("timeWithSampleTime:atRate:");
    if let Some(implementation) = runtime::imp_for(time_class, selector) {
        let make: extern "C" fn(Id, Sel, i64, f64) -> Id = unsafe { std::mem::transmute(implementation) };
        return make(time_class, selector, frames, rate);
    }
    0
}
