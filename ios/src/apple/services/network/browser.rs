//! Network framework Bonjour browser (`nw_browser_t`), browse descriptors, and browse results.
//!
//! Used by `super::register` and `super::connection_io` (which notifies active browsers when local
//! listeners publish or withdraw services). Uses `super::{connection_io, endpoints, interfaces,
//! support, text_records}`, `crate::apple::shared::counted`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach::BlockHeader`, and `crate::loader::symbols`.
//!
//! Main parts, in order: browser state and change-flag constants, data types and global tables,
//! `register`, in-process Bonjour notifications, browse descriptor/result C API, and browser
//! lifecycle C API.

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::{Mutex, OnceLock};

use super::connection_io;
use super::endpoints::create_bonjour_endpoint_rust;
use super::interfaces::create_loopback_interface;
use super::support::{copy_block, define_network_class, dispatch_closure, read_cstring, release_block};
use super::text_records;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

const BROWSER_STATE_READY: i32 = 1;
const BROWSER_STATE_CANCELLED: i32 = 3;

const CHANGE_IDENTICAL: u64 = 0x01;
const CHANGE_RESULT_ADDED: u64 = 0x02;
const CHANGE_RESULT_REMOVED: u64 = 0x04;
const CHANGE_RECORD_CHANGED: u64 = 0x20;

const APPLICATION_SERVICE_TYPE: &str = "_applicationservice";

#[derive(Clone)]
struct DescriptorState {
    service_type: CString,
    domain: CString,
    application_service: Option<CString>,
    include_text_record: bool,
}

#[derive(Clone)]
struct BrowseResultState {
    domain: String,
    service_type: String,
    name: String,
    text_record: Option<Vec<u8>>,
}

struct BrowserState {
    descriptor: Id,
    parameters: Id,
    queue: usize,
    state_handler: usize,
    results_handler: usize,
    started: bool,
    cancelled: bool,
    known_results: HashMap<(String, String, String), Id>,
}

static DESCRIPTOR_CLASS: OnceLock<Class> = OnceLock::new();
static RESULT_CLASS: OnceLock<Class> = OnceLock::new();
static BROWSER_CLASS: OnceLock<Class> = OnceLock::new();

fn descriptors() -> &'static Mutex<HashMap<Id, DescriptorState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, DescriptorState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn browse_results() -> &'static Mutex<HashMap<Id, BrowseResultState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, BrowseResultState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn browsers() -> &'static Mutex<HashMap<Id, BrowserState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, BrowserState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all `nw_browse_descriptor_*`, `nw_browse_result_*`, and `nw_browser_*` calls.
pub(super) fn register(registry: &mut Registry) {
    DESCRIPTOR_CLASS
        .set(define_network_class("OS_nw_browse_descriptor"))
        .ok();
    RESULT_CLASS.set(define_network_class("OS_nw_browse_result")).ok();
    BROWSER_CLASS.set(define_network_class("OS_nw_browser")).ok();

    for (name, function) in [
        (
            "nw_browse_descriptor_create_bonjour_service",
            descriptor_create_bonjour as usize,
        ),
        (
            "nw_browse_descriptor_create_application_service",
            descriptor_create_application as usize,
        ),
        (
            "nw_browse_descriptor_set_include_txt_record",
            descriptor_set_include_text as usize,
        ),
        (
            "nw_browse_descriptor_get_include_txt_record",
            descriptor_get_include_text as usize,
        ),
        (
            "nw_browse_descriptor_get_bonjour_service_type",
            descriptor_get_service_type as usize,
        ),
        (
            "nw_browse_descriptor_get_bonjour_service_domain",
            descriptor_get_domain as usize,
        ),
        (
            "nw_browse_descriptor_get_application_service_name",
            descriptor_get_application_name as usize,
        ),
        ("nw_browse_result_copy_endpoint", result_copy_endpoint as usize),
        ("nw_browse_result_copy_txt_record_object", result_copy_text as usize),
        ("nw_browse_result_get_changes", result_get_changes as usize),
        (
            "nw_browse_result_get_interfaces_count",
            result_get_interfaces_count as usize,
        ),
        (
            "nw_browse_result_enumerate_interfaces",
            result_enumerate_interfaces as usize,
        ),
        ("nw_browser_create", browser_create as usize),
        ("nw_browser_copy_browse_descriptor", browser_copy_descriptor as usize),
        ("nw_browser_copy_parameters", browser_copy_parameters as usize),
        ("nw_browser_set_queue", browser_set_queue as usize),
        (
            "nw_browser_set_state_changed_handler",
            browser_set_state_handler as usize,
        ),
        (
            "nw_browser_set_browse_results_changed_handler",
            browser_set_results_handler as usize,
        ),
        ("nw_browser_start", browser_start as usize),
        ("nw_browser_cancel", browser_cancel as usize),
    ] {
        registry.function(name, function);
    }
}

/// Notifies active browsers matching `(domain, service_type)` that a local service was published.
pub(super) fn notify_service_added(domain: &str, service_type: &str, name: &str, record_bytes: &[u8]) {
    let key = (domain.to_string(), service_type.to_string(), name.to_string());
    let pending = collect_matching_browser_updates(&key, Some(record_bytes.to_vec()));
    for (queue, handler, previous, current) in pending {
        deliver_result_change(queue, handler, previous, current, true);
    }
}

/// Notifies active browsers matching `(domain, service_type)` that a local service was withdrawn.
pub(super) fn notify_service_removed(domain: &str, service_type: &str, name: &str) {
    let key = (domain.to_string(), service_type.to_string(), name.to_string());
    let pending = collect_matching_browser_updates(&key, None);
    for (queue, handler, previous, current) in pending {
        deliver_result_change(queue, handler, previous, current, true);
    }
}

fn collect_matching_browser_updates(
    key: &(String, String, String),
    added_record: Option<Vec<u8>>,
) -> Vec<(usize, usize, Id, Id)> {
    let mut updates = Vec::new();
    let mut browser_table = browsers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let descriptor_table = descriptors().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for state in browser_table.values_mut() {
        if !state.started || state.cancelled || state.results_handler == 0 {
            continue;
        }
        let Some(descriptor) = descriptor_table.get(&state.descriptor) else {
            continue;
        };
        if !descriptor_matches(descriptor, &key.0, &key.1, &key.2) {
            continue;
        }
        let handler = copy_block(state.results_handler);
        match &added_record {
            Some(record_bytes) => {
                let record = descriptor.include_text_record.then(|| record_bytes.clone());
                let fresh = allocate_result(BrowseResultState {
                    domain: key.0.clone(),
                    service_type: key.1.clone(),
                    name: key.2.clone(),
                    text_record: record,
                });
                let previous = state
                    .known_results
                    .insert(key.clone(), counted::retain(fresh))
                    .unwrap_or(0);
                updates.push((state.queue, handler, previous, fresh));
            }
            None => {
                if let Some(previous) = state.known_results.remove(key) {
                    updates.push((state.queue, handler, previous, 0));
                } else {
                    release_block(handler);
                }
            }
        }
    }
    updates
}

fn descriptor_matches(descriptor: &DescriptorState, domain: &str, service_type: &str, name: &str) -> bool {
    if let Some(application) = &descriptor.application_service {
        return service_type == APPLICATION_SERVICE_TYPE && application.to_string_lossy() == name;
    }
    let wanted_type = descriptor.service_type.to_string_lossy();
    let wanted_domain = descriptor.domain.to_string_lossy();
    let domain_ok = wanted_domain.is_empty() || wanted_domain.eq_ignore_ascii_case(domain);
    domain_ok && wanted_type.eq_ignore_ascii_case(service_type)
}

fn deliver_result_change(queue: usize, handler: usize, previous: Id, current: Id, complete: bool) {
    if handler == 0 {
        if previous != 0 {
            counted::release(previous);
        }
        if current != 0 {
            counted::release(current);
        }
        return;
    }
    dispatch_closure(queue, move || {
        let invoke: extern "C" fn(usize, Id, Id, bool) =
            unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        invoke(handler, previous, current, complete);
        if previous != 0 {
            counted::release(previous);
        }
        if current != 0 {
            counted::release(current);
        }
        release_block(handler);
    });
}

fn allocate_result(state: BrowseResultState) -> Id {
    let Some(&class) = RESULT_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    browse_results()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_result);
    object_id
}

fn clean_up_result(object_id: Id) {
    browse_results()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

fn clean_up_descriptor(object_id: Id) {
    descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

fn clean_up_browser(object_id: Id) {
    let removed = browsers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.descriptor != 0 {
            counted::release(state.descriptor);
        }
        if state.parameters != 0 {
            counted::release(state.parameters);
        }
        if state.queue != 0 {
            counted::release(state.queue);
        }
        release_block(state.state_handler);
        release_block(state.results_handler);
        for (_, result) in state.known_results {
            if result != 0 {
                counted::release(result);
            }
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn descriptor_create_bonjour(service_type: *const libc::c_char, domain: *const libc::c_char) -> Id {
    let Some(type_text) = read_cstring(service_type) else {
        return 0;
    };
    let Ok(service_type_name) = CString::new(type_text) else {
        return 0;
    };
    let domain_text = read_cstring(domain).unwrap_or_else(|| "local.".to_string());
    let domain_name = CString::new(domain_text).unwrap_or_default();
    allocate_descriptor(DescriptorState {
        service_type: service_type_name,
        domain: domain_name,
        application_service: None,
        include_text_record: false,
    })
}

extern "C" fn descriptor_create_application(name: *const libc::c_char) -> Id {
    let Some(name_text) = read_cstring(name) else {
        return 0;
    };
    let Ok(application_name) = CString::new(name_text) else {
        return 0;
    };
    allocate_descriptor(DescriptorState {
        service_type: CString::new(APPLICATION_SERVICE_TYPE).unwrap_or_default(),
        domain: CString::new("local.").unwrap_or_default(),
        application_service: Some(application_name),
        include_text_record: false,
    })
}

fn allocate_descriptor(state: DescriptorState) -> Id {
    let Some(&class) = DESCRIPTOR_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_descriptor);
    object_id
}

extern "C" fn descriptor_set_include_text(descriptor: Id, include: bool) {
    if let Some(state) = descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&descriptor)
    {
        state.include_text_record = include;
    }
}

extern "C" fn descriptor_get_include_text(descriptor: Id) -> bool {
    descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&descriptor)
        .is_some_and(|state| state.include_text_record)
}

extern "C" fn descriptor_get_service_type(descriptor: Id) -> *const libc::c_char {
    descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&descriptor)
        .map_or(std::ptr::null(), |state| state.service_type.as_ptr())
}

extern "C" fn descriptor_get_domain(descriptor: Id) -> *const libc::c_char {
    descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&descriptor)
        .map_or(std::ptr::null(), |state| state.domain.as_ptr())
}

extern "C" fn descriptor_get_application_name(descriptor: Id) -> *const libc::c_char {
    descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&descriptor)
        .and_then(|state| state.application_service.as_ref().map(|name| name.as_ptr()))
        .unwrap_or(std::ptr::null())
}

extern "C" fn result_copy_endpoint(result: Id) -> Id {
    let found = browse_results()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&result)
        .cloned();
    found.map_or(0, |state| {
        create_bonjour_endpoint_rust(&state.name, &state.service_type, &state.domain)
    })
}

extern "C" fn result_copy_text(result: Id) -> Id {
    let bytes = browse_results()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&result)
        .and_then(|state| state.text_record.clone());
    bytes.map_or(0, text_records::create_from_wire_bytes)
}

extern "C" fn result_get_changes(old_result: Id, new_result: Id) -> u64 {
    match (old_result, new_result) {
        (0, 0) => 0,
        (0, _) => CHANGE_RESULT_ADDED,
        (_, 0) => CHANGE_RESULT_REMOVED,
        (old_id, new_id) => {
            let table = browse_results().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let (Some(old_state), Some(new_state)) = (table.get(&old_id), table.get(&new_id)) else {
                return CHANGE_IDENTICAL;
            };
            if old_state.text_record != new_state.text_record {
                CHANGE_RECORD_CHANGED
            } else {
                CHANGE_IDENTICAL
            }
        }
    }
}

extern "C" fn result_get_interfaces_count(result: Id) -> usize {
    usize::from(
        browse_results()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(&result),
    )
}

extern "C" fn result_enumerate_interfaces(result: Id, block: usize) {
    if result == 0 || block == 0 {
        return;
    }
    let exists = browse_results()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(&result);
    if !exists {
        return;
    }
    let interface = create_loopback_interface();
    let invoke: extern "C" fn(usize, Id) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let _ = invoke(block, interface);
    counted::release(interface);
}

extern "C" fn browser_create(descriptor: Id, parameters: Id) -> Id {
    if descriptor == 0 {
        return 0;
    }
    let Some(&class) = BROWSER_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    counted::retain(descriptor);
    if parameters != 0 {
        counted::retain(parameters);
    }
    browsers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            BrowserState {
                descriptor,
                parameters,
                queue: 0,
                state_handler: 0,
                results_handler: 0,
                started: false,
                cancelled: false,
                known_results: HashMap::new(),
            },
        );
    counted::track(object_id, clean_up_browser);
    object_id
}

extern "C" fn browser_copy_descriptor(browser: Id) -> Id {
    let found = browsers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&browser)
        .map_or(0, |state| state.descriptor);
    if found != 0 {
        counted::retain(found);
    }
    found
}

extern "C" fn browser_copy_parameters(browser: Id) -> Id {
    let found = browsers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&browser)
        .map_or(0, |state| state.parameters);
    if found != 0 {
        counted::retain(found);
    }
    found
}

extern "C" fn browser_set_queue(browser: Id, queue: usize) {
    if queue != 0 {
        counted::retain(queue);
    }
    let previous = match browsers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&browser)
    {
        Some(state) if !state.cancelled => std::mem::replace(&mut state.queue, queue),
        _ => queue,
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn browser_set_state_handler(browser: Id, handler: usize) {
    let copied = copy_block(handler);
    let previous = match browsers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&browser)
    {
        Some(state) if !state.cancelled => std::mem::replace(&mut state.state_handler, copied),
        _ => copied,
    };
    release_block(previous);
}

extern "C" fn browser_set_results_handler(browser: Id, handler: usize) {
    let copied = copy_block(handler);
    let previous = match browsers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&browser)
    {
        Some(state) if !state.cancelled => std::mem::replace(&mut state.results_handler, copied),
        _ => copied,
    };
    release_block(previous);
}

extern "C" fn browser_start(browser: Id) {
    let existing_services = connection_io::list_local_bonjour();
    let (queue, state_handler, results_handler, initial_results) = {
        let mut browser_table = browsers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = browser_table.get_mut(&browser) else {
            return;
        };
        if state.started || state.cancelled {
            return;
        }
        state.started = true;
        let descriptor = descriptors()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&state.descriptor)
            .cloned();
        let mut initial = Vec::new();
        if let Some(descriptor) = descriptor {
            for (domain, service_type, name, record_bytes) in existing_services {
                if !descriptor_matches(&descriptor, &domain, &service_type, &name) {
                    continue;
                }
                let result = allocate_result(BrowseResultState {
                    domain: domain.clone(),
                    service_type: service_type.clone(),
                    name: name.clone(),
                    text_record: descriptor.include_text_record.then_some(record_bytes),
                });
                state
                    .known_results
                    .insert((domain, service_type, name), counted::retain(result));
                initial.push(result);
            }
        }
        (
            state.queue,
            copy_block(state.state_handler),
            copy_block(state.results_handler),
            initial,
        )
    };

    if state_handler != 0 {
        dispatch_closure(queue, move || {
            let invoke: extern "C" fn(usize, i32, Id) =
                unsafe { std::mem::transmute((*(state_handler as *const BlockHeader)).invoke) };
            invoke(state_handler, BROWSER_STATE_READY, 0);
            release_block(state_handler);
        });
    }
    let total = initial_results.len();
    for (index, result) in initial_results.into_iter().enumerate() {
        let complete = index + 1 == total;
        deliver_result_change(queue, copy_block(results_handler), 0, result, complete);
    }
    release_block(results_handler);
}

extern "C" fn browser_cancel(browser: Id) {
    let (queue, state_handler, dropped_results) = {
        let mut table = browsers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&browser) else {
            return;
        };
        if state.cancelled {
            return;
        }
        state.cancelled = true;
        let handler = std::mem::replace(&mut state.state_handler, 0);
        let old_results = std::mem::replace(&mut state.results_handler, 0);
        release_block(old_results);
        let dropped: Vec<Id> = state.known_results.drain().map(|(_, result)| result).collect();
        (state.queue, handler, dropped)
    };
    for result in dropped_results {
        if result != 0 {
            counted::release(result);
        }
    }
    if state_handler != 0 {
        dispatch_closure(queue, move || {
            let invoke: extern "C" fn(usize, i32, Id) =
                unsafe { std::mem::transmute((*(state_handler as *const BlockHeader)).invoke) };
            invoke(state_handler, BROWSER_STATE_CANCELLED, 0);
            release_block(state_handler);
        });
    }
}
