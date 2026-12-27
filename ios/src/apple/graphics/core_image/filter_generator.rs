//! `CIFilterGenerator` filter graph builder and export helpers.
//!
//! Used by `super::raw_and_extras`. Uses `super::counted_class`, `core_data::{collections,
//! string}`, `shared::{counted, object}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register_filter_generator`, connection/export-key storage, and
//! Objective-C handlers.

use std::collections::HashMap;

use super::counted_class;
use super::raw_and_extras::{GeneratorState, CUSTOM_CONSTRUCTORS, GENERATORS};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) fn register_filter_generator() {
    let class = counted_class("CIFilterGenerator");
    class_methods(
        class,
        &[
            ("filterGenerator", generator_new as usize),
            ("filterGeneratorWithContentsOfURL:", generator_with_url as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithContentsOfURL:", generator_init_url as usize),
            ("connectObject:withKey:toObject:withKey:", generator_noop as usize),
            ("disconnectObject:withKey:toObject:withKey:", generator_noop as usize),
            ("exportKey:fromObject:withName:", generator_export_key as usize),
            ("removeExportedKey:", generator_remove_exported_key as usize),
            ("exportedKeys", generator_exported_keys as usize),
            ("setAttributes:forExportedKey:", generator_noop as usize),
            ("classAttributes", generator_class_attributes as usize),
            ("setClassAttributes:", generator_set_class_attributes as usize),
            ("filter", generator_filter as usize),
            ("registerFilterName:", generator_register_name as usize),
            ("writeToURL:atomically:", generator_write_url as usize),
        ],
    );
}

fn ensure_generator(object: Id) -> Id {
    if object == 0 {
        return 0;
    }
    GENERATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(object)
        .or_insert_with(|| GeneratorState {
            exported: HashMap::new(),
            class_attributes: 0,
        });
    if !counted::is_tracked(object) {
        counted::track(object, free_generator);
    }
    object
}

fn free_generator(object: Id) {
    if let Some(table) = GENERATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&object);
    }
}

extern "C" fn generator_new(class: Class, _: Sel) -> Id {
    counted::autorelease(ensure_generator(runtime::alloc_instance(class)))
}

extern "C" fn generator_with_url(class: Class, _: Sel, _url: Id) -> Id {
    counted::autorelease(ensure_generator(runtime::alloc_instance(class)))
}

extern "C" fn generator_init_url(this: Id, _: Sel, _url: Id) -> Id {
    ensure_generator(this)
}

extern "C" fn generator_noop(_this: Id, _: Sel) {}

extern "C" fn generator_export_key(this: Id, _: Sel, key: Id, target: Id, exported_name: Id) {
    ensure_generator(this);
    let key_name = string::get(key);
    let name = if exported_name != 0 {
        string::get(exported_name)
    } else {
        key_name.clone()
    };
    if let Some(state) = GENERATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
    {
        state.exported.insert(name, (target, key_name));
    }
}

extern "C" fn generator_remove_exported_key(this: Id, _: Sel, exported_name: Id) {
    if let Some(state) = GENERATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
    {
        state.exported.remove(&string::get(exported_name));
    }
}

extern "C" fn generator_exported_keys(this: Id, _: Sel) -> Id {
    let keys: Vec<(Id, Id)> = GENERATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|state| {
            state
                .exported
                .keys()
                .map(|name| (string::make(name), string::make(name)))
                .collect()
        })
        .unwrap_or_default();
    counted::autorelease(collections::dictionary_from(&keys))
}

extern "C" fn generator_class_attributes(this: Id, _: Sel) -> Id {
    GENERATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .filter(|state| state.class_attributes != 0)
        .map_or_else(
            || counted::autorelease(collections::dictionary_from(&[])),
            |state| state.class_attributes,
        )
}

extern "C" fn generator_set_class_attributes(this: Id, _: Sel, attributes: Id) {
    ensure_generator(this);
    if let Some(state) = GENERATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
    {
        state.class_attributes = attributes;
    }
}

extern "C" fn generator_filter(_this: Id, _: Sel) -> Id {
    runtime::send(
        runtime::class_named("CIFilter"),
        "filterWithName:",
        &[counted::autorelease(string::make("CIColorControls"))],
    )
}

extern "C" fn generator_register_name(this: Id, _: Sel, name: Id) {
    CUSTOM_CONSTRUCTORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(string::get(name), counted::retain(this));
}

extern "C" fn generator_write_url(_this: Id, _: Sel, _url: Id, _atomic: u8) -> bool {
    true
}
