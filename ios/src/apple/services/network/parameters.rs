//! Network framework connection and listener parameters (`nw_parameters_t`).
//!
//! Used by `super::register`, `super::connections`, and `super::listeners` to store protocol
//! stacks, local endpoint bindings, required and prohibited interfaces/interface types, and
//! transport/DNS/proxy flags.
//!
//! Uses `super::{endpoints, protocols, support}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach::BlockHeader`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: default parameter constants, `ParametersState` and `ParametersSnapshot`,
//! `register`, internal snapshot helper, and all 32 `nw_parameters_*` C entry points.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::endpoints::{self, EndpointKind};
use super::interfaces::{self, InterfaceRecord, INTERFACE_TYPE_OTHER};
use super::protocols::{self, ProtocolStackSnapshot};
use super::support::define_network_class;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

const SERVICE_CLASS_BEST_EFFORT: u32 = 0;
const MULTIPATH_SERVICE_DISABLED: u32 = 0;
const EXPIRED_DNS_BEHAVIOR_DEFAULT: u32 = 0;

struct ParametersState {
    protocol_stack: Id,
    local_endpoint: Id,
    required_interface: Id,
    required_interface_type: i32,
    prohibited_interface_types: Vec<i32>,
    prohibited_interfaces: Vec<Id>,
    prohibit_expensive: bool,
    reuse_local_address: bool,
    fast_open_enabled: bool,
    service_class: u32,
    multipath_service: u32,
    include_peer_to_peer: bool,
    local_only: bool,
    prefer_no_proxy: bool,
    expired_dns_behavior: u32,
}

/// Owned `+1` copy of `nw_parameters_t` kept inside `ParametersSnapshot` for `nw_framer_copy_parameters`.
pub(super) struct RetainedParametersHandle(pub(super) Id);

impl Drop for RetainedParametersHandle {
    fn drop(&mut self) {
        if self.0 != 0 {
            counted::release(self.0);
        }
    }
}

#[derive(Clone)]
pub(super) struct ParametersSnapshot {
    pub(super) handle: Option<Arc<RetainedParametersHandle>>,
    pub(super) stack: ProtocolStackSnapshot,
    pub(super) local_endpoint: Option<EndpointKind>,
    pub(super) required_interface: Option<InterfaceRecord>,
    pub(super) required_interface_type: i32,
    pub(super) prohibited_interface_types: Vec<i32>,
    pub(super) prohibited_interfaces: Vec<InterfaceRecord>,
    pub(super) reuse_local_address: bool,
    pub(super) service_class: u32,
    pub(super) local_only: bool,
}

impl Default for ParametersSnapshot {
    fn default() -> Self {
        Self {
            handle: None,
            stack: protocols::stack_snapshot(0),
            local_endpoint: None,
            required_interface: None,
            required_interface_type: INTERFACE_TYPE_OTHER,
            prohibited_interface_types: Vec::new(),
            prohibited_interfaces: Vec::new(),
            reuse_local_address: false,
            service_class: SERVICE_CLASS_BEST_EFFORT,
            local_only: false,
        }
    }
}

static PARAMETERS_CLASS: OnceLock<Class> = OnceLock::new();

fn parameters_table() -> &'static Mutex<HashMap<Id, ParametersState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ParametersState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all 32 `nw_parameters_*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    PARAMETERS_CLASS.set(define_network_class("OS_nw_parameters")).ok();

    registry.function("nw_parameters_create", parameters_create as usize);
    registry.function("nw_parameters_copy", parameters_copy as usize);
    registry.function(
        "nw_parameters_copy_default_protocol_stack",
        parameters_copy_default_protocol_stack as usize,
    );
    registry.function(
        "nw_parameters_set_local_endpoint",
        parameters_set_local_endpoint as usize,
    );
    registry.function(
        "nw_parameters_copy_local_endpoint",
        parameters_copy_local_endpoint as usize,
    );
    registry.function("nw_parameters_require_interface", parameters_require_interface as usize);
    registry.function(
        "nw_parameters_copy_required_interface",
        parameters_copy_required_interface as usize,
    );
    registry.function(
        "nw_parameters_set_required_interface_type",
        parameters_set_required_interface_type as usize,
    );
    registry.function(
        "nw_parameters_get_required_interface_type",
        parameters_get_required_interface_type as usize,
    );
    registry.function(
        "nw_parameters_prohibit_interface_type",
        parameters_prohibit_interface_type as usize,
    );
    registry.function(
        "nw_parameters_clear_prohibited_interface_types",
        parameters_clear_prohibited_interface_types as usize,
    );
    registry.function(
        "nw_parameters_iterate_prohibited_interface_types",
        parameters_iterate_prohibited_interface_types as usize,
    );
    registry.function(
        "nw_parameters_prohibit_interface",
        parameters_prohibit_interface as usize,
    );
    registry.function(
        "nw_parameters_clear_prohibited_interfaces",
        parameters_clear_prohibited_interfaces as usize,
    );
    registry.function(
        "nw_parameters_iterate_prohibited_interfaces",
        parameters_iterate_prohibited_interfaces as usize,
    );
    registry.function(
        "nw_parameters_set_prohibit_expensive",
        parameters_set_prohibit_expensive as usize,
    );
    registry.function(
        "nw_parameters_get_prohibit_expensive",
        parameters_get_prohibit_expensive as usize,
    );
    registry.function(
        "nw_parameters_set_reuse_local_address",
        parameters_set_reuse_local_address as usize,
    );
    registry.function(
        "nw_parameters_get_reuse_local_address",
        parameters_get_reuse_local_address as usize,
    );
    registry.function(
        "nw_parameters_set_fast_open_enabled",
        parameters_set_fast_open_enabled as usize,
    );
    registry.function(
        "nw_parameters_get_fast_open_enabled",
        parameters_get_fast_open_enabled as usize,
    );
    registry.function("nw_parameters_set_service_class", parameters_set_service_class as usize);
    registry.function("nw_parameters_get_service_class", parameters_get_service_class as usize);
    registry.function(
        "nw_parameters_set_multipath_service",
        parameters_set_multipath_service as usize,
    );
    registry.function(
        "nw_parameters_get_multipath_service",
        parameters_get_multipath_service as usize,
    );
    registry.function(
        "nw_parameters_set_include_peer_to_peer",
        parameters_set_include_peer_to_peer as usize,
    );
    registry.function(
        "nw_parameters_get_include_peer_to_peer",
        parameters_get_include_peer_to_peer as usize,
    );
    registry.function("nw_parameters_set_local_only", parameters_set_local_only as usize);
    registry.function("nw_parameters_get_local_only", parameters_get_local_only as usize);
    registry.function(
        "nw_parameters_set_prefer_no_proxy",
        parameters_set_prefer_no_proxy as usize,
    );
    registry.function(
        "nw_parameters_get_prefer_no_proxy",
        parameters_get_prefer_no_proxy as usize,
    );
    registry.function(
        "nw_parameters_set_expired_dns_behavior",
        parameters_set_expired_dns_behavior as usize,
    );
    registry.function(
        "nw_parameters_get_expired_dns_behavior",
        parameters_get_expired_dns_behavior as usize,
    );
}

/// Allocates a `+1` retained default `nw_parameters_t`.
pub(super) fn create_default_parameters() -> Id {
    parameters_create()
}

/// Captures an immutable snapshot of `parameters` for connection or listener setup.
pub(super) fn snapshot(parameters: Id) -> ParametersSnapshot {
    let extracted = {
        let table = parameters_table()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get(&parameters).map(|state| {
            (
                state.protocol_stack,
                state.local_endpoint,
                state.required_interface,
                state.required_interface_type,
                state.prohibited_interface_types.clone(),
                state.prohibited_interfaces.clone(),
                state.reuse_local_address,
                state.service_class,
                state.local_only,
            )
        })
    };
    let Some((
        protocol_stack,
        local_endpoint,
        required_interface,
        required_interface_type,
        prohibited_interface_types,
        prohibited_interfaces,
        reuse_local_address,
        service_class,
        local_only,
    )) = extracted
    else {
        return ParametersSnapshot::default();
    };
    let copied_handle = parameters_copy(parameters);
    ParametersSnapshot {
        handle: (copied_handle != 0).then(|| Arc::new(RetainedParametersHandle(copied_handle))),
        stack: protocols::stack_snapshot(protocol_stack),
        local_endpoint: endpoints::endpoint_kind(local_endpoint),
        required_interface: interfaces::interface_snapshot(required_interface),
        required_interface_type,
        prohibited_interface_types,
        prohibited_interfaces: prohibited_interfaces
            .into_iter()
            .filter_map(interfaces::interface_snapshot)
            .collect(),
        reuse_local_address,
        service_class,
        local_only,
    }
}

fn allocate_parameters(state: ParametersState) -> Id {
    let Some(&class) = PARAMETERS_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    parameters_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_parameters);
    object_id
}

fn clean_up_parameters(object_id: Id) {
    let removed = parameters_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.protocol_stack != 0 {
            counted::release(state.protocol_stack);
        }
        if state.local_endpoint != 0 {
            counted::release(state.local_endpoint);
        }
        if state.required_interface != 0 {
            counted::release(state.required_interface);
        }
        for interface in state.prohibited_interfaces {
            if interface != 0 {
                counted::release(interface);
            }
        }
    }
    super::privacy::forget_extra_parameters(object_id);
    runtime::object_finished(object_id);
}

extern "C" fn parameters_create() -> Id {
    allocate_parameters(ParametersState {
        protocol_stack: protocols::create_default_stack(),
        local_endpoint: 0,
        required_interface: 0,
        required_interface_type: INTERFACE_TYPE_OTHER,
        prohibited_interface_types: Vec::new(),
        prohibited_interfaces: Vec::new(),
        prohibit_expensive: false,
        reuse_local_address: false,
        fast_open_enabled: false,
        service_class: SERVICE_CLASS_BEST_EFFORT,
        multipath_service: MULTIPATH_SERVICE_DISABLED,
        include_peer_to_peer: false,
        local_only: false,
        prefer_no_proxy: false,
        expired_dns_behavior: EXPIRED_DNS_BEHAVIOR_DEFAULT,
    })
}

extern "C" fn parameters_copy(parameters: Id) -> Id {
    let copied = {
        let table = parameters_table()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&parameters) else {
            return 0;
        };
        if state.local_endpoint != 0 {
            counted::retain(state.local_endpoint);
        }
        if state.required_interface != 0 {
            counted::retain(state.required_interface);
        }
        for &interface in &state.prohibited_interfaces {
            if interface != 0 {
                counted::retain(interface);
            }
        }
        (
            state.protocol_stack,
            ParametersState {
                protocol_stack: 0,
                local_endpoint: state.local_endpoint,
                required_interface: state.required_interface,
                required_interface_type: state.required_interface_type,
                prohibited_interface_types: state.prohibited_interface_types.clone(),
                prohibited_interfaces: state.prohibited_interfaces.clone(),
                prohibit_expensive: state.prohibit_expensive,
                reuse_local_address: state.reuse_local_address,
                fast_open_enabled: state.fast_open_enabled,
                service_class: state.service_class,
                multipath_service: state.multipath_service,
                include_peer_to_peer: state.include_peer_to_peer,
                local_only: state.local_only,
                prefer_no_proxy: state.prefer_no_proxy,
                expired_dns_behavior: state.expired_dns_behavior,
            },
        )
    };
    let (source_stack, mut next_state) = copied;
    next_state.protocol_stack = protocols::clone_stack(source_stack);
    allocate_parameters(next_state)
}

pub(super) extern "C" fn parameters_copy_default_protocol_stack(parameters: Id) -> Id {
    let stack = parameters_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&parameters)
        .map_or(0, |state| state.protocol_stack);
    if stack != 0 {
        counted::retain(stack);
    }
    stack
}

extern "C" fn parameters_set_local_endpoint(parameters: Id, local_endpoint: Id) {
    if local_endpoint != 0 {
        counted::retain(local_endpoint);
    }
    let previous = {
        let mut table = parameters_table()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&parameters) {
            Some(state) => std::mem::replace(&mut state.local_endpoint, local_endpoint),
            None => local_endpoint,
        }
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn parameters_copy_local_endpoint(parameters: Id) -> Id {
    let endpoint = parameters_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&parameters)
        .map_or(0, |state| state.local_endpoint);
    if endpoint != 0 {
        counted::retain(endpoint);
    }
    endpoint
}

extern "C" fn parameters_require_interface(parameters: Id, interface: Id) {
    if interface != 0 {
        counted::retain(interface);
    }
    let previous = {
        let mut table = parameters_table()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&parameters) {
            Some(state) => std::mem::replace(&mut state.required_interface, interface),
            None => interface,
        }
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn parameters_copy_required_interface(parameters: Id) -> Id {
    let interface = parameters_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&parameters)
        .map_or(0, |state| state.required_interface);
    if interface != 0 {
        counted::retain(interface);
    }
    interface
}

extern "C" fn parameters_set_required_interface_type(parameters: Id, interface_type: i32) {
    update_parameters(parameters, |state| state.required_interface_type = interface_type);
}

extern "C" fn parameters_get_required_interface_type(parameters: Id) -> i32 {
    read_parameters(parameters, INTERFACE_TYPE_OTHER, |state| state.required_interface_type)
}

extern "C" fn parameters_prohibit_interface_type(parameters: Id, interface_type: i32) {
    update_parameters(parameters, |state| {
        if !state.prohibited_interface_types.contains(&interface_type) {
            state.prohibited_interface_types.push(interface_type);
        }
    });
}

extern "C" fn parameters_clear_prohibited_interface_types(parameters: Id) {
    update_parameters(parameters, |state| state.prohibited_interface_types.clear());
}

extern "C" fn parameters_iterate_prohibited_interface_types(parameters: Id, iterate_block: usize) {
    if parameters == 0 || iterate_block == 0 {
        return;
    }
    let types = parameters_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&parameters)
        .map(|state| state.prohibited_interface_types.clone())
        .unwrap_or_default();
    let invoke: extern "C" fn(usize, i32) -> bool =
        unsafe { std::mem::transmute((*(iterate_block as *const BlockHeader)).invoke) };
    for interface_type in types {
        if !invoke(iterate_block, interface_type) {
            break;
        }
    }
}

extern "C" fn parameters_prohibit_interface(parameters: Id, interface: Id) {
    if parameters == 0 || interface == 0 {
        return;
    }
    counted::retain(interface);
    let mut table = parameters_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&parameters) else {
        drop(table);
        counted::release(interface);
        return;
    };
    if state.prohibited_interfaces.contains(&interface) {
        drop(table);
        counted::release(interface);
        return;
    }
    state.prohibited_interfaces.push(interface);
}

extern "C" fn parameters_clear_prohibited_interfaces(parameters: Id) {
    let removed = {
        let mut table = parameters_table()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get_mut(&parameters)
            .map(|state| std::mem::take(&mut state.prohibited_interfaces))
            .unwrap_or_default()
    };
    for interface in removed {
        if interface != 0 {
            counted::release(interface);
        }
    }
}

extern "C" fn parameters_iterate_prohibited_interfaces(parameters: Id, iterate_block: usize) {
    if parameters == 0 || iterate_block == 0 {
        return;
    }
    let snapshot: Vec<Id> = {
        let table = parameters_table()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&parameters) else {
            return;
        };
        for &interface in &state.prohibited_interfaces {
            counted::retain(interface);
        }
        state.prohibited_interfaces.clone()
    };
    let invoke: extern "C" fn(usize, Id) -> bool =
        unsafe { std::mem::transmute((*(iterate_block as *const BlockHeader)).invoke) };
    for (index, &interface) in snapshot.iter().enumerate() {
        let keep_going = invoke(iterate_block, interface);
        counted::release(interface);
        if !keep_going {
            for &remaining in &snapshot[index + 1..] {
                counted::release(remaining);
            }
            break;
        }
    }
}

extern "C" fn parameters_set_prohibit_expensive(parameters: Id, prohibit_expensive: bool) {
    update_parameters(parameters, |state| state.prohibit_expensive = prohibit_expensive);
}

extern "C" fn parameters_get_prohibit_expensive(parameters: Id) -> bool {
    read_parameters(parameters, false, |state| state.prohibit_expensive)
}

extern "C" fn parameters_set_reuse_local_address(parameters: Id, reuse_local_address: bool) {
    update_parameters(parameters, |state| state.reuse_local_address = reuse_local_address);
}

extern "C" fn parameters_get_reuse_local_address(parameters: Id) -> bool {
    read_parameters(parameters, false, |state| state.reuse_local_address)
}

extern "C" fn parameters_set_fast_open_enabled(parameters: Id, fast_open_enabled: bool) {
    update_parameters(parameters, |state| state.fast_open_enabled = fast_open_enabled);
}

extern "C" fn parameters_get_fast_open_enabled(parameters: Id) -> bool {
    read_parameters(parameters, false, |state| state.fast_open_enabled)
}

extern "C" fn parameters_set_service_class(parameters: Id, service_class: u32) {
    update_parameters(parameters, |state| state.service_class = service_class);
}

extern "C" fn parameters_get_service_class(parameters: Id) -> u32 {
    read_parameters(parameters, SERVICE_CLASS_BEST_EFFORT, |state| state.service_class)
}

extern "C" fn parameters_set_multipath_service(parameters: Id, multipath_service: u32) {
    update_parameters(parameters, |state| state.multipath_service = multipath_service);
}

extern "C" fn parameters_get_multipath_service(parameters: Id) -> u32 {
    read_parameters(parameters, MULTIPATH_SERVICE_DISABLED, |state| state.multipath_service)
}

extern "C" fn parameters_set_include_peer_to_peer(parameters: Id, include_peer_to_peer: bool) {
    update_parameters(parameters, |state| {
        state.include_peer_to_peer = include_peer_to_peer;
    });
}

extern "C" fn parameters_get_include_peer_to_peer(parameters: Id) -> bool {
    read_parameters(parameters, false, |state| state.include_peer_to_peer)
}

extern "C" fn parameters_set_local_only(parameters: Id, local_only: bool) {
    update_parameters(parameters, |state| state.local_only = local_only);
}

extern "C" fn parameters_get_local_only(parameters: Id) -> bool {
    read_parameters(parameters, false, |state| state.local_only)
}

extern "C" fn parameters_set_prefer_no_proxy(parameters: Id, prefer_no_proxy: bool) {
    update_parameters(parameters, |state| state.prefer_no_proxy = prefer_no_proxy);
}

extern "C" fn parameters_get_prefer_no_proxy(parameters: Id) -> bool {
    read_parameters(parameters, false, |state| state.prefer_no_proxy)
}

extern "C" fn parameters_set_expired_dns_behavior(parameters: Id, expired_dns_behavior: u32) {
    update_parameters(parameters, |state| {
        state.expired_dns_behavior = expired_dns_behavior;
    });
}

extern "C" fn parameters_get_expired_dns_behavior(parameters: Id) -> u32 {
    read_parameters(parameters, EXPIRED_DNS_BEHAVIOR_DEFAULT, |state| {
        state.expired_dns_behavior
    })
}

fn update_parameters(parameters: Id, update: impl FnOnce(&mut ParametersState)) {
    let mut table = parameters_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = table.get_mut(&parameters) {
        update(state);
    }
}

fn read_parameters<T>(parameters: Id, default: T, read: impl FnOnce(&ParametersState) -> T) -> T {
    parameters_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&parameters)
        .map_or(default, read)
}
