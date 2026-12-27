//! SystemConfiguration `SCNetworkInterface` and `SCVLANInterface` functions.
//!
//! Used by `super::register`. Tracks interface configurations, MTU, media options, and VLAN
//! tagging over the synthetic `en0` interface and caller-created layered interfaces.
//!
//! Uses `super::CLASSES`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: interface record storage, `register`, `make_interface`,
//! `SCNetworkInterface*` functions, and `SCVLANInterface*` functions.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::CLASSES;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const DEFAULT_MTU: i32 = 1500;
const MINIMUM_MTU: i32 = 68;
const MAXIMUM_MTU: i32 = 9000;

struct InterfaceRecord {
    bsd_name: String,
    interface_type: String,
    display_name: String,
    hardware_address: String,
    parent: Id,
    configuration: Id,
    extended_configurations: HashMap<String, Id>,
    mtu: i32,
    media_options: Id,
    vlan_tag: i32,
    vlan_options: Id,
}

impl Drop for InterfaceRecord {
    fn drop(&mut self) {
        counted::release(self.parent);
        counted::release(self.configuration);
        for &value in self.extended_configurations.values() {
            counted::release(value);
        }
        counted::release(self.media_options);
        counted::release(self.vlan_options);
    }
}

fn clean_up_interface(object: Id) {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    runtime::object_finished(object);
}

fn interfaces() -> &'static Mutex<HashMap<Id, InterfaceRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, InterfaceRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("SCNetworkInterfaceCreateWithInterface", interface_create_with as usize);
    registry.function("SCNetworkInterfaceGetBSDName", interface_bsd_name as usize);
    registry.function("SCNetworkInterfaceGetConfiguration", interface_get_config as usize);
    registry.function("SCNetworkInterfaceSetConfiguration", interface_set_config as usize);
    registry.function(
        "SCNetworkInterfaceGetExtendedConfiguration",
        interface_get_ext_config as usize,
    );
    registry.function(
        "SCNetworkInterfaceSetExtendedConfiguration",
        interface_set_ext_config as usize,
    );
    registry.function(
        "SCNetworkInterfaceGetHardwareAddressString",
        interface_hardware_address as usize,
    );
    registry.function("SCNetworkInterfaceGetInterface", interface_parent as usize);
    registry.function("SCNetworkInterfaceGetInterfaceType", interface_type as usize);
    registry.function(
        "SCNetworkInterfaceGetLocalizedDisplayName",
        interface_display_name as usize,
    );
    registry.function(
        "SCNetworkInterfaceGetSupportedInterfaceTypes",
        interface_supported_types as usize,
    );
    registry.function(
        "SCNetworkInterfaceGetSupportedProtocolTypes",
        interface_supported_protocols as usize,
    );
    registry.function("SCNetworkInterfaceCopyMTU", interface_copy_mtu as usize);
    registry.function("SCNetworkInterfaceSetMTU", interface_set_mtu as usize);
    registry.function("SCNetworkInterfaceCopyMediaOptions", interface_copy_media as usize);
    registry.function("SCNetworkInterfaceSetMediaOptions", interface_set_media as usize);
    registry.function(
        "SCNetworkInterfaceForceConfigurationRefresh",
        interface_force_refresh as usize,
    );
    registry.function("SCVLANInterfaceCreate", vlan_create as usize);
    registry.function("SCVLANInterfaceRemove", vlan_remove as usize);
    registry.function("SCVLANInterfaceGetPhysicalInterface", vlan_physical as usize);
    registry.function("SCVLANInterfaceGetTag", vlan_tag as usize);
    registry.function("SCVLANInterfaceGetOptions", vlan_options as usize);
    registry.function("SCVLANInterfaceSetOptions", vlan_set_options as usize);
    registry.function("SCVLANInterfaceSetLocalizedDisplayName", vlan_set_display_name as usize);
    registry.function(
        "SCVLANInterfaceSetPhysicalInterfaceAndTag",
        vlan_set_physical_and_tag as usize,
    );
}

pub(super) fn make_interface(
    class: Class,
    bsd_name: &str,
    interface_type: &str,
    display_name: &str,
    hardware_address: &str,
    parent: Id,
    vlan_tag: i32,
) -> Id {
    let object = runtime::alloc_instance(class);
    counted::keep(parent);
    counted::track(object, clean_up_interface);
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object,
            InterfaceRecord {
                bsd_name: bsd_name.to_string(),
                interface_type: interface_type.to_string(),
                display_name: display_name.to_string(),
                hardware_address: hardware_address.to_string(),
                parent,
                configuration: 0,
                extended_configurations: HashMap::new(),
                mtu: DEFAULT_MTU,
                media_options: 0,
                vlan_tag,
                vlan_options: 0,
            },
        );
    object
}

// ----- SCNetworkInterface & SCVLANInterface -----

extern "C" fn interface_create_with(interface: Id, interface_type: Id) -> Id {
    let Some(classes) = CLASSES.get() else {
        return 0;
    };
    let kind = string::get(interface_type);
    make_interface(classes.interface, "", &kind, &kind, "", interface, 0)
}

extern "C" fn interface_bsd_name(interface: Id) -> Id {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&interface)
        .filter(|record| !record.bsd_name.is_empty())
        .map_or(0, |record| string::hand_out(&record.bsd_name))
}

extern "C" fn interface_get_config(interface: Id) -> Id {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&interface)
        .map_or(0, |record| record.configuration)
}

extern "C" fn interface_set_config(interface: Id, config: Id) -> bool {
    let mut table = interfaces().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&interface) else {
        return false;
    };
    counted::keep(config);
    let old = std::mem::replace(&mut record.configuration, config);
    counted::release(old);
    true
}

extern "C" fn interface_get_ext_config(interface: Id, extended_type: Id) -> Id {
    let key = string::get(extended_type);
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&interface)
        .and_then(|record| record.extended_configurations.get(&key).copied())
        .unwrap_or(0)
}

extern "C" fn interface_set_ext_config(interface: Id, extended_type: Id, config: Id) -> bool {
    let key = string::get(extended_type);
    let mut table = interfaces().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&interface) else {
        return false;
    };
    counted::keep(config);
    if let Some(old) = record.extended_configurations.insert(key, config) {
        counted::release(old);
    }
    true
}

extern "C" fn interface_hardware_address(interface: Id) -> Id {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&interface)
        .filter(|record| !record.hardware_address.is_empty())
        .map_or(0, |record| string::hand_out(&record.hardware_address))
}

extern "C" fn interface_parent(interface: Id) -> Id {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&interface)
        .map_or(0, |record| record.parent)
}

extern "C" fn interface_type(interface: Id) -> Id {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&interface)
        .map_or(0, |record| string::hand_out(&record.interface_type))
}

extern "C" fn interface_display_name(interface: Id) -> Id {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&interface)
        .map_or(0, |record| string::hand_out(&record.display_name))
}

extern "C" fn interface_supported_types(_interface: Id) -> Id {
    collections::array_from(&[string::hand_out("IPv4"), string::hand_out("IPv6")])
}

extern "C" fn interface_supported_protocols(_interface: Id) -> Id {
    collections::array_from(&[
        string::hand_out("IPv4"),
        string::hand_out("IPv6"),
        string::hand_out("DNS"),
        string::hand_out("Proxies"),
    ])
}

extern "C" fn interface_copy_mtu(interface: Id, current_out: *mut i32, min_out: *mut i32, max_out: *mut i32) -> bool {
    let table = interfaces().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get(&interface) else {
        return false;
    };
    if !current_out.is_null() {
        unsafe { *current_out = record.mtu };
    }
    if !min_out.is_null() {
        unsafe { *min_out = MINIMUM_MTU };
    }
    if !max_out.is_null() {
        unsafe { *max_out = MAXIMUM_MTU };
    }
    true
}

extern "C" fn interface_set_mtu(interface: Id, mtu: i32) -> bool {
    let mut table = interfaces().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&interface) else {
        return false;
    };
    record.mtu = mtu.clamp(MINIMUM_MTU, MAXIMUM_MTU);
    true
}

extern "C" fn interface_copy_media(
    interface: Id,
    current_out: *mut Id,
    active_out: *mut Id,
    available_out: *mut Id,
) -> bool {
    let table = interfaces().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get(&interface) else {
        return false;
    };
    let options = if record.media_options != 0 {
        counted::retain(record.media_options)
    } else {
        collections::dictionary_from(&[])
    };
    if !current_out.is_null() {
        unsafe { *current_out = counted::retain(options) };
    }
    if !active_out.is_null() {
        unsafe { *active_out = counted::retain(options) };
    }
    if !available_out.is_null() {
        unsafe { *available_out = collections::array_from(&[options]) };
    }
    true
}

extern "C" fn interface_set_media(interface: Id, subtype: Id, options: Id) -> bool {
    let mut table = interfaces().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&interface) else {
        return false;
    };
    let dict = collections::dictionary_from(&[
        (string::make("MediaSubType"), subtype),
        (string::make("MediaOptions"), options),
    ]);
    counted::keep(dict);
    let old = std::mem::replace(&mut record.media_options, dict);
    counted::release(old);
    true
}

extern "C" fn interface_force_refresh(interface: Id) -> bool {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(&interface)
}

extern "C" fn vlan_create(_prefs: Id, physical: Id, tag: Id) -> Id {
    let Some(classes) = CLASSES.get() else {
        return 0;
    };
    let tag_number = if tag != 0 && runtime::responds(tag, "intValue") {
        runtime::send(tag, "intValue", &[]) as i32
    } else {
        0
    };
    let bsd = format!("vlan{tag_number}");
    make_interface(classes.interface, &bsd, "VLAN", "VLAN", "", physical, tag_number)
}

extern "C" fn vlan_remove(vlan: Id) -> bool {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&vlan)
        .is_some()
}

extern "C" fn vlan_physical(vlan: Id) -> Id {
    interface_parent(vlan)
}

extern "C" fn vlan_tag(vlan: Id) -> Id {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&vlan)
        .map_or(0, |record| collections::number_int(record.vlan_tag as i64))
}

extern "C" fn vlan_options(vlan: Id) -> Id {
    interfaces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&vlan)
        .map_or(0, |record| record.vlan_options)
}

extern "C" fn vlan_set_options(vlan: Id, options: Id) -> bool {
    let mut table = interfaces().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&vlan) else {
        return false;
    };
    counted::keep(options);
    let old = std::mem::replace(&mut record.vlan_options, options);
    counted::release(old);
    true
}

extern "C" fn vlan_set_display_name(vlan: Id, name: Id) -> bool {
    let mut table = interfaces().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&vlan) else {
        return false;
    };
    record.display_name = string::get(name);
    true
}

extern "C" fn vlan_set_physical_and_tag(vlan: Id, physical: Id, tag: Id) -> bool {
    let mut table = interfaces().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&vlan) else {
        return false;
    };
    counted::keep(physical);
    let old = std::mem::replace(&mut record.parent, physical);
    counted::release(old);
    if tag != 0 && runtime::responds(tag, "intValue") {
        record.vlan_tag = runtime::send(tag, "intValue", &[]) as i32;
    }
    true
}
