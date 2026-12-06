//! CoreFoundation `CFPlugIn` and `CFPlugInInstance` factory, type, and interface registries.
//!
//! Used by `super::register` at startup to expose all 20 `CFPlugIn*` functions so frameworks
//! and audio/media components can register factories, associate plug-in types, allocate
//! plug-in instances, and query interface function tables.
//!
//! Uses `super::urls`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, object, type_ids}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: state types and global registry tables, `register`, cleanup helpers,
//! and all 20 `CFPlugIn*` / `CFPlugInInstance*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::urls::file_path_of;
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::{self, Registry};

const OBJECT_INSTANCE_SIZE: usize = 8;

struct PlugInState {
    bundle: Id,
    load_on_demand: bool,
}

struct PlugInInstanceState {
    factory_name: Id,
    instance_data: Box<[u8]>,
    deallocate: Option<extern "C" fn(*mut u8)>,
    get_interface: Option<extern "C" fn(Id, Id, *mut usize) -> bool>,
}

#[derive(Clone)]
struct FactoryRecord {
    function: Option<extern "C" fn(usize, Id) -> usize>,
    plugin: Id,
    function_name: Option<String>,
    instance_count: usize,
}

static PLUGIN_CLASS: OnceLock<Class> = OnceLock::new();
static PLUGIN_TYPE_ID: OnceLock<usize> = OnceLock::new();
static INSTANCE_CLASS: OnceLock<Class> = OnceLock::new();
static INSTANCE_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn plugins() -> &'static Mutex<HashMap<Id, PlugInState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, PlugInState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn instances() -> &'static Mutex<HashMap<Id, PlugInInstanceState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, PlugInInstanceState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn factories() -> &'static Mutex<HashMap<String, FactoryRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<String, FactoryRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn type_factories() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static TABLE: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `__CFPlugIn`, `__CFPlugInInstance`, and all 20 `CFPlugIn*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let plugin_class = object::define_class("__CFPlugIn", "NSObject", OBJECT_INSTANCE_SIZE);
    let plugin_type_id = type_ids::bind_counted_class(plugin_class);
    PLUGIN_CLASS.set(plugin_class).ok();
    PLUGIN_TYPE_ID.set(plugin_type_id).ok();

    let instance_class = object::define_class("__CFPlugInInstance", "NSObject", OBJECT_INSTANCE_SIZE);
    let instance_type_id = type_ids::bind_counted_class(instance_class);
    INSTANCE_CLASS.set(instance_class).ok();
    INSTANCE_TYPE_ID.set(instance_type_id).ok();

    registry.function(
        "CFPlugInAddInstanceForFactory",
        cf_plugin_add_instance_for_factory as usize,
    );
    registry.function("CFPlugInCreate", cf_plugin_create as usize);
    registry.function(
        "CFPlugInFindFactoriesForPlugInType",
        cf_plugin_find_factories_for_type as usize,
    );
    registry.function(
        "CFPlugInFindFactoriesForPlugInTypeInPlugIn",
        cf_plugin_find_factories_for_type_in_plugin as usize,
    );
    registry.function("CFPlugInGetBundle", cf_plugin_get_bundle as usize);
    registry.function("CFPlugInGetTypeID", cf_plugin_get_type_id as usize);
    registry.function("CFPlugInInstanceCreate", cf_plugin_instance_create as usize);
    registry.function(
        "CFPlugInInstanceCreateWithInstanceDataSize",
        cf_plugin_instance_create_with_size as usize,
    );
    registry.function(
        "CFPlugInInstanceGetFactoryName",
        cf_plugin_instance_get_factory_name as usize,
    );
    registry.function(
        "CFPlugInInstanceGetInstanceData",
        cf_plugin_instance_get_instance_data as usize,
    );
    registry.function(
        "CFPlugInInstanceGetInterfaceFunctionTable",
        cf_plugin_instance_get_interface_table as usize,
    );
    registry.function("CFPlugInInstanceGetTypeID", cf_plugin_instance_get_type_id as usize);
    registry.function("CFPlugInIsLoadOnDemand", cf_plugin_is_load_on_demand as usize);
    registry.function(
        "CFPlugInRegisterFactoryFunction",
        cf_plugin_register_factory_function as usize,
    );
    registry.function(
        "CFPlugInRegisterFactoryFunctionByName",
        cf_plugin_register_factory_function_by_name as usize,
    );
    registry.function("CFPlugInRegisterPlugInType", cf_plugin_register_type as usize);
    registry.function(
        "CFPlugInRemoveInstanceForFactory",
        cf_plugin_remove_instance_for_factory as usize,
    );
    registry.function("CFPlugInSetLoadOnDemand", cf_plugin_set_load_on_demand as usize);
    registry.function("CFPlugInUnregisterFactory", cf_plugin_unregister_factory as usize);
    registry.function("CFPlugInUnregisterPlugInType", cf_plugin_unregister_type as usize);
}

fn uuid_key(uuid: Id) -> Option<String> {
    if uuid == 0 {
        return None;
    }
    let text = runtime::send(uuid, "UUIDString", &[]);
    (text != 0).then(|| string::get(text))
}

fn clean_up_plugin(object_id: Id) {
    let removed = plugins()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.bundle != 0 {
            counted::release(state.bundle);
        }
    }
    runtime::object_finished(object_id);
}

fn clean_up_instance(object_id: Id) {
    let removed = instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(mut state) = removed {
        if let Some(deallocate) = state.deallocate {
            deallocate(state.instance_data.as_mut_ptr());
        }
        if state.factory_name != 0 {
            counted::release(state.factory_name);
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn cf_plugin_get_type_id() -> usize {
    *PLUGIN_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_plugin_instance_get_type_id() -> usize {
    *INSTANCE_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_plugin_create(_allocator: usize, plugin_url: Id) -> Id {
    let Some(&class) = PLUGIN_CLASS.get() else {
        return 0;
    };
    let Some(path) = file_path_of(plugin_url) else {
        return 0;
    };
    let bundle = runtime::send(
        runtime::class_named("NSBundle"),
        "bundleWithPath:",
        &[string::make(&path)],
    );
    if bundle == 0 {
        return 0;
    }
    counted::retain(bundle);
    let object_id = runtime::alloc_instance(class);
    plugins()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            PlugInState {
                bundle,
                load_on_demand: true,
            },
        );
    counted::track(object_id, clean_up_plugin);
    object_id
}

extern "C" fn cf_plugin_get_bundle(plugin: Id) -> Id {
    plugins()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&plugin)
        .map_or(plugin, |state| state.bundle)
}

extern "C" fn cf_plugin_is_load_on_demand(plugin: Id) -> bool {
    plugins()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&plugin)
        .is_some_and(|state| state.load_on_demand)
}

extern "C" fn cf_plugin_set_load_on_demand(plugin: Id, flag: bool) {
    if let Some(state) = plugins()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&plugin)
    {
        state.load_on_demand = flag;
    }
}

extern "C" fn cf_plugin_register_factory_function(
    factory_uuid: Id,
    function: Option<extern "C" fn(usize, Id) -> usize>,
) -> bool {
    let Some(key) = uuid_key(factory_uuid) else {
        return false;
    };
    factories()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            key,
            FactoryRecord {
                function,
                plugin: 0,
                function_name: None,
                instance_count: 0,
            },
        );
    true
}

extern "C" fn cf_plugin_register_factory_function_by_name(factory_uuid: Id, plugin: Id, function_name: Id) -> bool {
    let Some(key) = uuid_key(factory_uuid) else {
        return false;
    };
    let name = (function_name != 0).then(|| string::get(function_name));
    factories()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            key,
            FactoryRecord {
                function: None,
                plugin,
                function_name: name,
                instance_count: 0,
            },
        );
    true
}

extern "C" fn cf_plugin_unregister_factory(factory_uuid: Id) -> bool {
    let Some(key) = uuid_key(factory_uuid) else {
        return false;
    };
    let removed = factories()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&key)
        .is_some();
    for list in type_factories()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .values_mut()
    {
        list.retain(|entry| entry != &key);
    }
    removed
}

extern "C" fn cf_plugin_register_type(factory_uuid: Id, type_uuid: Id) -> bool {
    let (Some(factory_key), Some(type_key)) = (uuid_key(factory_uuid), uuid_key(type_uuid)) else {
        return false;
    };
    let mut table = type_factories().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let list = table.entry(type_key).or_default();
    if !list.contains(&factory_key) {
        list.push(factory_key);
    }
    true
}

extern "C" fn cf_plugin_unregister_type(factory_uuid: Id, type_uuid: Id) -> bool {
    let (Some(factory_key), Some(type_key)) = (uuid_key(factory_uuid), uuid_key(type_uuid)) else {
        return false;
    };
    let mut table = type_factories().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(list) = table.get_mut(&type_key) {
        let before = list.len();
        list.retain(|entry| entry != &factory_key);
        return list.len() != before;
    }
    false
}

extern "C" fn cf_plugin_find_factories_for_type(type_uuid: Id) -> Id {
    let Some(type_key) = uuid_key(type_uuid) else {
        return collections::array_from(&[]);
    };
    let keys = type_factories()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&type_key)
        .cloned()
        .unwrap_or_default();
    let uuids: Vec<Id> = keys
        .iter()
        .filter_map(|key| {
            let uuid = extras::uuid_from_string(key);
            (uuid != 0).then_some(uuid)
        })
        .collect();
    collections::array_from(&uuids)
}

extern "C" fn cf_plugin_find_factories_for_type_in_plugin(type_uuid: Id, plugin: Id) -> Id {
    let Some(type_key) = uuid_key(type_uuid) else {
        return collections::array_from(&[]);
    };
    let keys = type_factories()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&type_key)
        .cloned()
        .unwrap_or_default();
    let factory_table = factories().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let uuids: Vec<Id> = keys
        .iter()
        .filter(|key| factory_table.get(*key).is_some_and(|record| record.plugin == plugin))
        .filter_map(|key| {
            let uuid = extras::uuid_from_string(key);
            (uuid != 0).then_some(uuid)
        })
        .collect();
    collections::array_from(&uuids)
}

extern "C" fn cf_plugin_add_instance_for_factory(factory_uuid: Id) {
    let Some(key) = uuid_key(factory_uuid) else {
        return;
    };
    if let Some(record) = factories()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&key)
    {
        record.instance_count += 1;
    }
}

extern "C" fn cf_plugin_remove_instance_for_factory(factory_uuid: Id) {
    let Some(key) = uuid_key(factory_uuid) else {
        return;
    };
    if let Some(record) = factories()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&key)
    {
        record.instance_count = record.instance_count.saturating_sub(1);
    }
}

extern "C" fn cf_plugin_instance_create(allocator: usize, factory_uuid: Id, type_uuid: Id) -> usize {
    let Some(key) = uuid_key(factory_uuid) else {
        return 0;
    };
    let record = factories()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .cloned();
    let Some(record) = record else {
        return 0;
    };
    if let Some(function) = record.function {
        return function(allocator, type_uuid);
    }
    if let Some(name) = record.function_name {
        if let Some((address, _)) = symbols::lookup(&name) {
            let function: extern "C" fn(usize, Id) -> usize = unsafe { std::mem::transmute(address) };
            return function(allocator, type_uuid);
        }
    }
    0
}

extern "C" fn cf_plugin_instance_create_with_size(
    _allocator: usize,
    instance_data_size: isize,
    deallocate: Option<extern "C" fn(*mut u8)>,
    factory_name: Id,
    get_interface: Option<extern "C" fn(Id, Id, *mut usize) -> bool>,
) -> Id {
    let Some(&class) = INSTANCE_CLASS.get() else {
        return 0;
    };
    let name_copy = if factory_name == 0 {
        0
    } else {
        string::make(&string::get(factory_name))
    };
    let data = vec![0u8; instance_data_size.max(0) as usize].into_boxed_slice();
    let object_id = runtime::alloc_instance(class);
    instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            PlugInInstanceState {
                factory_name: name_copy,
                instance_data: data,
                deallocate,
                get_interface,
            },
        );
    counted::track(object_id, clean_up_instance);
    object_id
}

extern "C" fn cf_plugin_instance_get_factory_name(instance: Id) -> Id {
    instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&instance)
        .map_or(0, |state| state.factory_name)
}

extern "C" fn cf_plugin_instance_get_instance_data(instance: Id) -> *mut u8 {
    instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&instance)
        .map_or(std::ptr::null_mut(), |state| state.instance_data.as_mut_ptr())
}

extern "C" fn cf_plugin_instance_get_interface_table(
    instance: Id,
    interface_name: Id,
    function_table: *mut usize,
) -> bool {
    let callback = instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&instance)
        .and_then(|state| state.get_interface);
    match callback {
        Some(get_interface) => get_interface(instance, interface_name, function_table),
        None => false,
    }
}
