//! SystemConfiguration `SCNetworkProtocol`, `SCNetworkService`, and `SCNetworkSet` functions.
//!
//! Used by `super::register`. Owns network protocols, services, and sets within each
//! `SCPreferences` session so releasing a session or individual object cleans up its records.
//!
//! Uses `super::{next_identifier, CLASSES}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: preferences session and record tables, cleanup hooks, `register`,
//! `make_preferences`, and the protocol/service/set C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::{next_identifier, CLASSES};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

struct ProtocolRecord {
    protocol_type: String,
    enabled: bool,
    configuration: Id,
}

impl Drop for ProtocolRecord {
    fn drop(&mut self) {
        counted::release(self.configuration);
    }
}

struct ServiceRecord {
    preferences: Id,
    service_id: String,
    name: String,
    enabled: bool,
    interface: Id,
    protocols: HashMap<String, Id>,
}

impl Drop for ServiceRecord {
    fn drop(&mut self) {
        counted::release(self.interface);
        for &protocol in self.protocols.values() {
            counted::release(protocol);
        }
    }
}

struct SetRecord {
    preferences: Id,
    set_id: String,
    name: String,
    services: Vec<Id>,
    service_order: Vec<String>,
}

impl Drop for SetRecord {
    fn drop(&mut self) {
        for &service in &self.services {
            counted::release(service);
        }
    }
}

#[derive(Default)]
struct PreferencesSession {
    services: Vec<Id>,
    sets: Vec<Id>,
    current_set: Id,
}

impl Drop for PreferencesSession {
    fn drop(&mut self) {
        let services_to_release = std::mem::take(&mut self.services);
        let sets_to_release = std::mem::take(&mut self.sets);
        let current = std::mem::replace(&mut self.current_set, 0);
        counted::release(current);
        for set in sets_to_release {
            counted::release(set);
        }
        for service in services_to_release {
            counted::release(service);
        }
    }
}

fn sessions() -> &'static Mutex<HashMap<Id, PreferencesSession>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, PreferencesSession>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn protocols() -> &'static Mutex<HashMap<Id, ProtocolRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ProtocolRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn services() -> &'static Mutex<HashMap<Id, ServiceRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ServiceRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn sets() -> &'static Mutex<HashMap<Id, SetRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, SetRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn clean_up_preferences(object: Id) {
    let removed = sessions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    drop(removed);
    runtime::object_finished(object);
}

fn clean_up_protocol(object: Id) {
    let removed = protocols()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    drop(removed);
    runtime::object_finished(object);
}

fn clean_up_service(object: Id) {
    let removed = services()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    drop(removed);
    runtime::object_finished(object);
}

fn clean_up_set(object: Id) {
    let removed = sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    drop(removed);
    runtime::object_finished(object);
}

/// Allocates a tracked `SCPreferences` session that owns its services and sets.
pub(super) fn make_preferences(class: Class) -> Id {
    let object = runtime::alloc_instance(class);
    counted::track(object, clean_up_preferences);
    sessions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object, PreferencesSession::default());
    object
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("SCNetworkProtocolGetConfiguration", protocol_get_config as usize);
    registry.function("SCNetworkProtocolSetConfiguration", protocol_set_config as usize);
    registry.function("SCNetworkProtocolGetEnabled", protocol_get_enabled as usize);
    registry.function("SCNetworkProtocolSetEnabled", protocol_set_enabled as usize);
    registry.function("SCNetworkProtocolGetProtocolType", protocol_get_type as usize);

    registry.function("SCNetworkServiceCreate", service_create as usize);
    registry.function("SCNetworkServiceCopy", service_copy as usize);
    registry.function("SCNetworkServiceRemove", service_remove as usize);
    registry.function("SCNetworkServiceGetServiceID", service_get_id as usize);
    registry.function("SCNetworkServiceGetName", service_get_name as usize);
    registry.function("SCNetworkServiceSetName", service_set_name as usize);
    registry.function("SCNetworkServiceGetEnabled", service_get_enabled as usize);
    registry.function("SCNetworkServiceSetEnabled", service_set_enabled as usize);
    registry.function("SCNetworkServiceGetInterface", service_get_interface as usize);
    registry.function("SCNetworkServiceAddProtocolType", service_add_protocol as usize);
    registry.function("SCNetworkServiceRemoveProtocolType", service_remove_protocol as usize);
    registry.function("SCNetworkServiceCopyProtocol", service_copy_protocol as usize);
    registry.function("SCNetworkServiceCopyProtocols", service_copy_protocols as usize);
    registry.function(
        "SCNetworkServiceEstablishDefaultConfiguration",
        service_default_config as usize,
    );

    registry.function("SCNetworkSetCreate", set_create as usize);
    registry.function("SCNetworkSetCopy", set_copy as usize);
    registry.function("SCNetworkSetCopyCurrent", set_copy_current as usize);
    registry.function("SCNetworkSetSetCurrent", set_set_current as usize);
    registry.function("SCNetworkSetRemove", set_remove as usize);
    registry.function("SCNetworkSetGetSetID", set_get_id as usize);
    registry.function("SCNetworkSetGetName", set_get_name as usize);
    registry.function("SCNetworkSetSetName", set_set_name as usize);
    registry.function("SCNetworkSetAddService", set_add_service as usize);
    registry.function("SCNetworkSetRemoveService", set_remove_service as usize);
    registry.function("SCNetworkSetCopyServices", set_copy_services as usize);
    registry.function("SCNetworkSetContainsInterface", set_contains_interface as usize);
    registry.function("SCNetworkSetGetServiceOrder", set_get_order as usize);
    registry.function("SCNetworkSetSetServiceOrder", set_set_order as usize);
}

// ----- SCNetworkProtocol, SCNetworkService, SCNetworkSet -----

extern "C" fn protocol_get_config(protocol: Id) -> Id {
    protocols()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&protocol)
        .map_or(0, |record| record.configuration)
}

extern "C" fn protocol_set_config(protocol: Id, config: Id) -> bool {
    let mut table = protocols().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&protocol) else {
        return false;
    };
    counted::keep(config);
    let old = std::mem::replace(&mut record.configuration, config);
    drop(table);
    counted::release(old);
    true
}

extern "C" fn protocol_get_enabled(protocol: Id) -> bool {
    protocols()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&protocol)
        .is_some_and(|record| record.enabled)
}

extern "C" fn protocol_set_enabled(protocol: Id, enabled: bool) -> bool {
    let mut table = protocols().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&protocol) else {
        return false;
    };
    record.enabled = enabled;
    true
}

extern "C" fn protocol_get_type(protocol: Id) -> Id {
    protocols()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&protocol)
        .map_or(0, |record| string::hand_out(&record.protocol_type))
}

extern "C" fn service_create(prefs: Id, interface: Id) -> Id {
    let Some(classes) = CLASSES.get() else {
        return 0;
    };
    let object = runtime::alloc_instance(classes.service);
    counted::track(object, clean_up_service);
    counted::keep(interface);
    services()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object,
            ServiceRecord {
                preferences: prefs,
                service_id: next_identifier("service"),
                name: String::new(),
                enabled: true,
                interface,
                protocols: HashMap::new(),
            },
        );
    if prefs != 0 {
        let mut table = sessions().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = table.entry(prefs).or_default();
        counted::keep(object);
        session.services.push(object);
    }
    object
}

extern "C" fn service_copy(prefs: Id, service_id: Id) -> Id {
    let wanted = string::get(service_id);
    let candidates: Vec<Id> = sessions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&prefs)
        .map(|session| session.services.clone())
        .unwrap_or_default();
    let table = services().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    candidates
        .into_iter()
        .find(|id| table.get(id).is_some_and(|record| record.service_id == wanted))
        .map_or(0, counted::retain)
}

extern "C" fn service_remove(service: Id) -> bool {
    let prefs = services()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&service)
        .map(|record| record.preferences)
        .unwrap_or(0);
    if prefs == 0 {
        return false;
    }
    let removed = {
        let mut table = sessions().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(session) = table.get_mut(&prefs) {
            let before = session.services.len();
            session.services.retain(|&item| item != service);
            session.services.len() < before
        } else {
            false
        }
    };
    if removed {
        counted::release(service);
    }
    removed
}

extern "C" fn service_get_id(service: Id) -> Id {
    services()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&service)
        .map_or(0, |record| string::hand_out(&record.service_id))
}

extern "C" fn service_get_name(service: Id) -> Id {
    services()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&service)
        .filter(|record| !record.name.is_empty())
        .map_or(0, |record| string::hand_out(&record.name))
}

extern "C" fn service_set_name(service: Id, name: Id) -> bool {
    let mut table = services().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&service) else {
        return false;
    };
    record.name = string::get(name);
    true
}

extern "C" fn service_get_enabled(service: Id) -> bool {
    services()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&service)
        .is_some_and(|record| record.enabled)
}

extern "C" fn service_set_enabled(service: Id, enabled: bool) -> bool {
    let mut table = services().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&service) else {
        return false;
    };
    record.enabled = enabled;
    true
}

extern "C" fn service_get_interface(service: Id) -> Id {
    services()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&service)
        .map_or(0, |record| record.interface)
}

extern "C" fn service_add_protocol(service: Id, protocol_type: Id) -> bool {
    let Some(classes) = CLASSES.get() else {
        return false;
    };
    let kind = string::get(protocol_type);
    let protocol = runtime::alloc_instance(classes.protocol);
    counted::track(protocol, clean_up_protocol);
    protocols()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            protocol,
            ProtocolRecord {
                protocol_type: kind.clone(),
                enabled: true,
                configuration: 0,
            },
        );
    let previous = {
        let mut table = services().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(record) = table.get_mut(&service) else {
            drop(table);
            counted::release(protocol);
            return false;
        };
        record.protocols.insert(kind, protocol)
    };
    if let Some(old) = previous {
        counted::release(old);
    }
    true
}

extern "C" fn service_remove_protocol(service: Id, protocol_type: Id) -> bool {
    let kind = string::get(protocol_type);
    let removed = {
        let mut table = services().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(record) = table.get_mut(&service) else {
            return false;
        };
        record.protocols.remove(&kind)
    };
    if let Some(old) = removed {
        counted::release(old);
        true
    } else {
        false
    }
}

extern "C" fn service_copy_protocol(service: Id, protocol_type: Id) -> Id {
    let kind = string::get(protocol_type);
    services()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&service)
        .and_then(|record| record.protocols.get(&kind).copied())
        .map_or(0, counted::retain)
}

extern "C" fn service_copy_protocols(service: Id) -> Id {
    let list: Vec<Id> = services()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&service)
        .map(|record| record.protocols.values().copied().collect())
        .unwrap_or_default();
    collections::array_from(&list)
}

extern "C" fn service_default_config(service: Id) -> bool {
    service_add_protocol(service, string::hand_out("IPv4"))
}

extern "C" fn set_create(prefs: Id) -> Id {
    let Some(classes) = CLASSES.get() else {
        return 0;
    };
    let object = runtime::alloc_instance(classes.set);
    counted::track(object, clean_up_set);
    sets().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(
        object,
        SetRecord {
            preferences: prefs,
            set_id: next_identifier("set"),
            name: String::from("Automatic"),
            services: Vec::new(),
            service_order: Vec::new(),
        },
    );
    if prefs != 0 {
        let mut table = sessions().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = table.entry(prefs).or_default();
        counted::keep(object);
        session.sets.push(object);
    }
    object
}

extern "C" fn set_copy(prefs: Id, set_id: Id) -> Id {
    let wanted = string::get(set_id);
    let candidates: Vec<Id> = sessions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&prefs)
        .map(|session| session.sets.clone())
        .unwrap_or_default();
    let table = sets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    candidates
        .into_iter()
        .find(|id| table.get(id).is_some_and(|record| record.set_id == wanted))
        .map_or(0, counted::retain)
}

extern "C" fn set_copy_current(prefs: Id) -> Id {
    let existing = sessions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&prefs)
        .map_or(0, |session| session.current_set);
    if existing != 0 {
        return counted::retain(existing);
    }
    let created = set_create(prefs);
    if created != 0 && prefs != 0 {
        let mut table = sessions().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = table.entry(prefs).or_default();
        counted::keep(created);
        session.current_set = created;
    }
    created
}

extern "C" fn set_set_current(set: Id) -> bool {
    let prefs = sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .map(|record| record.preferences)
        .unwrap_or(0);
    if prefs == 0 {
        return false;
    }
    let old = {
        let mut table = sessions().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = table.entry(prefs).or_default();
        counted::keep(set);
        std::mem::replace(&mut session.current_set, set)
    };
    counted::release(old);
    true
}

extern "C" fn set_remove(set: Id) -> bool {
    let prefs = sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .map(|record| record.preferences)
        .unwrap_or(0);
    if prefs == 0 {
        return false;
    }
    let (removed, old_current) = {
        let mut table = sessions().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(session) = table.get_mut(&prefs) {
            let before = session.sets.len();
            session.sets.retain(|&item| item != set);
            let cleared = if session.current_set == set {
                std::mem::replace(&mut session.current_set, 0)
            } else {
                0
            };
            (session.sets.len() < before, cleared)
        } else {
            (false, 0)
        }
    };
    if old_current != 0 {
        counted::release(old_current);
    }
    if removed {
        counted::release(set);
    }
    removed
}

extern "C" fn set_get_id(set: Id) -> Id {
    sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .map_or(0, |record| string::hand_out(&record.set_id))
}

extern "C" fn set_get_name(set: Id) -> Id {
    sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .map_or(0, |record| string::hand_out(&record.name))
}

extern "C" fn set_set_name(set: Id, name: Id) -> bool {
    let mut table = sets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&set) else {
        return false;
    };
    record.name = string::get(name);
    true
}

extern "C" fn set_add_service(set: Id, service: Id) -> bool {
    let mut table = sets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&set) else {
        return false;
    };
    if !record.services.contains(&service) {
        counted::keep(service);
        record.services.push(service);
    }
    true
}

extern "C" fn set_remove_service(set: Id, service: Id) -> bool {
    let removed = {
        let mut table = sets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(record) = table.get_mut(&set) else {
            return false;
        };
        let before = record.services.len();
        record.services.retain(|&item| item != service);
        record.services.len() < before
    };
    if removed {
        counted::release(service);
    }
    removed
}

extern "C" fn set_copy_services(set: Id) -> Id {
    let items = sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .map(|record| record.services.clone())
        .unwrap_or_default();
    collections::array_from(&items)
}

extern "C" fn set_contains_interface(set: Id, interface: Id) -> bool {
    let service_ids = sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .map(|record| record.services.clone())
        .unwrap_or_default();
    let table = services().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    service_ids
        .iter()
        .any(|id| table.get(id).is_some_and(|record| record.interface == interface))
}

extern "C" fn set_get_order(set: Id) -> Id {
    let items: Vec<Id> = sets()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .map(|record| record.service_order.iter().map(|item| string::hand_out(item)).collect())
        .unwrap_or_default();
    collections::array_from(&items)
}

extern "C" fn set_set_order(set: Id, order: Id) -> bool {
    let mut table = sets().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&set) else {
        return false;
    };
    record.service_order = if order == 0 {
        Vec::new()
    } else {
        collections::array_items(order).into_iter().map(string::get).collect()
    };
    true
}
