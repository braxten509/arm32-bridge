//! SystemConfiguration C APIs: DHCP info, dynamic store, network connections, and preferences.
//!
//! Used by `super::services::register` alongside `super::reachability`. Coordinates
//! `dynamic_store` (the store, DNS-SD and IOKit), `interfaces` (interfaces and VLANs),
//! `name_queries` (looking up a server's addresses) and `services_sets` (protocols, services, and sets).
//!
//! Uses `super::network::support`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: shared class table, `register`, DHCP/store/preferences calls, and
//! `SCNetworkConnection` calls.

mod dynamic_store;
mod interfaces;
mod name_queries;
mod services_sets;

use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::network::support;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::{leak, Registry};
use dynamic_store::{sc_error, sc_error_string};

const CONNECTION_DISCONNECTED: i32 = 0;
const CONNECTION_CONNECTED: i32 = 2;

struct ConnectionRecord {
    service_id: String,
    status: i32,
    user_options: Id,
}

impl Drop for ConnectionRecord {
    fn drop(&mut self) {
        counted::release(self.user_options);
    }
}

crate::apple_system::libc::variadic!(store_key_create, 2, store_key_create_impl);

pub(super) struct Classes {
    pub(super) interface: Class,
    pub(super) protocol: Class,
    pub(super) service: Class,
    pub(super) set: Class,
    pub(super) connection: Class,
    pub(super) preferences: Class,
}

pub(super) static CLASSES: OnceLock<Classes> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static IPV4_INTERFACE: OnceLock<Id> = OnceLock::new();

fn connections() -> &'static Mutex<HashMap<Id, ConnectionRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ConnectionRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn dhcp_app_options() -> &'static Mutex<HashMap<String, Vec<u8>>> {
    static TABLE: OnceLock<Mutex<HashMap<String, Vec<u8>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn next_identifier(prefix: &str) -> String {
    let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{number}")
}

/// Registers all SystemConfiguration C functions and constants missing from reachability.
pub(super) fn register(registry: &mut Registry) {
    let classes = CLASSES.get_or_init(|| Classes {
        interface: support::define_network_class("SCNetworkInterface"),
        protocol: support::define_network_class("SCNetworkProtocol"),
        service: support::define_network_class("SCNetworkService"),
        set: support::define_network_class("SCNetworkSet"),
        connection: support::define_network_class("SCNetworkConnection"),
        preferences: support::define_network_class("SCPreferences"),
    });

    let ipv4 = *IPV4_INTERFACE.get_or_init(|| {
        interfaces::make_interface(classes.interface, "en0", "IPv4", "Wi-Fi", "02:00:00:00:00:00", 0, 0)
    });
    registry.data("kSCNetworkInterfaceIPv4", leak(ipv4));

    registry.function("SCCopyLastError", sc_copy_last_error as usize);
    register_dhcp_and_store(registry);
    register_connections(registry);
    dynamic_store::register(registry);
    interfaces::register(registry);
    services_sets::register(registry);
}

fn register_dhcp_and_store(registry: &mut Registry) {
    registry.function(
        "DHCPClientPreferencesCopyApplicationOptions",
        dhcp_copy_app_options as usize,
    );
    registry.function(
        "DHCPClientPreferencesSetApplicationOptions",
        dhcp_set_app_options as usize,
    );
    registry.function("DHCPInfoGetLeaseStartTime", dhcp_lease_start as usize);
    registry.function("DHCPInfoGetLeaseExpirationTime", dhcp_lease_expiration as usize);
    registry.function("DHCPInfoGetOptionData", dhcp_option_data as usize);
    registry.function("SCDynamicStoreCopyDHCPInfo", store_copy_dhcp_info as usize);
    registry.function("SCDynamicStoreKeyCreate", store_key_create as usize);
    registry.function(
        "SCPreferencesCreateWithAuthorization",
        preferences_create_with_auth as usize,
    );
    registry.function("SCPreferencesSetCallback", preferences_set_callback as usize);
}

fn register_connections(registry: &mut Registry) {
    registry.function("SCNetworkConnectionCreateWithServiceID", connection_create as usize);
    registry.function("SCNetworkConnectionCopyServiceID", connection_copy_id as usize);
    registry.function("SCNetworkConnectionCopyExtendedStatus", connection_copy_status as usize);
    registry.function("SCNetworkConnectionCopyStatistics", connection_copy_stats as usize);
    registry.function("SCNetworkConnectionCopyUserOptions", connection_copy_options as usize);
    registry.function("SCNetworkConnectionGetStatus", connection_get_status as usize);
    registry.function("SCNetworkConnectionStart", connection_start as usize);
    registry.function("SCNetworkConnectionStop", connection_stop as usize);
    registry.function("SCNetworkConnectionScheduleWithRunLoop", connection_schedule as usize);
    registry.function(
        "SCNetworkConnectionUnscheduleFromRunLoop",
        connection_unschedule as usize,
    );
    registry.function("SCNetworkConnectionSetDispatchQueue", connection_set_queue as usize);
}

// ----- DHCP, DynamicStore, Preferences -----

extern "C" fn sc_copy_last_error() -> Id {
    let code = sc_error();
    let domain = string::hand_out("com.apple.SystemConfiguration");
    let description = unsafe { CStr::from_ptr(sc_error_string(code)) }.to_string_lossy();
    let info = collections::dictionary_from(&[(string::make("NSLocalizedDescription"), string::make(&description))]);
    let error = runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[domain, code as usize, info],
    );
    counted::retain(error)
}

extern "C" fn dhcp_copy_app_options(application_id: Id, count_out: *mut isize) -> *mut u8 {
    let key = string::get(application_id);
    let stored = dhcp_app_options()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .cloned();
    let Some(bytes) = stored else {
        if !count_out.is_null() {
            unsafe { *count_out = 0 };
        }
        return std::ptr::null_mut();
    };
    if !count_out.is_null() {
        unsafe { *count_out = bytes.len() as isize };
    }
    if bytes.is_empty() {
        return std::ptr::null_mut();
    }
    let memory = unsafe { libc::malloc(bytes.len()) as *mut u8 };
    if !memory.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), memory, bytes.len()) };
    }
    memory
}

extern "C" fn dhcp_set_app_options(application_id: Id, options: *const u8, count: isize) -> bool {
    if application_id == 0 || count < 0 {
        return false;
    }
    let key = string::get(application_id);
    let bytes = if options.is_null() || count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(options, count as usize).to_vec() }
    };
    dhcp_app_options()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, bytes);
    true
}

extern "C" fn dhcp_lease_start(_info: Id) -> Id {
    0
}

extern "C" fn dhcp_lease_expiration(_info: Id) -> Id {
    0
}

extern "C" fn dhcp_option_data(_info: Id, _code: u8) -> Id {
    0
}

extern "C" fn store_copy_dhcp_info(_store: Id, _service_id: Id) -> Id {
    0
}

#[no_mangle]
extern "C" fn store_key_create_impl(_allocator: Id, format: Id, rest: *const u64) -> Id {
    if format == 0 {
        return 0;
    }
    let formatted = string::format_object(format, rest);
    string::make(&formatted)
}

extern "C" fn preferences_create_with_auth(_allocator: Id, _name: Id, _prefs_id: Id, _auth: usize) -> Id {
    CLASSES
        .get()
        .map_or(0, |classes| services_sets::make_preferences(classes.preferences))
}

extern "C" fn preferences_set_callback(_prefs: Id, _callout: usize, _context: usize) -> bool {
    true
}

// ----- SCNetworkConnection -----

fn clean_up_connection(object: Id) {
    connections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    runtime::object_finished(object);
}

extern "C" fn connection_create(_allocator: Id, service_id: Id, _callout: usize, _context: usize) -> Id {
    let Some(classes) = CLASSES.get() else {
        return 0;
    };
    let object = runtime::alloc_instance(classes.connection);
    counted::track(object, clean_up_connection);
    connections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object,
            ConnectionRecord {
                service_id: string::get(service_id),
                status: CONNECTION_DISCONNECTED,
                user_options: 0,
            },
        );
    object
}

extern "C" fn connection_copy_id(connection: Id) -> Id {
    connections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&connection)
        .map_or(0, |record| string::make(&record.service_id))
}

extern "C" fn connection_copy_status(connection: Id) -> Id {
    let exists = connections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(&connection);
    if !exists {
        return 0;
    }
    collections::dictionary_from(&[])
}

extern "C" fn connection_copy_stats(connection: Id) -> Id {
    connection_copy_status(connection)
}

extern "C" fn connection_copy_options(connection: Id) -> Id {
    connections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&connection)
        .map_or(0, |record| counted::retain(record.user_options))
}

extern "C" fn connection_get_status(connection: Id) -> i32 {
    connections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&connection)
        .map_or(CONNECTION_DISCONNECTED, |record| record.status)
}

extern "C" fn connection_start(connection: Id, user_options: Id, _linger: bool) -> bool {
    let mut table = connections().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&connection) else {
        return false;
    };
    record.status = CONNECTION_CONNECTED;
    counted::keep(user_options);
    let old = std::mem::replace(&mut record.user_options, user_options);
    counted::release(old);
    true
}

extern "C" fn connection_stop(connection: Id, _force: bool) -> bool {
    let mut table = connections().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&connection) else {
        return false;
    };
    record.status = CONNECTION_DISCONNECTED;
    true
}

extern "C" fn connection_schedule(_connection: Id, _run_loop: Id, _mode: Id) -> bool {
    true
}

extern "C" fn connection_unschedule(_connection: Id, _run_loop: Id, _mode: Id) -> bool {
    true
}

extern "C" fn connection_set_queue(_connection: Id, _queue: Id) -> bool {
    true
}
