//! `CFNetService` registration, resolution, and RFC 1035 DNS-SD TXT record codecs.
//!
//! Used by `super::register` and `super::network_service_discovery` to provide all 23
//! `CFNetService*` functions from `CFNetServices.h` in-process without opening multicast sockets.
//!
//! Uses `super::{network_constants, network_service_discovery}`,
//! `crate::apple::core_data::{collections, data, run_loop, string}`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: shared directory and service state, `register`, sibling helpers for
//! browser discovery, all 23 `CFNetService*` C entry points, and RFC 1035 TXT parsing helpers.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::{Mutex, OnceLock};

use super::network_constants::{
    write_stream_error, CFStreamError, ClientContext, OwnedClientContext, ERROR_DOMAIN_NET_SERVICES,
    NET_SERVICE_ERROR_BAD_ARGUMENT, NET_SERVICE_ERROR_COLLISION, NET_SERVICE_ERROR_NOT_FOUND,
};
use super::{network_service_discovery, service_text_records};
use crate::apple::core_data::{collections, data, run_loop, string};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;
const APPLE_AF_INET: u8 = 2;

type NetServiceCallback = extern "C" fn(Id, *mut CFStreamError, usize);

#[derive(Clone)]
pub(super) struct RegisteredRecord {
    pub(super) domain: String,
    pub(super) service_type: String,
    pub(super) name: String,
    pub(super) port: i32,
    pub(super) target_host: String,
    pub(super) text_record_data: Vec<u8>,
}

struct ServiceState {
    domain: String,
    service_type: String,
    name: String,
    port: i32,
    target_host: Option<String>,
    addresses: Vec<Vec<u8>>,
    text_record_data: Option<Vec<u8>>,
    cached_addressing: Id,
    cached_text_record: Id,
    registered: bool,
    callback: Option<NetServiceCallback>,
    client: OwnedClientContext,
    client_generation: u64,
    scheduled_count: usize,
}

static SERVICE_CLASS: OnceLock<Class> = OnceLock::new();
static SERVICE_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn services() -> &'static Mutex<HashMap<Id, ServiceState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ServiceState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn directory() -> &'static Mutex<Vec<RegisteredRecord>> {
    static RECORDS: OnceLock<Mutex<Vec<RegisteredRecord>>> = OnceLock::new();
    RECORDS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Registers the `CFNetService` class and all 23 `CFNetService*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let service_class = object::define_class("CFNetService", "NSObject", INSTANCE_SIZE);
    let service_type_id = type_ids::bind_counted_class(service_class);
    SERVICE_CLASS.set(service_class).ok();
    SERVICE_TYPE_ID.set(service_type_id).ok();

    registry.function("CFNetServiceGetTypeID", cf_net_service_get_type_id as usize);
    registry.function("CFNetServiceCreate", cf_net_service_create as usize);
    registry.function("CFNetServiceCreateCopy", cf_net_service_create_copy as usize);
    registry.function("CFNetServiceGetDomain", cf_net_service_get_domain as usize);
    registry.function("CFNetServiceGetType", cf_net_service_get_type as usize);
    registry.function("CFNetServiceGetName", cf_net_service_get_name as usize);
    registry.function("CFNetServiceGetAddressing", cf_net_service_get_addressing as usize);
    registry.function("CFNetServiceGetTargetHost", cf_net_service_get_target_host as usize);
    registry.function("CFNetServiceGetPortNumber", cf_net_service_get_port_number as usize);
    registry.function("CFNetServiceGetTXTData", cf_net_service_get_text_record_data as usize);
    registry.function("CFNetServiceSetTXTData", cf_net_service_set_text_record_data as usize);
    registry.function(
        "CFNetServiceGetProtocolSpecificInformation",
        cf_net_service_get_protocol_info as usize,
    );
    registry.function(
        "CFNetServiceSetProtocolSpecificInformation",
        cf_net_service_set_protocol_info as usize,
    );
    registry.function(
        "CFNetServiceCreateDictionaryWithTXTData",
        service_text_records::create_dictionary_with_record as usize,
    );
    registry.function(
        "CFNetServiceCreateTXTDataWithDictionary",
        service_text_records::create_record_with_dictionary as usize,
    );
    registry.function("CFNetServiceRegister", cf_net_service_register as usize);
    registry.function(
        "CFNetServiceRegisterWithOptions",
        cf_net_service_register_with_options as usize,
    );
    registry.function("CFNetServiceResolve", cf_net_service_resolve as usize);
    registry.function(
        "CFNetServiceResolveWithTimeout",
        cf_net_service_resolve_with_timeout as usize,
    );
    registry.function("CFNetServiceCancel", cf_net_service_cancel as usize);
    registry.function("CFNetServiceSetClient", cf_net_service_set_client as usize);
    registry.function(
        "CFNetServiceScheduleWithRunLoop",
        cf_net_service_schedule_with_run_loop as usize,
    );
    registry.function(
        "CFNetServiceUnscheduleFromRunLoop",
        cf_net_service_unschedule_from_run_loop as usize,
    );
}

fn allocate_service(state: ServiceState) -> Id {
    let Some(&class) = SERVICE_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    services()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_service);
    object_id
}

fn new_service_state(domain: String, service_type: String, name: String, port: i32) -> ServiceState {
    ServiceState {
        domain,
        service_type,
        name,
        port,
        target_host: None,
        addresses: Vec::new(),
        text_record_data: None,
        cached_addressing: 0,
        cached_text_record: 0,
        registered: false,
        callback: None,
        client: OwnedClientContext::default(),
        client_generation: 0,
        scheduled_count: 0,
    }
}

/// Creates a resolved `CFNetService` instance from a registered in-process directory record.
pub(super) fn create_discovered_service(record: RegisteredRecord) -> Id {
    let mut state = new_service_state(record.domain, record.service_type, record.name, record.port);
    state.target_host = Some(record.target_host);
    state.addresses = vec![loopback_sockaddr(record.port)];
    state.text_record_data = Some(record.text_record_data);
    allocate_service(state)
}

fn clean_up_service(object_id: Id) {
    let removed = services()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.cached_addressing != 0 {
            counted::release(state.cached_addressing);
        }
        if state.cached_text_record != 0 {
            counted::release(state.cached_text_record);
        }
        if state.registered {
            unregister_record(&state.domain, &state.service_type, &state.name);
        }
        state.client.release_now();
    }
    runtime::object_finished(object_id);
}

fn unregister_record(domain: &str, service_type: &str, name: &str) {
    directory()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .retain(|record| !(record.domain == domain && record.service_type == service_type && record.name == name));
}

pub(super) fn loopback_sockaddr(port: i32) -> Vec<u8> {
    let mut bytes = vec![0u8; 16];
    bytes[0] = 16;
    bytes[1] = APPLE_AF_INET;
    let port_number = port.clamp(0, u16::MAX as i32) as u16;
    bytes[2..4].copy_from_slice(&port_number.to_be_bytes());
    bytes[4..8].copy_from_slice(&Ipv4Addr::LOCALHOST.octets());
    bytes
}

extern "C" fn cf_net_service_get_type_id() -> usize {
    *SERVICE_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_net_service_create(_allocator: usize, domain: Id, service_type: Id, name: Id, port: i32) -> Id {
    let domain_text = if domain == 0 {
        "local.".to_string()
    } else {
        let text = string::get(domain);
        if text.is_empty() {
            "local.".to_string()
        } else {
            text
        }
    };
    let type_text = if service_type == 0 {
        return 0;
    } else {
        string::get(service_type)
    };
    let name_text = if name == 0 { String::new() } else { string::get(name) };
    allocate_service(new_service_state(domain_text, type_text, name_text, port))
}

extern "C" fn cf_net_service_create_copy(_allocator: usize, service: Id) -> Id {
    let copied = {
        let table = services().lock().unwrap_or_else(|poison| poison.into_inner());
        table.get(&service).map(|state| {
            let mut copy = new_service_state(
                state.domain.clone(),
                state.service_type.clone(),
                state.name.clone(),
                state.port,
            );
            copy.target_host = state.target_host.clone();
            copy.addresses = state.addresses.clone();
            copy.text_record_data = state.text_record_data.clone();
            copy
        })
    };
    copied.map_or(0, allocate_service)
}

extern "C" fn cf_net_service_get_domain(service: Id) -> Id {
    let domain = services()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&service)
        .map(|state| state.domain.clone());
    domain.map_or(0, |text| string::make(&text))
}

extern "C" fn cf_net_service_get_type(service: Id) -> Id {
    let service_type = services()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&service)
        .map(|state| state.service_type.clone());
    service_type.map_or(0, |text| string::make(&text))
}

extern "C" fn cf_net_service_get_name(service: Id) -> Id {
    let name = services()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&service)
        .map(|state| state.name.clone());
    name.map_or(0, |text| string::make(&text))
}

extern "C" fn cf_net_service_get_addressing(service: Id) -> Id {
    let (cached, addresses) = {
        let table = services().lock().unwrap_or_else(|poison| poison.into_inner());
        match table.get(&service) {
            Some(state) => (
                state.cached_addressing,
                if state.cached_addressing == 0 {
                    state.addresses.clone()
                } else {
                    Vec::new()
                },
            ),
            None => (0, Vec::new()),
        }
    };
    if cached != 0 {
        return cached;
    }
    if addresses.is_empty() {
        return 0;
    }
    let items: Vec<Id> = addresses.iter().map(|bytes| data::make(bytes)).collect();
    let array = collections::array_from(&items);
    for item in items {
        counted::release(item);
    }
    let mut table = services().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&service) {
        if state.cached_addressing == 0 {
            state.cached_addressing = array;
            return array;
        }
        let existing = state.cached_addressing;
        drop(table);
        counted::release(array);
        return existing;
    }
    array
}

extern "C" fn cf_net_service_get_target_host(service: Id) -> Id {
    let host = services()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&service)
        .and_then(|state| state.target_host.clone());
    host.map_or(0, |text| string::make(&text))
}

extern "C" fn cf_net_service_get_port_number(service: Id) -> i32 {
    services()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&service)
        .map_or(-1, |state| state.port)
}

extern "C" fn cf_net_service_get_text_record_data(service: Id) -> Id {
    let (cached, record_bytes) = {
        let table = services().lock().unwrap_or_else(|poison| poison.into_inner());
        match table.get(&service) {
            Some(state) => (
                state.cached_text_record,
                if state.cached_text_record == 0 {
                    state.text_record_data.clone()
                } else {
                    None
                },
            ),
            None => (0, None),
        }
    };
    if cached != 0 {
        return cached;
    }
    let Some(bytes) = record_bytes else {
        return 0;
    };
    let data_object = data::make(&bytes);
    let mut table = services().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&service) {
        if state.cached_text_record == 0 {
            state.cached_text_record = data_object;
            return data_object;
        }
        let existing = state.cached_text_record;
        drop(table);
        counted::release(data_object);
        return existing;
    }
    data_object
}

extern "C" fn cf_net_service_set_text_record_data(service: Id, record_data: Id) -> bool {
    let bytes = if record_data == 0 {
        Vec::new()
    } else {
        data::bytes(record_data)
    };
    let (old_cache, updated_identity) = {
        let mut table = services().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = table.get_mut(&service) else {
            return false;
        };
        let previous = std::mem::replace(&mut state.cached_text_record, 0);
        state.text_record_data = Some(bytes.clone());
        let identity = state
            .registered
            .then(|| (state.domain.clone(), state.service_type.clone(), state.name.clone()));
        (previous, identity)
    };
    if old_cache != 0 {
        counted::release(old_cache);
    }
    if let Some((domain, service_type, name)) = updated_identity {
        let mut records = directory().lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(record) = records
            .iter_mut()
            .find(|record| record.domain == domain && record.service_type == service_type && record.name == name)
        {
            record.text_record_data = bytes.clone();
        }
    }
    network_service_discovery::notify_text_record_monitors(service, &bytes);
    true
}

extern "C" fn cf_net_service_get_protocol_info(service: Id) -> Id {
    let record_bytes = services()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&service)
        .and_then(|state| state.text_record_data.clone())
        .unwrap_or_default();
    if record_bytes.is_empty() {
        return 0;
    }
    string::make(&service_text_records::format_protocol_info(&record_bytes))
}

extern "C" fn cf_net_service_set_protocol_info(service: Id, info: Id) {
    if info == 0 {
        cf_net_service_set_text_record_data(service, 0);
        return;
    }
    let encoded = service_text_records::encode_protocol_info(&string::get(info));
    let record_data = data::make(&encoded);
    cf_net_service_set_text_record_data(service, record_data);
    counted::release(record_data);
}

extern "C" fn cf_net_service_register(service: Id, error: *mut CFStreamError) -> bool {
    cf_net_service_register_with_options(service, 0, error)
}

extern "C" fn cf_net_service_register_with_options(service: Id, _options: usize, error: *mut CFStreamError) -> bool {
    let registration = {
        let mut table = services().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = table.get_mut(&service) else {
            write_stream_error(
                error,
                CFStreamError::new(ERROR_DOMAIN_NET_SERVICES as isize, NET_SERVICE_ERROR_BAD_ARGUMENT),
            );
            return false;
        };
        if state.name.is_empty() || state.service_type.is_empty() || state.port < 0 {
            write_stream_error(
                error,
                CFStreamError::new(ERROR_DOMAIN_NET_SERVICES as isize, NET_SERVICE_ERROR_BAD_ARGUMENT),
            );
            return false;
        }
        let record = RegisteredRecord {
            domain: state.domain.clone(),
            service_type: state.service_type.clone(),
            name: state.name.clone(),
            port: state.port,
            target_host: "localhost.".to_string(),
            text_record_data: state.text_record_data.clone().unwrap_or_default(),
        };
        let mut records = directory().lock().unwrap_or_else(|poison| poison.into_inner());
        let duplicate = records.iter().any(|existing| {
            existing.domain == record.domain
                && existing.service_type == record.service_type
                && existing.name == record.name
        });
        if duplicate && !state.registered {
            write_stream_error(
                error,
                CFStreamError::new(ERROR_DOMAIN_NET_SERVICES as isize, NET_SERVICE_ERROR_COLLISION),
            );
            return false;
        }
        if !duplicate {
            records.push(record);
        }
        let old_addressing = std::mem::replace(&mut state.cached_addressing, 0);
        state.registered = true;
        state.target_host = Some("localhost.".to_string());
        state.addresses = vec![loopback_sockaddr(state.port)];
        (
            old_addressing,
            state.callback,
            state.client.clone(),
            state.client_generation,
            state.scheduled_count > 0,
        )
    };
    let (old_addressing, callback, client_handle, expected_generation, is_scheduled) = registration;
    if old_addressing != 0 {
        counted::release(old_addressing);
    }
    write_stream_error(error, CFStreamError::NONE);
    if let (Some(callback), true) = (callback, is_scheduled) {
        counted::retain(service);
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            let still_active = services()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .get(&service)
                .is_some_and(|state| state.client_generation == expected_generation && state.callback.is_some());
            if still_active {
                let mut callback_error = CFStreamError::NONE;
                callback(service, &mut callback_error, client_handle.info());
            }
            client_handle.release_now();
            counted::release(service);
        })));
    } else {
        client_handle.release_now();
    }
    true
}

extern "C" fn cf_net_service_resolve(service: Id, error: *mut CFStreamError) -> bool {
    cf_net_service_resolve_with_timeout(service, 0.0, error)
}

extern "C" fn cf_net_service_resolve_with_timeout(service: Id, _timeout: f64, error: *mut CFStreamError) -> bool {
    let lookup = {
        let table = services().lock().unwrap_or_else(|poison| poison.into_inner());
        table.get(&service).map(|state| {
            (
                state.domain.clone(),
                state.service_type.clone(),
                state.name.clone(),
                state.callback,
                state.client.clone(),
                state.client_generation,
                state.scheduled_count > 0,
            )
        })
    };
    let Some((domain, service_type, name, callback, client_handle, expected_generation, is_scheduled)) = lookup else {
        write_stream_error(
            error,
            CFStreamError::new(ERROR_DOMAIN_NET_SERVICES as isize, NET_SERVICE_ERROR_BAD_ARGUMENT),
        );
        return false;
    };
    let found = directory()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .iter()
        .find(|record| record.domain == domain && record.service_type == service_type && record.name == name)
        .cloned();
    let mut old_addressing: Id = 0;
    let mut old_record: Id = 0;
    let (resolved, stream_error) = match found {
        Some(record) => {
            let mut table = services().lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(state) = table.get_mut(&service) {
                old_addressing = std::mem::replace(&mut state.cached_addressing, 0);
                old_record = std::mem::replace(&mut state.cached_text_record, 0);
                state.port = record.port;
                state.target_host = Some(record.target_host);
                state.addresses = vec![loopback_sockaddr(record.port)];
                state.text_record_data = Some(record.text_record_data);
            }
            (true, CFStreamError::NONE)
        }
        None => (
            false,
            CFStreamError::new(ERROR_DOMAIN_NET_SERVICES as isize, NET_SERVICE_ERROR_NOT_FOUND),
        ),
    };
    if old_addressing != 0 {
        counted::release(old_addressing);
    }
    if old_record != 0 {
        counted::release(old_record);
    }
    write_stream_error(error, stream_error);
    if let (Some(client_callback), true) = (callback, is_scheduled) {
        counted::retain(service);
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            let still_active = services()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .get(&service)
                .is_some_and(|state| state.client_generation == expected_generation && state.callback.is_some());
            if still_active {
                let mut callback_error = stream_error;
                client_callback(service, &mut callback_error, client_handle.info());
            }
            client_handle.release_now();
            counted::release(service);
        })));
        return true;
    }
    client_handle.release_now();
    resolved
}

extern "C" fn cf_net_service_cancel(service: Id) {
    let removed = {
        let mut table = services().lock().unwrap_or_else(|poison| poison.into_inner());
        table.get_mut(&service).and_then(|state| {
            state.client_generation = state.client_generation.wrapping_add(1);
            if state.registered {
                state.registered = false;
                Some((state.domain.clone(), state.service_type.clone(), state.name.clone()))
            } else {
                None
            }
        })
    };
    if let Some((domain, service_type, name)) = removed {
        unregister_record(&domain, &service_type, &name);
    }
}

extern "C" fn cf_net_service_set_client(
    service: Id,
    callback: Option<NetServiceCallback>,
    client_context: *const ClientContext,
) -> bool {
    let new_client = if callback.is_some() {
        OwnedClientContext::from_pointer(client_context)
    } else {
        OwnedClientContext::default()
    };
    let old_client = {
        let mut table = services().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = table.get_mut(&service) else {
            drop(table);
            new_client.release_now();
            return false;
        };
        state.callback = callback;
        state.client_generation = state.client_generation.wrapping_add(1);
        std::mem::replace(&mut state.client, new_client)
    };
    old_client.release_now();
    true
}

extern "C" fn cf_net_service_schedule_with_run_loop(service: Id, _run_loop: Id, _mode: Id) {
    let mut table = services().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&service) {
        state.scheduled_count = state.scheduled_count.saturating_add(1);
    }
}

extern "C" fn cf_net_service_unschedule_from_run_loop(service: Id, _run_loop: Id, _mode: Id) {
    let mut table = services().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&service) {
        state.scheduled_count = state.scheduled_count.saturating_sub(1);
    }
}
