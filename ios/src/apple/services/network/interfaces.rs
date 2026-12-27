//! Network framework interfaces (`nw_interface_t`) and Bonjour advertise descriptors.
//!
//! Used by `super::register` and sibling modules (`endpoints`, `parameters`, `path_monitor`,
//! `listeners`, `connection_io`) to expose synthetic device interfaces (`en0` Wi-Fi and `lo0`
//! loopback) and listener Bonjour advertisement descriptors.
//!
//! Uses `super::support`, `crate::apple::services::services`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: interface type and index constants, state types and tables, `register`,
//! internal constructors and snapshots, and exported `nw_interface_*` / `nw_advertise_descriptor_*`
//! C entry points.

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::{Mutex, OnceLock};

use super::support::{define_network_class, read_cstring};
use crate::apple::services::services::{INTERFACE_INDEX, INTERFACE_NAME};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

/// `nw_interface_type_t` values matching `<Network/interface.h>`.
pub(super) const INTERFACE_TYPE_OTHER: i32 = 0;
pub(super) const INTERFACE_TYPE_WIFI: i32 = 1;
pub(super) const INTERFACE_TYPE_LOOPBACK: i32 = 4;

/// Synthetic interface indices matching `services.rs` (`en0` = 1) and `interfaces.rs` (`lo0` = 2).
pub(super) const WIFI_INTERFACE_INDEX: u32 = INTERFACE_INDEX as u32;
pub(super) const LOOPBACK_INTERFACE_INDEX: u32 = INTERFACE_INDEX as u32 + 1;
pub(super) const LOOPBACK_INTERFACE_NAME: &str = "lo0";

#[derive(Clone)]
pub(super) struct InterfaceRecord {
    pub(super) index: u32,
    pub(super) name: CString,
    pub(super) interface_type: i32,
}

#[derive(Clone)]
pub(super) struct AdvertiseDescriptorSnapshot {
    pub(super) name: String,
    pub(super) service_type: String,
    pub(super) domain: String,
    pub(super) text_record: Vec<u8>,
}

static INTERFACE_CLASS: OnceLock<Class> = OnceLock::new();
static ADVERTISE_DESCRIPTOR_CLASS: OnceLock<Class> = OnceLock::new();

fn interfaces() -> &'static Mutex<HashMap<Id, InterfaceRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, InterfaceRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn advertise_descriptors() -> &'static Mutex<HashMap<Id, AdvertiseDescriptorSnapshot>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, AdvertiseDescriptorSnapshot>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all 5 `nw_interface_*` and 2 `nw_advertise_descriptor_*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    INTERFACE_CLASS.set(define_network_class("OS_nw_interface")).ok();
    ADVERTISE_DESCRIPTOR_CLASS
        .set(define_network_class("OS_nw_advertise_descriptor"))
        .ok();

    registry.function("nw_interface_create_with_index", interface_create_with_index as usize);
    registry.function("nw_interface_create_with_name", interface_create_with_name as usize);
    registry.function("nw_interface_get_type", interface_get_type as usize);
    registry.function("nw_interface_get_name", interface_get_name as usize);
    registry.function("nw_interface_get_index", interface_get_index as usize);

    registry.function(
        "nw_advertise_descriptor_create_bonjour_service",
        advertise_descriptor_create_bonjour_service as usize,
    );
    registry.function(
        "nw_advertise_descriptor_create_application_service",
        advertise_descriptor_create_application_service as usize,
    );
    registry.function(
        "nw_advertise_descriptor_set_txt_record",
        advertise_descriptor_set_text_record as usize,
    );
}

/// Allocates a `+1` retained `nw_interface_t` for the synthetic Wi-Fi (`en0`) interface.
pub(super) fn create_wifi_interface() -> Id {
    allocate_interface(WIFI_INTERFACE_INDEX, INTERFACE_NAME, INTERFACE_TYPE_WIFI)
}

/// Allocates a `+1` retained `nw_interface_t` for the loopback (`lo0`) interface.
pub(super) fn create_loopback_interface() -> Id {
    allocate_interface(
        LOOPBACK_INTERFACE_INDEX,
        LOOPBACK_INTERFACE_NAME,
        INTERFACE_TYPE_LOOPBACK,
    )
}

/// Returns a copy of an interface's metadata if `interface` is a known `nw_interface_t`.
pub(super) fn interface_snapshot(interface: Id) -> Option<InterfaceRecord> {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&interface)
        .cloned()
}

/// Returns a cloned snapshot of a Bonjour advertise descriptor, if valid.
pub(super) fn advertise_descriptor_snapshot(descriptor: Id) -> Option<AdvertiseDescriptorSnapshot> {
    advertise_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&descriptor)
        .cloned()
}

pub(super) fn allocate_interface(index: u32, name: &str, interface_type: i32) -> Id {
    let Some(&class) = INTERFACE_CLASS.get() else {
        return 0;
    };
    let Ok(name_text) = CString::new(name) else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            InterfaceRecord {
                index,
                name: name_text,
                interface_type,
            },
        );
    counted::track(object_id, clean_up_interface);
    object_id
}

fn clean_up_interface(object_id: Id) {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

fn clean_up_advertise_descriptor(object_id: Id) {
    advertise_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

extern "C" fn interface_create_with_index(index: u32) -> Id {
    match index {
        WIFI_INTERFACE_INDEX => create_wifi_interface(),
        LOOPBACK_INTERFACE_INDEX => create_loopback_interface(),
        _ => 0,
    }
}

extern "C" fn interface_create_with_name(name: *const libc::c_char) -> Id {
    let Some(name_text) = read_cstring(name) else {
        return 0;
    };
    match name_text.as_str() {
        INTERFACE_NAME => create_wifi_interface(),
        LOOPBACK_INTERFACE_NAME => create_loopback_interface(),
        _ => 0,
    }
}

extern "C" fn interface_get_type(interface: Id) -> i32 {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&interface)
        .map_or(INTERFACE_TYPE_OTHER, |record| record.interface_type)
}

extern "C" fn interface_get_name(interface: Id) -> *const libc::c_char {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&interface)
        .map_or(std::ptr::null(), |record| record.name.as_ptr())
}

extern "C" fn interface_get_index(interface: Id) -> u32 {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&interface)
        .map_or(0, |record| record.index)
}

extern "C" fn advertise_descriptor_create_bonjour_service(
    name: *const libc::c_char,
    service_type: *const libc::c_char,
    domain: *const libc::c_char,
) -> Id {
    let Some(type_text) = read_cstring(service_type) else {
        return 0;
    };
    if type_text.is_empty() {
        return 0;
    }
    let name_text = read_cstring(name)
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "iPhone".to_string());
    let domain_text = read_cstring(domain)
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "local.".to_string());
    let Some(&class) = ADVERTISE_DESCRIPTOR_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    advertise_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            AdvertiseDescriptorSnapshot {
                name: name_text,
                service_type: type_text,
                domain: domain_text,
                text_record: Vec::new(),
            },
        );
    counted::track(object_id, clean_up_advertise_descriptor);
    object_id
}

extern "C" fn advertise_descriptor_create_application_service(application_service: *const libc::c_char) -> Id {
    let Some(name_text) = read_cstring(application_service) else {
        return 0;
    };
    if name_text.is_empty() {
        return 0;
    }
    let Some(&class) = ADVERTISE_DESCRIPTOR_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    advertise_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            AdvertiseDescriptorSnapshot {
                name: name_text,
                service_type: "_applicationservice".to_string(),
                domain: "local.".to_string(),
                text_record: Vec::new(),
            },
        );
    counted::track(object_id, clean_up_advertise_descriptor);
    object_id
}

extern "C" fn advertise_descriptor_set_text_record(descriptor: Id, text_record: *const u8, text_length: usize) {
    let bytes = if text_record.is_null() || text_length == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(text_record, text_length) }.to_vec()
    };
    let mut table = advertise_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = table.get_mut(&descriptor) {
        state.text_record = bytes;
    }
}
