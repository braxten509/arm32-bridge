//! `CFNetServiceBrowser` and `CFNetServiceMonitor` Bonjour discovery and TXT record watchers.
//!
//! Used by `super::register` and `super::network_services` to provide the remaining 15 browser and
//! monitor functions from `CFNetServices.h` against the in-process service directory.
//!
//! Uses `super::{network_constants, network_services}`, `crate::apple::core_data::{data, run_loop,
//! string}`, `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: browser and monitor state tables, `register`, `notify_text_record_monitors`,
//! `CFNetServiceBrowser*` functions (8), and `CFNetServiceMonitor*` functions (7).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::network_constants::{
    write_stream_error, CFStreamError, ClientContext, OwnedClientContext, ERROR_DOMAIN_NET_SERVICES,
    NET_SERVICE_ERROR_BAD_ARGUMENT,
};
use super::network_services::{self, RegisteredRecord};
use crate::apple::core_data::{data, run_loop, string};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;
const FLAG_IS_DOMAIN: usize = 2;
const FLAG_IS_DEFAULT: usize = 4;
const MONITOR_TYPE_TEXT_RECORD: i32 = 1;

type NetServiceBrowserCallback = extern "C" fn(Id, usize, Id, *mut CFStreamError, usize);
type NetServiceMonitorCallback = extern "C" fn(Id, Id, i32, Id, *mut CFStreamError, usize);

struct BrowserState {
    callback: Option<NetServiceBrowserCallback>,
    client: OwnedClientContext,
    client_generation: u64,
    scheduled_count: usize,
    searching: bool,
}

struct MonitorState {
    service: Id,
    callback: Option<NetServiceMonitorCallback>,
    client: OwnedClientContext,
    client_generation: u64,
    scheduled_count: usize,
    monitoring_text_record: bool,
}

static BROWSER_CLASS: OnceLock<Class> = OnceLock::new();
static BROWSER_TYPE_ID: OnceLock<usize> = OnceLock::new();
static MONITOR_CLASS: OnceLock<Class> = OnceLock::new();
static MONITOR_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn browsers() -> &'static Mutex<HashMap<Id, BrowserState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, BrowserState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn monitors() -> &'static Mutex<HashMap<Id, MonitorState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, MonitorState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `CFNetServiceBrowser*` (8) and `CFNetServiceMonitor*` (7) C functions.
pub(super) fn register(registry: &mut Registry) {
    let browser_class = object::define_class("CFNetServiceBrowser", "NSObject", INSTANCE_SIZE);
    let browser_type_id = type_ids::bind_counted_class(browser_class);
    BROWSER_CLASS.set(browser_class).ok();
    BROWSER_TYPE_ID.set(browser_type_id).ok();

    let monitor_class = object::define_class("CFNetServiceMonitor", "NSObject", INSTANCE_SIZE);
    let monitor_type_id = type_ids::bind_counted_class(monitor_class);
    MONITOR_CLASS.set(monitor_class).ok();
    MONITOR_TYPE_ID.set(monitor_type_id).ok();

    registry.function(
        "CFNetServiceBrowserGetTypeID",
        cf_net_service_browser_get_type_id as usize,
    );
    registry.function("CFNetServiceBrowserCreate", cf_net_service_browser_create as usize);
    registry.function(
        "CFNetServiceBrowserInvalidate",
        cf_net_service_browser_invalidate as usize,
    );
    registry.function(
        "CFNetServiceBrowserSearchForDomains",
        cf_net_service_browser_search_domains as usize,
    );
    registry.function(
        "CFNetServiceBrowserSearchForServices",
        cf_net_service_browser_search_services as usize,
    );
    registry.function(
        "CFNetServiceBrowserStopSearch",
        cf_net_service_browser_stop_search as usize,
    );
    registry.function(
        "CFNetServiceBrowserScheduleWithRunLoop",
        cf_net_service_browser_schedule as usize,
    );
    registry.function(
        "CFNetServiceBrowserUnscheduleFromRunLoop",
        cf_net_service_browser_unschedule as usize,
    );

    registry.function(
        "CFNetServiceMonitorGetTypeID",
        cf_net_service_monitor_get_type_id as usize,
    );
    registry.function("CFNetServiceMonitorCreate", cf_net_service_monitor_create as usize);
    registry.function(
        "CFNetServiceMonitorInvalidate",
        cf_net_service_monitor_invalidate as usize,
    );
    registry.function("CFNetServiceMonitorStart", cf_net_service_monitor_start as usize);
    registry.function("CFNetServiceMonitorStop", cf_net_service_monitor_stop as usize);
    registry.function(
        "CFNetServiceMonitorScheduleWithRunLoop",
        cf_net_service_monitor_schedule as usize,
    );
    registry.function(
        "CFNetServiceMonitorUnscheduleFromRunLoop",
        cf_net_service_monitor_unschedule as usize,
    );
}

/// Schedules TXT record monitor callbacks for any active monitor watching `service`.
pub(super) fn notify_text_record_monitors(service: Id, record_bytes: &[u8]) {
    let targets: Vec<(Id, NetServiceMonitorCallback, OwnedClientContext, u64)> = {
        let table = monitors().lock().unwrap_or_else(|poison| poison.into_inner());
        table
            .iter()
            .filter_map(|(&monitor_id, state)| {
                if state.service == service && state.monitoring_text_record && state.scheduled_count > 0 {
                    state
                        .callback
                        .map(|callback| (monitor_id, callback, state.client.clone(), state.client_generation))
                } else {
                    None
                }
            })
            .collect()
    };
    if targets.is_empty() {
        return;
    }
    let payload = record_bytes.to_vec();
    for (monitor_id, callback, client_handle, expected_generation) in targets {
        let bytes_copy = payload.clone();
        counted::retain(monitor_id);
        counted::retain(service);
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            let still_active = monitors()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .get(&monitor_id)
                .is_some_and(|state| {
                    state.client_generation == expected_generation
                        && state.monitoring_text_record
                        && state.callback.is_some()
                });
            if still_active {
                let record_data = data::make(&bytes_copy);
                let mut stream_error = CFStreamError::NONE;
                callback(
                    monitor_id,
                    service,
                    MONITOR_TYPE_TEXT_RECORD,
                    record_data,
                    &mut stream_error,
                    client_handle.info(),
                );
                counted::release(record_data);
            }
            client_handle.release_now();
            counted::release(service);
            counted::release(monitor_id);
        })));
    }
}

fn clean_up_browser(object_id: Id) {
    let removed = browsers()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        state.client.release_now();
    }
    runtime::object_finished(object_id);
}

fn clean_up_monitor(object_id: Id) {
    let removed = monitors()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.service != 0 {
            counted::release(state.service);
        }
        state.client.release_now();
    }
    runtime::object_finished(object_id);
}

extern "C" fn cf_net_service_browser_get_type_id() -> usize {
    *BROWSER_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_net_service_browser_create(
    _allocator: usize,
    callback: Option<NetServiceBrowserCallback>,
    client_context: *const ClientContext,
) -> Id {
    let Some(&class) = BROWSER_CLASS.get() else {
        return 0;
    };
    let owned_client = OwnedClientContext::from_pointer(client_context);
    let object_id = runtime::alloc_instance(class);
    browsers().lock().unwrap_or_else(|poison| poison.into_inner()).insert(
        object_id,
        BrowserState {
            callback,
            client: owned_client,
            client_generation: 0,
            scheduled_count: 0,
            searching: false,
        },
    );
    counted::track(object_id, clean_up_browser);
    object_id
}

extern "C" fn cf_net_service_browser_invalidate(browser: Id) {
    let old_client = {
        let mut table = browsers().lock().unwrap_or_else(|poison| poison.into_inner());
        table.get_mut(&browser).map(|state| {
            state.callback = None;
            state.searching = false;
            state.client_generation = state.client_generation.wrapping_add(1);
            std::mem::take(&mut state.client)
        })
    };
    if let Some(client) = old_client {
        client.release_now();
    }
}

extern "C" fn cf_net_service_browser_search_domains(
    browser: Id,
    _registration_domains: bool,
    error: *mut CFStreamError,
) -> bool {
    let delivery = {
        let mut table = browsers().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = table.get_mut(&browser) else {
            write_stream_error(
                error,
                CFStreamError::new(ERROR_DOMAIN_NET_SERVICES as isize, NET_SERVICE_ERROR_BAD_ARGUMENT),
            );
            return false;
        };
        state.searching = true;
        (
            state.callback,
            state.client.clone(),
            state.client_generation,
            state.scheduled_count > 0,
        )
    };
    let (callback, client_handle, expected_generation, is_scheduled) = delivery;
    write_stream_error(error, CFStreamError::NONE);
    if let (Some(callback), true) = (callback, is_scheduled) {
        counted::retain(browser);
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            let still_active = browsers()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .get(&browser)
                .is_some_and(|state| {
                    state.client_generation == expected_generation && state.searching && state.callback.is_some()
                });
            if still_active {
                let local_domain = string::make("local.");
                let mut callback_error = CFStreamError::NONE;
                callback(
                    browser,
                    FLAG_IS_DOMAIN | FLAG_IS_DEFAULT,
                    local_domain,
                    &mut callback_error,
                    client_handle.info(),
                );
                counted::release(local_domain);
            }
            client_handle.release_now();
            counted::release(browser);
        })));
    } else {
        client_handle.release_now();
    }
    true
}

extern "C" fn cf_net_service_browser_search_services(
    browser: Id,
    domain: Id,
    service_type: Id,
    error: *mut CFStreamError,
) -> bool {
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
        String::new()
    } else {
        string::get(service_type)
    };
    let delivery = {
        let mut table = browsers().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = table.get_mut(&browser) else {
            write_stream_error(
                error,
                CFStreamError::new(ERROR_DOMAIN_NET_SERVICES as isize, NET_SERVICE_ERROR_BAD_ARGUMENT),
            );
            return false;
        };
        state.searching = true;
        (
            state.callback,
            state.client.clone(),
            state.client_generation,
            state.scheduled_count > 0,
        )
    };
    let (callback, client_handle, expected_generation, is_scheduled) = delivery;
    write_stream_error(error, CFStreamError::NONE);
    let matches: Vec<RegisteredRecord> = network_services::directory()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .iter()
        .filter(|record| record.domain == domain_text && record.service_type == type_text)
        .cloned()
        .collect();
    if let (Some(callback), true) = (callback, is_scheduled) {
        for record in matches {
            let entry_client = client_handle.clone();
            counted::retain(browser);
            run_loop::post(run_loop::Work::Native(Box::new(move || {
                let still_active = browsers()
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .get(&browser)
                    .is_some_and(|state| {
                        state.client_generation == expected_generation && state.searching && state.callback.is_some()
                    });
                if still_active {
                    let discovered = network_services::create_discovered_service(record);
                    let mut callback_error = CFStreamError::NONE;
                    callback(browser, 0, discovered, &mut callback_error, entry_client.info());
                    counted::release(discovered);
                }
                entry_client.release_now();
                counted::release(browser);
            })));
        }
    }
    client_handle.release_now();
    true
}

extern "C" fn cf_net_service_browser_stop_search(browser: Id, error: *mut CFStreamError) {
    let mut table = browsers().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&browser) {
        state.searching = false;
        state.client_generation = state.client_generation.wrapping_add(1);
    }
    write_stream_error(error, CFStreamError::NONE);
}

extern "C" fn cf_net_service_browser_schedule(browser: Id, _run_loop: Id, _mode: Id) {
    let mut table = browsers().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&browser) {
        state.scheduled_count = state.scheduled_count.saturating_add(1);
    }
}

extern "C" fn cf_net_service_browser_unschedule(browser: Id, _run_loop: Id, _mode: Id) {
    let mut table = browsers().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&browser) {
        state.scheduled_count = state.scheduled_count.saturating_sub(1);
    }
}

extern "C" fn cf_net_service_monitor_get_type_id() -> usize {
    *MONITOR_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_net_service_monitor_create(
    _allocator: usize,
    service: Id,
    callback: Option<NetServiceMonitorCallback>,
    client_context: *const ClientContext,
) -> Id {
    let Some(&class) = MONITOR_CLASS.get() else {
        return 0;
    };
    if service == 0 {
        return 0;
    }
    counted::retain(service);
    let owned_client = OwnedClientContext::from_pointer(client_context);
    let object_id = runtime::alloc_instance(class);
    monitors().lock().unwrap_or_else(|poison| poison.into_inner()).insert(
        object_id,
        MonitorState {
            service,
            callback,
            client: owned_client,
            client_generation: 0,
            scheduled_count: 0,
            monitoring_text_record: false,
        },
    );
    counted::track(object_id, clean_up_monitor);
    object_id
}

extern "C" fn cf_net_service_monitor_invalidate(monitor: Id) {
    let old_client = {
        let mut table = monitors().lock().unwrap_or_else(|poison| poison.into_inner());
        table.get_mut(&monitor).map(|state| {
            state.callback = None;
            state.monitoring_text_record = false;
            state.client_generation = state.client_generation.wrapping_add(1);
            std::mem::take(&mut state.client)
        })
    };
    if let Some(client) = old_client {
        client.release_now();
    }
}

extern "C" fn cf_net_service_monitor_start(monitor: Id, record_type: i32, error: *mut CFStreamError) -> bool {
    if record_type != MONITOR_TYPE_TEXT_RECORD {
        write_stream_error(
            error,
            CFStreamError::new(ERROR_DOMAIN_NET_SERVICES as isize, NET_SERVICE_ERROR_BAD_ARGUMENT),
        );
        return false;
    }
    let mut table = monitors().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = table.get_mut(&monitor) else {
        write_stream_error(
            error,
            CFStreamError::new(ERROR_DOMAIN_NET_SERVICES as isize, NET_SERVICE_ERROR_BAD_ARGUMENT),
        );
        return false;
    };
    state.monitoring_text_record = true;
    write_stream_error(error, CFStreamError::NONE);
    true
}

extern "C" fn cf_net_service_monitor_stop(monitor: Id, error: *mut CFStreamError) {
    let mut table = monitors().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&monitor) {
        state.monitoring_text_record = false;
    }
    write_stream_error(error, CFStreamError::NONE);
}

extern "C" fn cf_net_service_monitor_schedule(monitor: Id, _run_loop: Id, _mode: Id) {
    let mut table = monitors().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&monitor) {
        state.scheduled_count = state.scheduled_count.saturating_add(1);
    }
}

extern "C" fn cf_net_service_monitor_unschedule(monitor: Id, _run_loop: Id, _mode: Id) {
    let mut table = monitors().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&monitor) {
        state.scheduled_count = state.scheduled_count.saturating_sub(1);
    }
}
