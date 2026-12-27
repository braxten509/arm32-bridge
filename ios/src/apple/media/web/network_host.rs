//! `CFHost` hostname/address resolution stand-in for `CFNetwork`.
//!
//! Used by `super::register` to expose all 12 `CFHost.h` functions with offline-safe DNS handling.
//!
//! Uses `super::network_constants`, `crate::apple::core_data::{collections, data, run_loop,
//! string}`, `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! `crate::loader::symbols`, and `gamebridge_offline`.
//!
//! Main parts, in order: `CFHost` state and object lifecycle, `register`, all 12 `CFHost*` C entry
//! points, and Apple sockaddr encoding and offline DNS resolution helpers.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::{Mutex, OnceLock};

use gamebridge_offline::{global_mode, OfflineMode};

use super::network_constants::{
    write_stream_error, CFStreamError, ClientContext, OwnedClientContext, ERROR_DOMAIN_NET_DB,
};
use crate::apple::core_data::{collections, data, run_loop, string};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;

const HOST_INFO_ADDRESSES: i32 = 0;
const HOST_INFO_NAMES: i32 = 1;
const HOST_INFO_REACHABILITY: i32 = 2;

const NETDB_HOST_NOT_FOUND: i32 = 8;
const APPLE_AF_INET: u8 = 2;
const APPLE_AF_INET6: u8 = 30;
const REACHABILITY_FLAG_REACHABLE: u32 = 2;

type HostClientCallback = extern "C" fn(Id, i32, *const CFStreamError, usize);

struct HostState {
    hostname: Option<String>,
    addresses: Vec<Vec<u8>>,
    names: Vec<String>,
    reachability: Option<Vec<u8>>,
    addresses_resolved: bool,
    names_resolved: bool,
    reachability_resolved: bool,
    cached_addresses: Id,
    cached_names: Id,
    cached_reachability: Id,
    callback: Option<HostClientCallback>,
    client: OwnedClientContext,
    client_generation: u64,
    scheduled_count: usize,
}

static HOST_CLASS: OnceLock<Class> = OnceLock::new();
static HOST_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn hosts() -> &'static Mutex<HashMap<Id, HostState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, HostState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Returns the stored hostname of a `CFHostRef`, if any.
pub(super) fn host_name_of(host: Id) -> Option<String> {
    hosts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&host)
        .and_then(|state| state.hostname.clone())
}

/// Registers the `CFHost` class and all 12 `CFHost.h` C functions.
pub(super) fn register(registry: &mut Registry) {
    let host_class = object::define_class("CFHost", "NSObject", INSTANCE_SIZE);
    let host_type_id = type_ids::bind_counted_class(host_class);
    HOST_CLASS.set(host_class).ok();
    HOST_TYPE_ID.set(host_type_id).ok();

    registry.function("CFHostGetTypeID", cf_host_get_type_id as usize);
    registry.function("CFHostCreateWithName", cf_host_create_with_name as usize);
    registry.function("CFHostCreateWithAddress", cf_host_create_with_address as usize);
    registry.function("CFHostCreateCopy", cf_host_create_copy as usize);
    registry.function("CFHostStartInfoResolution", cf_host_start_info_resolution as usize);
    registry.function("CFHostCancelInfoResolution", cf_host_cancel_info_resolution as usize);
    registry.function("CFHostGetAddressing", cf_host_get_addressing as usize);
    registry.function("CFHostGetNames", cf_host_get_names as usize);
    registry.function("CFHostGetReachability", cf_host_get_reachability as usize);
    registry.function("CFHostSetClient", cf_host_set_client as usize);
    registry.function("CFHostScheduleWithRunLoop", cf_host_schedule_with_run_loop as usize);
    registry.function("CFHostUnscheduleFromRunLoop", cf_host_unschedule_from_run_loop as usize);
}

fn allocate_host(state: HostState) -> Id {
    let Some(&class) = HOST_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    hosts()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_host);
    object_id
}

fn clean_up_host(object_id: Id) {
    let removed = hosts()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.cached_addresses != 0 {
            counted::release(state.cached_addresses);
        }
        if state.cached_names != 0 {
            counted::release(state.cached_names);
        }
        if state.cached_reachability != 0 {
            counted::release(state.cached_reachability);
        }
        state.client.release_now();
    }
    runtime::object_finished(object_id);
}

fn empty_host_state(hostname: Option<String>, addresses: Vec<Vec<u8>>, addresses_resolved: bool) -> HostState {
    HostState {
        hostname,
        addresses,
        names: Vec::new(),
        reachability: None,
        addresses_resolved,
        names_resolved: false,
        reachability_resolved: false,
        cached_addresses: 0,
        cached_names: 0,
        cached_reachability: 0,
        callback: None,
        client: OwnedClientContext::default(),
        client_generation: 0,
        scheduled_count: 0,
    }
}

extern "C" fn cf_host_get_type_id() -> usize {
    *HOST_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_host_create_with_name(_allocator: usize, hostname: Id) -> Id {
    if hostname == 0 {
        return 0;
    }
    allocate_host(empty_host_state(Some(string::get(hostname)), Vec::new(), false))
}

extern "C" fn cf_host_create_with_address(_allocator: usize, address_data: Id) -> Id {
    if address_data == 0 {
        return 0;
    }
    let raw_bytes = data::bytes(address_data);
    if raw_bytes.is_empty() {
        return 0;
    }
    allocate_host(empty_host_state(None, vec![raw_bytes], true))
}

extern "C" fn cf_host_create_copy(_allocator: usize, host: Id) -> Id {
    let copied = {
        let table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
        table.get(&host).map(|state| {
            let mut copy = empty_host_state(
                state.hostname.clone(),
                state.addresses.clone(),
                state.addresses_resolved,
            );
            copy.names = state.names.clone();
            copy.reachability = state.reachability.clone();
            copy.names_resolved = state.names_resolved;
            copy.reachability_resolved = state.reachability_resolved;
            copy
        })
    };
    copied.map_or(0, allocate_host)
}

extern "C" fn cf_host_start_info_resolution(host: Id, info_type: i32, error: *mut CFStreamError) -> bool {
    let snapshot = {
        let table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
        table.get(&host).map(|state| {
            (
                state.hostname.clone(),
                state.addresses.clone(),
                state.callback,
                state.client.clone(),
                state.client_generation,
                state.scheduled_count > 0,
            )
        })
    };
    let Some((hostname, existing_addresses, callback, client_handle, expected_generation, is_scheduled)) = snapshot
    else {
        write_stream_error(
            error,
            CFStreamError::new(ERROR_DOMAIN_NET_DB as isize, NETDB_HOST_NOT_FOUND),
        );
        return false;
    };

    let mut stream_error = CFStreamError::NONE;
    let mut old_cache: Id = 0;
    let resolved_ok = match info_type {
        HOST_INFO_ADDRESSES => {
            let resolved = resolve_addresses(hostname.as_deref(), &existing_addresses);
            let mut table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(state) = table.get_mut(&host) {
                old_cache = std::mem::replace(&mut state.cached_addresses, 0);
                if !resolved.is_empty() {
                    state.addresses = resolved;
                    state.addresses_resolved = true;
                    true
                } else {
                    state.addresses_resolved = false;
                    stream_error = CFStreamError::new(ERROR_DOMAIN_NET_DB as isize, NETDB_HOST_NOT_FOUND);
                    false
                }
            } else {
                false
            }
        }
        HOST_INFO_NAMES => {
            let names = resolve_names(hostname.as_deref(), &existing_addresses);
            let mut table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(state) = table.get_mut(&host) {
                old_cache = std::mem::replace(&mut state.cached_names, 0);
                if !names.is_empty() {
                    state.names = names;
                    state.names_resolved = true;
                    true
                } else {
                    state.names_resolved = false;
                    stream_error = CFStreamError::new(ERROR_DOMAIN_NET_DB as isize, NETDB_HOST_NOT_FOUND);
                    false
                }
            } else {
                false
            }
        }
        HOST_INFO_REACHABILITY => {
            let flags = compute_reachability_flags(hostname.as_deref(), &existing_addresses);
            let mut table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(state) = table.get_mut(&host) {
                old_cache = std::mem::replace(&mut state.cached_reachability, 0);
                state.reachability = Some(flags.to_ne_bytes().to_vec());
                state.reachability_resolved = true;
                true
            } else {
                false
            }
        }
        _ => {
            stream_error = CFStreamError::new(ERROR_DOMAIN_NET_DB as isize, NETDB_HOST_NOT_FOUND);
            false
        }
    };
    if old_cache != 0 {
        counted::release(old_cache);
    }

    write_stream_error(error, stream_error);
    if let (Some(client_callback), true) = (callback, is_scheduled) {
        counted::retain(host);
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            let still_active = hosts()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .get(&host)
                .is_some_and(|state| state.client_generation == expected_generation && state.callback.is_some());
            if still_active {
                let error_copy = stream_error;
                client_callback(host, info_type, &error_copy, client_handle.info());
            }
            client_handle.release_now();
            counted::release(host);
        })));
        return true;
    }
    client_handle.release_now();
    resolved_ok
}

extern "C" fn cf_host_cancel_info_resolution(host: Id, _info_type: i32) {
    let mut table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&host) {
        state.client_generation = state.client_generation.wrapping_add(1);
    }
}

extern "C" fn cf_host_get_addressing(host: Id, has_been_resolved: *mut bool) -> Id {
    let (resolved, cached, addresses) = {
        let table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
        match table.get(&host) {
            Some(state) => (
                state.addresses_resolved,
                state.cached_addresses,
                if state.cached_addresses == 0 {
                    state.addresses.clone()
                } else {
                    Vec::new()
                },
            ),
            None => (false, 0, Vec::new()),
        }
    };
    if !has_been_resolved.is_null() {
        unsafe { *has_been_resolved = resolved };
    }
    if !resolved {
        return 0;
    }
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
    let mut table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&host) {
        if state.cached_addresses == 0 {
            state.cached_addresses = array;
            return array;
        }
        let existing = state.cached_addresses;
        drop(table);
        counted::release(array);
        return existing;
    }
    array
}

extern "C" fn cf_host_get_names(host: Id, has_been_resolved: *mut bool) -> Id {
    let (resolved, cached, names) = {
        let table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
        match table.get(&host) {
            Some(state) => (
                state.names_resolved,
                state.cached_names,
                if state.cached_names == 0 {
                    state.names.clone()
                } else {
                    Vec::new()
                },
            ),
            None => (false, 0, Vec::new()),
        }
    };
    if !has_been_resolved.is_null() {
        unsafe { *has_been_resolved = resolved };
    }
    if !resolved {
        return 0;
    }
    if cached != 0 {
        return cached;
    }
    if names.is_empty() {
        return 0;
    }
    let items: Vec<Id> = names.iter().map(|name| string::hand_out(name)).collect();
    let array = collections::array_from(&items);
    let mut table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&host) {
        if state.cached_names == 0 {
            state.cached_names = array;
            return array;
        }
        let existing = state.cached_names;
        drop(table);
        counted::release(array);
        return existing;
    }
    array
}

extern "C" fn cf_host_get_reachability(host: Id, has_been_resolved: *mut bool) -> Id {
    let (resolved, cached, bytes) = {
        let table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
        match table.get(&host) {
            Some(state) => (
                state.reachability_resolved,
                state.cached_reachability,
                if state.cached_reachability == 0 {
                    state.reachability.clone()
                } else {
                    None
                },
            ),
            None => (false, 0, None),
        }
    };
    if !has_been_resolved.is_null() {
        unsafe { *has_been_resolved = resolved };
    }
    if !resolved {
        return 0;
    }
    if cached != 0 {
        return cached;
    }
    let Some(raw) = bytes else {
        return 0;
    };
    let object_id = data::make(&raw);
    let mut table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&host) {
        if state.cached_reachability == 0 {
            state.cached_reachability = object_id;
            return object_id;
        }
        let existing = state.cached_reachability;
        drop(table);
        counted::release(object_id);
        return existing;
    }
    object_id
}

extern "C" fn cf_host_set_client(
    host: Id,
    callback: Option<HostClientCallback>,
    client_context: *const ClientContext,
) -> bool {
    let new_client = if callback.is_some() {
        OwnedClientContext::from_pointer(client_context)
    } else {
        OwnedClientContext::default()
    };
    let old_client = {
        let mut table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = table.get_mut(&host) else {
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

extern "C" fn cf_host_schedule_with_run_loop(host: Id, _run_loop: Id, _mode: Id) {
    let mut table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&host) {
        state.scheduled_count = state.scheduled_count.saturating_add(1);
    }
}

extern "C" fn cf_host_unschedule_from_run_loop(host: Id, _run_loop: Id, _mode: Id) {
    let mut table = hosts().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&host) {
        state.scheduled_count = state.scheduled_count.saturating_sub(1);
    }
}

fn encode_sockaddr(address: IpAddr, scope_id: u32) -> Vec<u8> {
    match address {
        IpAddr::V4(ipv4) => {
            let mut bytes = vec![0u8; 16];
            bytes[0] = 16;
            bytes[1] = APPLE_AF_INET;
            bytes[4..8].copy_from_slice(&ipv4.octets());
            bytes
        }
        IpAddr::V6(ipv6) => {
            let mut bytes = vec![0u8; 28];
            bytes[0] = 28;
            bytes[1] = APPLE_AF_INET6;
            bytes[8..24].copy_from_slice(&ipv6.octets());
            bytes[24..28].copy_from_slice(&scope_id.to_ne_bytes());
            bytes
        }
    }
}

fn encode_socket_address(socket_address: SocketAddr) -> Vec<u8> {
    match socket_address {
        SocketAddr::V4(address_v4) => encode_sockaddr(IpAddr::V4(*address_v4.ip()), 0),
        SocketAddr::V6(address_v6) => encode_sockaddr(IpAddr::V6(*address_v6.ip()), address_v6.scope_id()),
    }
}

fn decode_sockaddr(bytes: &[u8]) -> Option<IpAddr> {
    if bytes.len() < 16 {
        return None;
    }
    let declared_length = bytes[0] as usize;
    if declared_length != 0 && declared_length > bytes.len() {
        return None;
    }
    if bytes[1] == APPLE_AF_INET && (declared_length == 0 || declared_length >= 16) {
        return Some(IpAddr::V4(Ipv4Addr::new(bytes[4], bytes[5], bytes[6], bytes[7])));
    }
    if bytes.len() >= 28 && bytes[1] == APPLE_AF_INET6 && (declared_length == 0 || declared_length >= 28) {
        let mut octets = [0u8; 16];
        octets.copy_from_slice(&bytes[8..24]);
        return Some(IpAddr::V6(Ipv6Addr::from(octets)));
    }
    None
}

fn is_loopback_target(hostname: Option<&str>, addresses: &[Vec<u8>]) -> bool {
    if let Some(name) = hostname {
        if name.eq_ignore_ascii_case("localhost") {
            return true;
        }
        if let Ok(ip) = name.parse::<IpAddr>() {
            return ip.is_loopback();
        }
    }
    addresses
        .iter()
        .filter_map(|raw| decode_sockaddr(raw))
        .any(|ip| ip.is_loopback())
}

fn resolve_addresses(hostname: Option<&str>, existing: &[Vec<u8>]) -> Vec<Vec<u8>> {
    if !existing.is_empty() {
        return existing.to_vec();
    }
    let Some(name) = hostname else {
        return Vec::new();
    };
    if let Ok(ip) = name.parse::<IpAddr>() {
        return vec![encode_sockaddr(ip, 0)];
    }
    if name.eq_ignore_ascii_case("localhost") {
        return vec![encode_sockaddr(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)];
    }
    if global_mode() == OfflineMode::Record {
        if let Ok(resolved) = (name, 0u16).to_socket_addrs() {
            return resolved.map(encode_socket_address).collect();
        }
    }
    Vec::new()
}

fn resolve_names(hostname: Option<&str>, existing: &[Vec<u8>]) -> Vec<String> {
    if let Some(name) = hostname {
        if !name.is_empty() {
            return vec![name.to_string()];
        }
    }
    existing
        .iter()
        .filter_map(|raw| decode_sockaddr(raw))
        .map(|ip| {
            if ip.is_loopback() {
                "localhost".to_string()
            } else {
                ip.to_string()
            }
        })
        .collect()
}

fn compute_reachability_flags(hostname: Option<&str>, existing: &[Vec<u8>]) -> u32 {
    if is_loopback_target(hostname, existing) || global_mode() != OfflineMode::Off {
        REACHABILITY_FLAG_REACHABLE
    } else {
        0
    }
}
