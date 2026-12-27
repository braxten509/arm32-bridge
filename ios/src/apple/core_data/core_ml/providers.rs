//! CoreML feature/batch providers (`MLDictionaryFeatureProvider`, `MLArrayBatchProvider`) and `MLState`.
//!
//! Used by `super::values`. Uses `super::{multi_array, values}`, `core_data::{collections,
//! string}`, `shared::{counted, object, properties, type_ids}`, `apple_objects::runtime`, and
//! `apple_system::mach`.
//!
//! Main parts, in order: `MLState` store, `register_providers_and_state`, `make_dictionary_provider`,
//! and provider/state Objective-C handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::multi_array::{make_multi_array_f32, read_ns_number};
use super::values::{feature_with_double, feature_with_multi_array, feature_with_string};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

fn state_store() -> &'static Mutex<HashMap<Id, HashMap<String, Id>>> {
    static STORE: OnceLock<Mutex<HashMap<Id, HashMap<String, Id>>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn register_providers_and_state() {
    let provider = define_class("MLDictionaryFeatureProvider", "NSObject", 8);
    methods(
        provider,
        &[
            ("initWithDictionary:error:", dict_provider_init as usize),
            ("dictionary", dict_provider_dictionary as usize),
            ("featureNames", dict_provider_names as usize),
            ("featureValueForName:", dict_provider_value as usize),
            ("objectForKeyedSubscript:", dict_provider_value as usize),
        ],
    );
    type_ids::bind_counted_class(provider);

    let batch = define_class("MLArrayBatchProvider", "NSObject", 8);
    methods(
        batch,
        &[
            ("initWithFeatureProviderArray:", batch_init_array as usize),
            ("initWithDictionary:error:", batch_init_dict as usize),
            ("array", batch_array as usize),
            ("count", batch_count as usize),
            ("featuresAtIndex:", batch_features_at as usize),
        ],
    );
    type_ids::bind_counted_class(batch);

    let state = define_class("MLState", "NSObject", 8);
    methods(
        state,
        &[("getMultiArrayForStateNamed:handler:", state_get_multi_array as usize)],
    );
    type_ids::bind_counted_class(state);
}

pub(super) fn make_dictionary_provider(pairs: &[(String, Id)]) -> Id {
    let entries: Vec<(Id, Id)> = pairs
        .iter()
        .map(|(name, feature)| (counted::autorelease(string::make(name)), *feature))
        .collect();
    let dictionary = counted::autorelease(collections::dictionary_from(&entries));
    let provider = runtime::alloc_instance(runtime::class_named("MLDictionaryFeatureProvider"));
    property_set_object(provider, "dictionary", dictionary);
    counted::autorelease(provider)
}

// ----- Providers & MLState -----

extern "C" fn dict_provider_init(this: Id, _: Sel, dictionary: Id, _error_out: *mut Id) -> Id {
    let mut converted = Vec::new();
    let feature_class = runtime::class_named("MLFeatureValue");
    for (key, value) in collections::dictionary_pairs(dictionary) {
        let is_feature = runtime::send(value, "isKindOfClass:", &[feature_class as Id]) != 0;
        let feature = if is_feature {
            value
        } else if runtime::send(value, "isKindOfClass:", &[runtime::class_named("NSString") as Id]) != 0 {
            feature_with_string(feature_class, 0, value)
        } else if runtime::send(value, "isKindOfClass:", &[runtime::class_named("MLMultiArray") as Id]) != 0 {
            feature_with_multi_array(feature_class, 0, value)
        } else {
            feature_with_double(feature_class, 0, read_ns_number(value))
        };
        converted.push((key, feature));
    }
    property_set_object(
        this,
        "dictionary",
        counted::autorelease(collections::dictionary_from(&converted)),
    );
    this
}

extern "C" fn dict_provider_dictionary(this: Id, _: Sel) -> Id {
    property_get(this, "dictionary").unwrap_or(0) as Id
}

extern "C" fn dict_provider_names(this: Id, _: Sel) -> Id {
    let dictionary = property_get(this, "dictionary").unwrap_or(0) as Id;
    let keys: Vec<Id> = collections::dictionary_pairs(dictionary)
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    counted::autorelease(extras::set_from(&keys))
}

extern "C" fn dict_provider_value(this: Id, _: Sel, name: Id) -> Id {
    let dictionary = property_get(this, "dictionary").unwrap_or(0) as Id;
    if dictionary == 0 || name == 0 {
        return 0;
    }
    runtime::send(dictionary, "objectForKey:", &[name])
}

extern "C" fn batch_init_array(this: Id, _: Sel, array: Id) -> Id {
    property_set_object(this, "array", array);
    this
}

extern "C" fn batch_init_dict(this: Id, _: Sel, dictionary: Id, error_out: *mut Id) -> Id {
    let pairs = collections::dictionary_pairs(dictionary);
    let row_count = pairs
        .first()
        .map(|(_, column)| collections::array_items(*column).len())
        .unwrap_or(0);
    let mut providers = Vec::with_capacity(row_count);
    for row in 0..row_count {
        let mut row_pairs = Vec::with_capacity(pairs.len());
        for &(key, column) in &pairs {
            let items = collections::array_items(column);
            if let Some(&cell) = items.get(row) {
                row_pairs.push((key, cell));
            }
        }
        let row_dict = counted::autorelease(collections::dictionary_from(&row_pairs));
        let provider = counted::autorelease(dict_provider_init(
            runtime::alloc_instance(runtime::class_named("MLDictionaryFeatureProvider")),
            0,
            row_dict,
            error_out,
        ));
        providers.push(provider);
    }
    property_set_object(this, "array", counted::autorelease(collections::array_from(&providers)));
    this
}

extern "C" fn batch_array(this: Id, _: Sel) -> Id {
    property_get(this, "array").unwrap_or(0) as Id
}

extern "C" fn batch_count(this: Id, _: Sel) -> isize {
    let array = property_get(this, "array").unwrap_or(0) as Id;
    collections::array_items(array).len() as isize
}

extern "C" fn batch_features_at(this: Id, _: Sel, index: isize) -> Id {
    let array = property_get(this, "array").unwrap_or(0) as Id;
    collections::array_items(array)
        .get(index.max(0) as usize)
        .copied()
        .unwrap_or(0)
}

extern "C" fn state_get_multi_array(this: Id, _: Sel, name: Id, handler: usize) {
    if handler == 0 || name == 0 {
        return;
    }
    let invoke = unsafe { (*(handler as *const BlockHeader)).invoke };
    if invoke == 0 {
        return;
    }
    let key = string::get(name);
    let array = {
        let mut store = state_store().lock().unwrap();
        let map = store.entry(this).or_default();
        *map.entry(key).or_insert_with(|| {
            let created = make_multi_array_f32(&[1], &[0.0]);
            counted::retain(created)
        })
    };
    let block: extern "C" fn(usize, Id) = unsafe { std::mem::transmute(invoke) };
    block(handler, array);
}
