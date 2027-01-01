//! SystemConfiguration dynamic store, DNS-SD (`dns_sd.h`), and IOKit service queries.
//!
//! Used by `super::register`. Provides `SCDynamicStore*` (key builders return real
//! SystemConfiguration paths while store access returns documented iOS unavailability failures),
//! `SCError`/`SCErrorString`, and `DNSServiceNATPortMappingCreate`; the address queries of DNS-SD are in
//! `super::name_queries`, registered from here.
//!
//! Also provides IOKit (`IOServiceMatching`, `IOServiceGetMatchingService`,
//! `IORegistryEntryCreateCFProperty`, `IOObjectRelease`/`Retain`). Uses
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, type_ids}`,
//! `super::super::network::support`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: status constants and thread-local `SCError`, `register`,
//! `SCDynamicStore*` functions, `DNSService*` functions, and IOKit functions.

use std::cell::Cell;
use std::ffi::{c_char, c_void, CStr};
use std::sync::OnceLock;

use super::super::network::support;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::{leak, Registry};

const SC_STATUS_OK: i32 = 0;
const SC_STATUS_INVALID_ARGUMENT: i32 = 1002;
const SC_STATUS_NO_STORE_SERVER: i32 = 1006;

const DNS_SERVICE_ERROR_BAD_PARAMETER: i32 = -65540;
const DNS_SERVICE_ERROR_NOT_RUNNING: i32 = -65563;

const KERN_INVALID_ARGUMENT: i32 = 4;
const MACH_SEND_INVALID_DEST: i32 = 0x1000_0003;
const IO_RETURN_BAD_ARGUMENT: i32 = -536_870_206; // 0xE000_02C2 (kIOReturnBadArgument)
/// The handle of the one device entry every iPhone has, the device itself.
const PLATFORM_EXPERT: u32 = 0x1003;
const IO_RETURN_NOT_FOUND: i32 = -536_870_160; // 0xE000_02F0 (kIOReturnNotFound)

static DYNAMIC_STORE_CLASS: OnceLock<Class> = OnceLock::new();

thread_local! {
    static LAST_SC_ERROR: Cell<i32> = const { Cell::new(SC_STATUS_OK) };
}

/// Registers SystemConfiguration dynamic store, DNSService, and IOKit symbols.
pub(super) fn register(registry: &mut Registry) {
    let store_class = support::define_network_class("SCDynamicStore");
    DYNAMIC_STORE_CLASS.set(store_class).ok();

    registry.function("SCError", sc_error as usize);
    registry.function("SCErrorString", sc_error_string as usize);
    registry.function("SCDynamicStoreGetTypeID", dynamic_store_type_id as usize);

    // Pure key-string constructors (work directly without configd).
    registry.function("SCDynamicStoreKeyCreateComputerName", key_create_computer_name as usize);
    registry.function("SCDynamicStoreKeyCreateConsoleUser", key_create_console_user as usize);
    registry.function("SCDynamicStoreKeyCreateHostNames", key_create_host_names as usize);
    registry.function("SCDynamicStoreKeyCreateLocation", key_create_location as usize);
    registry.function("SCDynamicStoreKeyCreateProxies", key_create_proxies as usize);
    registry.function(
        "SCDynamicStoreKeyCreateNetworkGlobalEntity",
        key_create_network_global_entity as usize,
    );
    registry.function(
        "SCDynamicStoreKeyCreateNetworkInterface",
        key_create_network_interface as usize,
    );
    registry.function(
        "SCDynamicStoreKeyCreateNetworkInterfaceEntity",
        key_create_network_interface_entity as usize,
    );
    registry.function(
        "SCDynamicStoreKeyCreateNetworkServiceEntity",
        key_create_network_service_entity as usize,
    );

    // Dynamic store session & query operations: unavailable on iOS (no configd server).
    for name in [
        "SCDynamicStoreCreate",
        "SCDynamicStoreCreateWithOptions",
        "SCDynamicStoreCopyValue",
        "SCDynamicStoreCopyMultiple",
        "SCDynamicStoreCopyKeyList",
        "SCDynamicStoreCopyNotifiedKeys",
        "SCDynamicStoreCopyProxies",
        "SCDynamicStoreCopyComputerName",
        "SCDynamicStoreCopyConsoleUser",
        "SCDynamicStoreCopyLocalHostName",
        "SCDynamicStoreCopyLocation",
        "SCDynamicStoreCreateRunLoopSource",
    ] {
        registry.function(name, dynamic_store_unavailable_null as usize);
    }
    for name in [
        "SCDynamicStoreSetValue",
        "SCDynamicStoreAddValue",
        "SCDynamicStoreAddTemporaryValue",
        "SCDynamicStoreRemoveValue",
        "SCDynamicStoreNotifyValue",
        "SCDynamicStoreSetNotificationKeys",
        "SCDynamicStoreSetDispatchQueue",
    ] {
        registry.function(name, dynamic_store_unavailable_false as usize);
    }

    // DNS-SD (`dns_sd.h`).
    super::name_queries::register(registry);
    registry.function(
        "DNSServiceNATPortMappingCreate",
        dns_service_nat_port_mapping_create as usize,
    );
    registry.function("DNSServiceQueryRecord", dns_service_query_record as usize);

    // IOKit (`IOKitLib.h`).
    registry.data("kIOMasterPortDefault", leak(0u32));
    registry.data("kIOMainPortDefault", leak(0u32));
    registry.function("IOServiceMatching", io_service_matching as usize);
    registry.function("IOServiceNameMatching", io_service_name_matching as usize);
    registry.function("IOServiceGetMatchingService", io_service_get_matching_service as usize);
    registry.function(
        "IOServiceGetMatchingServices",
        io_service_get_matching_services as usize,
    );
    registry.function(
        "IORegistryEntryCreateCFProperty",
        io_registry_entry_create_cf_property as usize,
    );
    registry.function("IOObjectRelease", io_object_release as usize);
    registry.function("IOObjectRetain", io_object_retain as usize);
}

// ----- SystemConfiguration -----

fn set_sc_error(code: i32) {
    LAST_SC_ERROR.with(|cell| cell.set(code));
}

pub(super) extern "C" fn sc_error() -> i32 {
    LAST_SC_ERROR.with(Cell::get)
}

pub(super) extern "C" fn sc_error_string(status: i32) -> *const c_char {
    let text: &'static CStr = match status {
        0 => c"Success!",
        1001 => c"Failed!",
        1002 => c"Invalid argument",
        1003 => c"Permission denied",
        1004 => c"No such key",
        1005 => c"Data already exists",
        // Apple answers 1006 where there is no store.
        SC_STATUS_NO_STORE_SERVER => c"Configuration daemon not (no longer) available",
        1007 => c"Lock required for this operation",
        2001 => c"Configuration daemon session not active",
        2002 => c"Configuration daemon not (no longer) available",
        2003 => c"Notifier is currently active",
        3001 => c"Preference session not active",
        3002 => c"Preferences update currently in progress",
        3003 => c"Configuration file not found",
        3004 => c"No such link",
        3005 => c"Write attempted on stale version of object",
        3006 => c"Maximum link count exceeded",
        4001 => c"Network reachability cannot be determined",
        5001 => c"Network service for connection not available",
        5002 => c"Network connection information not available at this time",
        _ => c"Unknown status",
    };
    text.as_ptr()
}

extern "C" fn dynamic_store_type_id() -> usize {
    DYNAMIC_STORE_CLASS.get().copied().map_or(0, type_ids::register)
}

extern "C" fn dynamic_store_unavailable_null() -> Id {
    set_sc_error(SC_STATUS_NO_STORE_SERVER);
    0
}

extern "C" fn dynamic_store_unavailable_false() -> bool {
    set_sc_error(SC_STATUS_NO_STORE_SERVER);
    false
}

fn format_domain_prefix(domain: Id) -> Option<String> {
    if domain == 0 {
        set_sc_error(SC_STATUS_INVALID_ARGUMENT);
        return None;
    }
    Some(string::get(domain))
}

extern "C" fn key_create_computer_name(_allocator: Id) -> Id {
    string::make("Setup:/System")
}

extern "C" fn key_create_console_user(_allocator: Id) -> Id {
    string::make("State:/Users/ConsoleUser")
}

extern "C" fn key_create_host_names(_allocator: Id) -> Id {
    string::make("Setup:/System/HostNames")
}

extern "C" fn key_create_location(_allocator: Id) -> Id {
    string::make("Setup:/")
}

extern "C" fn key_create_proxies(_allocator: Id) -> Id {
    string::make("State:/Network/Global/Proxies")
}

extern "C" fn key_create_network_global_entity(_allocator: Id, domain: Id, entity: Id) -> Id {
    let Some(domain_text) = format_domain_prefix(domain) else {
        return 0;
    };
    let entity_text = if entity == 0 {
        String::new()
    } else {
        string::get(entity)
    };
    string::make(&format!("{domain_text}/Network/Global/{entity_text}"))
}

extern "C" fn key_create_network_interface(_allocator: Id, domain: Id) -> Id {
    let Some(domain_text) = format_domain_prefix(domain) else {
        return 0;
    };
    string::make(&format!("{domain_text}/Network/Interface"))
}

extern "C" fn key_create_network_interface_entity(_allocator: Id, domain: Id, interface_name: Id, entity: Id) -> Id {
    let Some(domain_text) = format_domain_prefix(domain) else {
        return 0;
    };
    let interface_text = if interface_name == 0 {
        String::new()
    } else {
        string::get(interface_name)
    };
    let entity_text = if entity == 0 {
        String::new()
    } else {
        string::get(entity)
    };
    string::make(&format!(
        "{domain_text}/Network/Interface/{interface_text}/{entity_text}"
    ))
}

extern "C" fn key_create_network_service_entity(_allocator: Id, domain: Id, service_id: Id, entity: Id) -> Id {
    let Some(domain_text) = format_domain_prefix(domain) else {
        return 0;
    };
    let service_text = if service_id == 0 {
        String::new()
    } else {
        string::get(service_id)
    };
    let entity_text = if entity == 0 {
        String::new()
    } else {
        string::get(entity)
    };
    string::make(&format!("{domain_text}/Network/Service/{service_text}/{entity_text}"))
}

// ----- DNSService (`dns_sd.h`) -----

extern "C" fn dns_service_nat_port_mapping_create(
    service_ref_out: *mut *mut c_void,
    _flags: u32,
    _interface_index: u32,
    _protocol: u32,
    _internal_port: u16,
    _external_port: u16,
    _time_to_live: u32,
    callback: usize,
    _context: usize,
) -> i32 {
    if !service_ref_out.is_null() {
        unsafe { *service_ref_out = std::ptr::null_mut() };
    }
    if service_ref_out.is_null() || callback == 0 {
        return DNS_SERVICE_ERROR_BAD_PARAMETER;
    }
    DNS_SERVICE_ERROR_NOT_RUNNING
}

/// Offline DNS-SD resource record query: clears the output ref and reports service not running.
#[allow(clippy::too_many_arguments)]
extern "C" fn dns_service_query_record(
    service_ref_out: *mut *mut c_void,
    _flags: u32,
    _interface_index: u32,
    full_name: *const c_char,
    _record_type: u16,
    _record_class: u16,
    callback: usize,
    _context: usize,
) -> i32 {
    if !service_ref_out.is_null() {
        unsafe { *service_ref_out = std::ptr::null_mut() };
    }
    if service_ref_out.is_null() || full_name.is_null() || callback == 0 {
        return DNS_SERVICE_ERROR_BAD_PARAMETER;
    }
    DNS_SERVICE_ERROR_NOT_RUNNING
}

// ----- IOKit -----

fn make_matching_dictionary(key: &str, name: *const c_char) -> Id {
    if name.is_null() {
        return 0;
    }
    let text = unsafe { CStr::from_ptr(name) }.to_string_lossy();
    let key_object = string::make(key);
    let value_object = string::make(&text);
    let dictionary = collections::dictionary_from(&[(key_object, value_object)]);
    let mutable = runtime::send(dictionary, "mutableCopy", &[]);
    counted::release(dictionary);
    counted::release(key_object);
    counted::release(value_object);
    mutable
}

extern "C" fn io_service_matching(name: *const c_char) -> Id {
    make_matching_dictionary("IOProviderClass", name)
}

extern "C" fn io_service_name_matching(name: *const c_char) -> Id {
    make_matching_dictionary("IONameMatch", name)
}

/// Documented IOKit rule: consumes one reference on `matching` and returns `IO_OBJECT_NULL` (0) when not found.
///
/// The device's own entry is found, as on every iPhone; its properties (serial number and the like) stay unreadable.
extern "C" fn io_service_get_matching_service(_main_port: u32, matching: Id) -> u32 {
    if matching == 0 {
        return 0;
    }
    let key = string::make("IOProviderClass");
    let wanted = collections::dictionary_get(matching, key);
    let found = string::is_string(wanted) && string::get(wanted) == "IOPlatformExpertDevice";
    counted::release(key);
    counted::release(matching);
    if found {
        PLATFORM_EXPERT
    } else {
        0
    }
}

extern "C" fn io_service_get_matching_services(_main_port: u32, matching: Id, existing_out: *mut u32) -> i32 {
    if matching != 0 {
        counted::release(matching);
    }
    if existing_out.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    unsafe { *existing_out = 0 };
    IO_RETURN_NOT_FOUND
}

extern "C" fn io_registry_entry_create_cf_property(_entry: u32, _key: Id, _allocator: Id, _options: u32) -> Id {
    0
}

extern "C" fn io_object_release(object: u32) -> i32 {
    if object == PLATFORM_EXPERT {
        0
    } else if object == 0 {
        IO_RETURN_BAD_ARGUMENT
    } else {
        MACH_SEND_INVALID_DEST
    }
}

extern "C" fn io_object_retain(object: u32) -> i32 {
    if object == PLATFORM_EXPERT {
        0
    } else if object == 0 {
        IO_RETURN_BAD_ARGUMENT
    } else {
        MACH_SEND_INVALID_DEST
    }
}
