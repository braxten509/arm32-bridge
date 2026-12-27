//! `AUAudioUnit` preset and state methods (`currentPreset`, `factoryPresets`, `userPresets`, `fullState`).
//!
//! Used by `super::register` so `AUAudioUnit` preset and state storage stays separated from bus,
//! rendering, and MIDI extensions.
//!
//! Uses `super::{unit_extensions, unit_parameters}`, `crate::apple::audio::avfaudio_extras::components`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, object,
//! properties, stubs}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: user-preset storage, `register`, preset accessors, and state accessors.

use std::collections::HashMap;
use std::sync::Mutex;

use super::unit_extensions::{description_of_unit, has_stated_description};
use super::unit_parameters::factory_presets_for;
use crate::apple::audio::avfaudio_extras::components::matching_records;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

static USER_PRESETS: Mutex<Option<HashMap<Id, Vec<(Id, Id)>>>> = Mutex::new(None);

/// Registers preset and state Objective-C methods on `AUAudioUnit`.
pub(super) fn register() {
    let unit = runtime::class_named("AUAudioUnit");
    if unit == 0 {
        return;
    }
    methods(
        unit,
        &[
            ("currentPreset", unit_current_preset as usize),
            ("setCurrentPreset:", unit_set_current_preset as usize),
            ("factoryPresets", unit_factory_presets as usize),
            ("userPresets", unit_user_presets as usize),
            ("supportsUserPresets", stubs::return_false as usize),
            ("saveUserPreset:error:", unit_save_user_preset as usize),
            ("deleteUserPreset:error:", unit_delete_user_preset as usize),
            ("presetStateFor:error:", unit_preset_state as usize),
            ("fullState", unit_full_state as usize),
            ("setFullState:", unit_set_full_state as usize),
            ("fullStateForDocument", unit_full_state_document as usize),
            ("setFullStateForDocument:", unit_set_full_state_document as usize),
        ],
    );
}

fn clear_error(error_out: *mut Id) {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
}

extern "C" fn unit_current_preset(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "currentPreset").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    if has_stated_description(this) {
        let preset = runtime::alloc_instance(runtime::class_named("AUAudioUnitPreset"));
        property_set_object(this, "currentPreset", preset);
        counted::release(preset);
        return preset;
    }
    0
}

extern "C" fn unit_set_current_preset(this: Id, _: Sel, preset: Id) {
    property_set_object(this, "currentPreset", preset);
}

extern "C" fn unit_factory_presets(this: Id, _: Sel) -> Id {
    let description = description_of_unit(this);
    let specs = factory_presets_for(description.component_type, description.component_sub_type);
    if specs.is_empty() {
        return collections::array_autoreleased(&[]);
    }
    let class = runtime::class_named("AUAudioUnitPreset");
    let mut presets = Vec::with_capacity(specs.len());
    for &(number, name) in specs {
        let preset = runtime::alloc_instance(class);
        property_set(preset, "number", number as u64);
        property_set_object(preset, "name", string::make(name));
        presets.push(counted::autorelease(preset));
    }
    collections::array_autoreleased(&presets)
}

extern "C" fn unit_user_presets(this: Id, _: Sel) -> Id {
    let items: Vec<Id> = USER_PRESETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|list| list.iter().map(|&(preset, _)| preset).collect())
        .unwrap_or_default();
    collections::array_autoreleased(&items)
}

extern "C" fn unit_save_user_preset(this: Id, _: Sel, preset: Id, error_out: *mut Id) -> bool {
    clear_error(error_out);
    if preset == 0 {
        return false;
    }
    let state = unit_full_state(this, 0);
    counted::keep(preset);
    if state != 0 {
        counted::keep(state);
    }
    USER_PRESETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .push((preset, state));
    true
}

extern "C" fn unit_delete_user_preset(this: Id, _: Sel, preset: Id, error_out: *mut Id) -> bool {
    clear_error(error_out);
    let number = runtime::send(preset, "number", &[]);
    let mut removed = Vec::new();
    if let Some(list) = USER_PRESETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
    {
        list.retain(|&(stored, state)| {
            if stored == preset || runtime::send(stored, "number", &[]) == number {
                removed.push((stored, state));
                false
            } else {
                true
            }
        });
    }
    for (stored, state) in removed {
        counted::release(stored);
        if state != 0 {
            counted::release(state);
        }
    }
    true
}

extern "C" fn unit_preset_state(this: Id, _: Sel, preset: Id, error_out: *mut Id) -> Id {
    clear_error(error_out);
    let number = runtime::send(preset, "number", &[]);
    let found = USER_PRESETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .and_then(|list| {
            list.iter()
                .find(|&&(stored, _)| stored == preset || runtime::send(stored, "number", &[]) == number)
                .map(|&(_, state)| state)
        })
        .unwrap_or(0);
    if found != 0 {
        found
    } else {
        unit_full_state(this, 0)
    }
}

extern "C" fn unit_full_state(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "fullState").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let description = description_of_unit(this);
    let version = matching_records(description).first().map_or(0, |record| record.version);
    let empty_data = runtime::send(runtime::class_named("NSData"), "data", &[]);
    let pairs = [
        (string::make("data"), empty_data),
        (
            string::make("manufacturer"),
            collections::number_int(i64::from(description.component_manufacturer)),
        ),
        (string::make("name"), string::make("Untitled")),
        (
            string::make("subtype"),
            collections::number_int(i64::from(description.component_sub_type)),
        ),
        (
            string::make("type"),
            collections::number_int(i64::from(description.component_type)),
        ),
        (string::make("version"), collections::number_int(i64::from(version))),
    ];
    collections::dictionary_from(&pairs)
}

extern "C" fn unit_set_full_state(this: Id, _: Sel, state: Id) {
    property_set_object(this, "fullState", state);
}

extern "C" fn unit_full_state_document(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "fullStateForDocument").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        unit_full_state(this, 0)
    }
}

extern "C" fn unit_set_full_state_document(this: Id, _: Sel, state: Id) {
    property_set_object(this, "fullStateForDocument", state);
}
