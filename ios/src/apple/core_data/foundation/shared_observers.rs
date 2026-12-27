//! Shared KVO observers, `NSFileProviderService`, and legacy `NSObject` KVC methods.
//!
//! Defines `NSKeyValueSharedObservers`, `NSKeyValueSharedObserversSnapshot`, `NSFileProviderService`,
//! and legacy `NSObject` KVC and `NSURL` resource client methods.
//!
//! Used by `super::register`. Shared observers register KVO bindings in bulk onto any matching
//! instance via `-[NSObject setSharedObservers:]`. `NSFileProviderService` answers with a
//! cocoa service-unavailable error when asked for a connection.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, done_blocks, object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: observation entry struct and tables, `register`, shared-observer
//! methods, `NSFileProviderService`, and legacy `NSObject` KVC / URL-resource methods.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const FEATURE_UNSUPPORTED_ERROR: isize = 3328;
const SERVICE_NAME_KEY: &str = "fileProviderServiceName";

#[derive(Clone)]
struct SharedRegistration {
    observer: Id,
    key_path: String,
    options: usize,
    context: usize,
}

#[derive(Default)]
struct ObserverList {
    observable_class: Class,
    entries: Vec<SharedRegistration>,
}

fn observer_lists() -> &'static Mutex<HashMap<Id, ObserverList>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ObserverList>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn active_snapshots() -> &'static Mutex<HashMap<Id, Vec<SharedRegistration>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, Vec<SharedRegistration>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers shared KVO classes, `NSFileProviderService`, and legacy `NSObject` KVC methods.
pub(super) fn register() {
    let shared = define_class("NSKeyValueSharedObservers", "NSObject", INSTANCE_SIZE);
    methods(
        shared,
        &[
            ("initWithObservableClass:", shared_init as usize),
            (
                "addSharedObserver:forKey:options:context:",
                shared_add_observer as usize,
            ),
            ("snapshot", shared_snapshot as usize),
        ],
    );

    let snapshot = define_class("NSKeyValueSharedObserversSnapshot", "NSObject", INSTANCE_SIZE);
    methods(snapshot, &[("copyWithZone:", snapshot_copy as usize)]);

    let provider = define_class("NSFileProviderService", "NSObject", INSTANCE_SIZE);
    methods(
        provider,
        &[
            ("name", provider_name as usize),
            (
                "getFileProviderConnectionWithCompletionHandler:",
                provider_get_connection as usize,
            ),
        ],
    );

    let root = runtime::class_named("NSObject");
    if root != 0 {
        class_methods(
            root,
            &[
                ("useStoredAccessor", return_true as usize),
                (
                    "setKeys:triggerChangeNotificationsForDependentKey:",
                    set_dependent_keys as usize,
                ),
            ],
        );
        methods(
            root,
            &[
                ("setSharedObservers:", object_set_shared_observers as usize),
                ("storedValueForKey:", object_stored_value as usize),
                ("takeStoredValue:forKey:", object_take_value as usize),
                ("takeValue:forKey:", object_take_value as usize),
                ("takeValue:forKeyPath:", object_take_value_path as usize),
                ("takeValuesFromDictionary:", object_take_values_dict as usize),
                ("valuesForKeys:", object_values_for_keys as usize),
                ("handleQueryWithUnboundKey:", object_unbound_query as usize),
                ("handleTakeValue:forUnboundKey:", object_unbound_take as usize),
                ("unableToSetNilForKey:", object_unable_nil as usize),
                ("URL:resourceDataDidBecomeAvailable:", ignore_two as usize),
                ("URL:resourceDidFailLoadingWithReason:", ignore_two as usize),
                ("URLResourceDidCancelLoading:", ignore_one as usize),
                ("URLResourceDidFinishLoading:", ignore_one as usize),
            ],
        );
    }
}

extern "C" fn return_true(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn ignore_one(_this: Id, _: Sel, _first: Id) {}

extern "C" fn ignore_two(_this: Id, _: Sel, _first: Id, _second: Id) {}

// ----- NSKeyValueSharedObservers -----

extern "C" fn shared_init(this: Id, _: Sel, observable_class: Class) -> Id {
    let mut table = observer_lists().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.insert(
        this,
        ObserverList {
            observable_class,
            entries: Vec::new(),
        },
    );
    this
}

extern "C" fn shared_add_observer(this: Id, _: Sel, observer: Id, key: Id, options: usize, context: usize) {
    if observer == 0 || key == 0 {
        return;
    }
    let key_path = string::get(key);
    let mut table = observer_lists().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.entry(this).or_default().entries.push(SharedRegistration {
        observer,
        key_path,
        options,
        context,
    });
}

extern "C" fn shared_snapshot(this: Id, _: Sel) -> Id {
    let entries = observer_lists()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|list| list.entries.clone())
        .unwrap_or_default();
    let observable_class = observer_lists()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |list| list.observable_class);
    let snapshot = runtime::alloc_instance(runtime::class_named("NSKeyValueSharedObserversSnapshot"));
    observer_lists()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            snapshot,
            ObserverList {
                observable_class,
                entries,
            },
        );
    counted::autorelease(snapshot)
}

extern "C" fn snapshot_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn object_set_shared_observers(this: Id, _: Sel, snapshot: Id) {
    let previous = active_snapshots()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&this)
        .unwrap_or_default();
    for entry in previous {
        let key = string::hand_out(&entry.key_path);
        runtime::send(
            this,
            "removeObserver:forKeyPath:context:",
            &[entry.observer, key, entry.context],
        );
    }
    if snapshot == 0 {
        return;
    }
    let next_entries = observer_lists()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&snapshot)
        .map(|list| list.entries.clone())
        .unwrap_or_default();
    for entry in &next_entries {
        let key = string::hand_out(&entry.key_path);
        runtime::send(
            this,
            "addObserver:forKeyPath:options:context:",
            &[entry.observer, key, entry.options, entry.context],
        );
    }
    active_snapshots()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(this, next_entries);
}

// ----- NSFileProviderService -----

extern "C" fn provider_name(this: Id, _: Sel) -> Id {
    property_get(this, SERVICE_NAME_KEY).unwrap_or(0) as Id
}

extern "C" fn provider_get_connection(_this: Id, _: Sel, handler: usize) {
    let error = extras::error(
        "NSCocoaErrorDomain",
        FEATURE_UNSUPPORTED_ERROR,
        "No file provider service is available.",
    );
    done_blocks::tell_words(handler, [0, error, 0], vec![error]);
}

// ----- Legacy NSObject KVC -----

extern "C" fn set_dependent_keys(_class: Class, _: Sel, _keys: Id, _dependent: Id) {}

extern "C" fn object_stored_value(this: Id, _: Sel, key: Id) -> Id {
    runtime::send(this, "valueForKey:", &[key])
}

extern "C" fn object_take_value(this: Id, _: Sel, value: Id, key: Id) {
    runtime::send(this, "setValue:forKey:", &[value, key]);
}

extern "C" fn object_take_value_path(this: Id, _: Sel, value: Id, key_path: Id) {
    runtime::send(this, "setValue:forKeyPath:", &[value, key_path]);
}

extern "C" fn object_take_values_dict(this: Id, _: Sel, dictionary: Id) {
    runtime::send(this, "setValuesForKeysWithDictionary:", &[dictionary]);
}

extern "C" fn object_values_for_keys(this: Id, _: Sel, keys: Id) -> Id {
    runtime::send(this, "dictionaryWithValuesForKeys:", &[keys])
}

extern "C" fn object_unbound_query(this: Id, _: Sel, key: Id) -> Id {
    runtime::send(this, "valueForUndefinedKey:", &[key])
}

extern "C" fn object_unbound_take(this: Id, _: Sel, value: Id, key: Id) {
    runtime::send(this, "setValue:forUndefinedKey:", &[value, key]);
}

extern "C" fn object_unable_nil(this: Id, _: Sel, key: Id) {
    runtime::send(this, "setNilValueForKey:", &[key]);
}

/// Allocates an `NSFileProviderService` with `name` (unused when no provider exists).
#[allow(dead_code)]
pub(super) fn make_service(name: &str) -> Id {
    let service = runtime::alloc_instance(runtime::class_named("NSFileProviderService"));
    let label = string::make(name);
    property_set_object(service, SERVICE_NAME_KEY, label);
    counted::release(label);
    counted::autorelease(service)
}

#[allow(dead_code)]
fn empty_array() -> Id {
    collections::array_from(&[])
}
