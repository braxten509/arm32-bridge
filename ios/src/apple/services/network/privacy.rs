//! Network framework privacy contexts, encrypted DNS resolver configs, and modern option helpers.
//!
//! Used by `super::register`, `super::parameters`, and `super::listeners` to expose
//! `nw_privacy_context_*`, `nw_resolver_config_*`, URL endpoints, path link-quality/gateway
//! queries, and modern parameter/listener/IP/TCP setters.
//!
//! Uses `super::{endpoints, parameters, support}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: state tables, `register`, cleanup hooks, privacy/resolver C entry points,
//! and modern parameter/endpoint/path/listener/IP/TCP C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::endpoints;
use super::parameters;
use super::support::{copy_block, define_network_class, read_cstring, release_block};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const LINK_QUALITY_GOOD: i32 = 30;

#[derive(Default)]
struct PrivacyContextState {
    logging_disabled: bool,
    require_encrypted_dns: bool,
    fallback_resolver: Id,
    proxies: Vec<Id>,
}

struct ResolverConfigState {
    server_endpoint: Id,
    addresses: Vec<Id>,
}

#[derive(Default, Clone, Copy)]
struct ExtraParameterFlags {
    prohibit_constrained: bool,
    allow_ultra_constrained: bool,
    requires_dnssec: bool,
    attribution: i32,
    privacy_context: Id,
}

static PRIVACY_CONTEXT_CLASS: OnceLock<Class> = OnceLock::new();
static RESOLVER_CONFIG_CLASS: OnceLock<Class> = OnceLock::new();

fn privacy_contexts() -> &'static Mutex<HashMap<Id, PrivacyContextState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, PrivacyContextState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn resolver_configs() -> &'static Mutex<HashMap<Id, ResolverConfigState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ResolverConfigState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn extra_parameters() -> &'static Mutex<HashMap<Id, ExtraParameterFlags>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ExtraParameterFlags>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn listener_limits() -> &'static Mutex<HashMap<Id, u32>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, u32>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn listener_group_handlers() -> &'static Mutex<HashMap<Id, usize>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, usize>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers privacy contexts, resolver configs, and modern Network parameter/listener helpers.
pub(super) fn register(registry: &mut Registry) {
    PRIVACY_CONTEXT_CLASS
        .set(define_network_class("OS_nw_privacy_context"))
        .ok();
    RESOLVER_CONFIG_CLASS
        .set(define_network_class("OS_nw_resolver_config"))
        .ok();

    for (name, function) in [
        ("nw_privacy_context_create", privacy_context_create as usize),
        ("nw_privacy_context_flush_cache", privacy_context_flush_cache as usize),
        (
            "nw_privacy_context_disable_logging",
            privacy_context_disable_logging as usize,
        ),
        (
            "nw_privacy_context_require_encrypted_name_resolution",
            privacy_context_require_encrypted_dns as usize,
        ),
        ("nw_privacy_context_add_proxy", privacy_context_add_proxy as usize),
        (
            "nw_privacy_context_clear_proxies",
            privacy_context_clear_proxies as usize,
        ),
        ("nw_resolver_config_create_tls", resolver_config_create_tls as usize),
        ("nw_resolver_config_create_https", resolver_config_create_https as usize),
        (
            "nw_resolver_config_add_server_address",
            resolver_config_add_server_address as usize,
        ),
        (
            "nw_parameters_create_application_service",
            parameters_create_application_service as usize,
        ),
        (
            "nw_parameters_get_prohibit_constrained",
            parameters_get_prohibit_constrained as usize,
        ),
        (
            "nw_parameters_set_prohibit_constrained",
            parameters_set_prohibit_constrained as usize,
        ),
        (
            "nw_parameters_get_allow_ultra_constrained",
            parameters_get_allow_ultra_constrained as usize,
        ),
        (
            "nw_parameters_set_allow_ultra_constrained",
            parameters_set_allow_ultra_constrained as usize,
        ),
        (
            "nw_parameters_requires_dnssec_validation",
            parameters_requires_dnssec as usize,
        ),
        (
            "nw_parameters_set_requires_dnssec_validation",
            parameters_set_requires_dnssec as usize,
        ),
        ("nw_parameters_set_attribution", parameters_set_attribution as usize),
        (
            "nw_parameters_set_privacy_context",
            parameters_set_privacy_context as usize,
        ),
        ("nw_endpoint_create_url", endpoint_create_url as usize),
        (
            "nw_ip_options_set_local_address_preference",
            ip_options_set_local_address_preference as usize,
        ),
        (
            "nw_ip_options_set_disable_multicast_loopback",
            ip_options_set_disable_multicast_loopback as usize,
        ),
        ("nw_tcp_set_maximum_pacing_rate", tcp_set_maximum_pacing_rate as usize),
        ("nw_path_enumerate_gateways", path_enumerate_gateways as usize),
        ("nw_path_get_link_quality", path_get_link_quality as usize),
        (
            "nw_path_monitor_prohibit_interface_type",
            path_monitor_prohibit_interface_type as usize,
        ),
        (
            "nw_listener_get_new_connection_limit",
            listener_get_new_connection_limit as usize,
        ),
        (
            "nw_listener_set_new_connection_limit",
            listener_set_new_connection_limit as usize,
        ),
        (
            "nw_listener_set_new_connection_group_handler",
            listener_set_new_connection_group_handler as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

/// Cleans up extra parameter flags when a `nw_parameters_t` is finalized.
pub(super) fn forget_extra_parameters(parameters_id: Id) {
    let removed = extra_parameters()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&parameters_id);
    if let Some(flags) = removed {
        if flags.privacy_context != 0 {
            counted::release(flags.privacy_context);
        }
    }
}

/// Cleans up extra listener state when a `nw_listener_t` is finalized.
pub(super) fn forget_extra_listener(listener_id: Id) {
    listener_limits()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&listener_id);
    if let Some(handler) = listener_group_handlers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&listener_id)
    {
        release_block(handler);
    }
}

fn clean_up_privacy_context(object_id: Id) {
    let removed = privacy_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.fallback_resolver != 0 {
            counted::release(state.fallback_resolver);
        }
        for proxy in state.proxies {
            if proxy != 0 {
                counted::release(proxy);
            }
        }
    }
    runtime::object_finished(object_id);
}

fn clean_up_resolver_config(object_id: Id) {
    let removed = resolver_configs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.server_endpoint != 0 {
            counted::release(state.server_endpoint);
        }
        for address in state.addresses {
            if address != 0 {
                counted::release(address);
            }
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn privacy_context_create(_description: *const libc::c_char) -> Id {
    let Some(&class) = PRIVACY_CONTEXT_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    privacy_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, PrivacyContextState::default());
    counted::track(object_id, clean_up_privacy_context);
    object_id
}

extern "C" fn privacy_context_flush_cache(_context: Id) {}

extern "C" fn privacy_context_disable_logging(context: Id) {
    if let Some(state) = privacy_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&context)
    {
        state.logging_disabled = true;
    }
}

extern "C" fn privacy_context_require_encrypted_dns(context: Id, require: bool, fallback_resolver: Id) {
    if fallback_resolver != 0 {
        counted::retain(fallback_resolver);
    }
    let previous = {
        let mut table = privacy_contexts()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&context) {
            Some(state) => {
                state.require_encrypted_dns = require;
                std::mem::replace(&mut state.fallback_resolver, fallback_resolver)
            }
            None => fallback_resolver,
        }
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn privacy_context_add_proxy(context: Id, proxy: Id) {
    if proxy == 0 {
        return;
    }
    let mut table = privacy_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = table.get_mut(&context) {
        counted::retain(proxy);
        state.proxies.push(proxy);
    }
}

extern "C" fn privacy_context_clear_proxies(context: Id) {
    let removed = privacy_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&context)
        .map(|state| std::mem::take(&mut state.proxies))
        .unwrap_or_default();
    for proxy in removed {
        if proxy != 0 {
            counted::release(proxy);
        }
    }
}

fn allocate_resolver_config(endpoint: Id) -> Id {
    let Some(&class) = RESOLVER_CONFIG_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    if endpoint != 0 {
        counted::retain(endpoint);
    }
    resolver_configs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            ResolverConfigState {
                server_endpoint: endpoint,
                addresses: Vec::new(),
            },
        );
    counted::track(object_id, clean_up_resolver_config);
    object_id
}

extern "C" fn resolver_config_create_tls(endpoint: Id) -> Id {
    allocate_resolver_config(endpoint)
}

extern "C" fn resolver_config_create_https(endpoint: Id) -> Id {
    allocate_resolver_config(endpoint)
}

extern "C" fn resolver_config_add_server_address(config: Id, address: Id) {
    if address == 0 {
        return;
    }
    let mut table = resolver_configs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = table.get_mut(&config) {
        counted::retain(address);
        state.addresses.push(address);
    }
}

extern "C" fn parameters_create_application_service() -> Id {
    parameters::create_default_parameters()
}

extern "C" fn parameters_get_prohibit_constrained(parameters_id: Id) -> bool {
    extra_parameters()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&parameters_id)
        .is_some_and(|flags| flags.prohibit_constrained)
}

extern "C" fn parameters_set_prohibit_constrained(parameters_id: Id, value: bool) {
    if parameters_id == 0 {
        return;
    }
    extra_parameters()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(parameters_id)
        .or_default()
        .prohibit_constrained = value;
}

extern "C" fn parameters_get_allow_ultra_constrained(parameters_id: Id) -> bool {
    extra_parameters()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&parameters_id)
        .is_some_and(|flags| flags.allow_ultra_constrained)
}

extern "C" fn parameters_set_allow_ultra_constrained(parameters_id: Id, value: bool) {
    if parameters_id == 0 {
        return;
    }
    extra_parameters()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(parameters_id)
        .or_default()
        .allow_ultra_constrained = value;
}

extern "C" fn parameters_requires_dnssec(parameters_id: Id) -> bool {
    extra_parameters()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&parameters_id)
        .is_some_and(|flags| flags.requires_dnssec)
}

extern "C" fn parameters_set_requires_dnssec(parameters_id: Id, value: bool) {
    if parameters_id == 0 {
        return;
    }
    extra_parameters()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(parameters_id)
        .or_default()
        .requires_dnssec = value;
}

extern "C" fn parameters_set_attribution(parameters_id: Id, attribution: i32) {
    if parameters_id == 0 {
        return;
    }
    extra_parameters()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(parameters_id)
        .or_default()
        .attribution = attribution;
}

extern "C" fn parameters_set_privacy_context(parameters_id: Id, context: Id) {
    if parameters_id == 0 {
        return;
    }
    if context != 0 {
        counted::retain(context);
    }
    let previous = {
        let mut table = extra_parameters()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = table.entry(parameters_id).or_default();
        std::mem::replace(&mut entry.privacy_context, context)
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn endpoint_create_url(url_text: *const libc::c_char) -> Id {
    let Some(raw) = read_cstring(url_text) else {
        return 0;
    };
    endpoints::create_url_endpoint_rust(&raw)
}

extern "C" fn ip_options_set_local_address_preference(_options: Id, _preference: i32) {}

extern "C" fn ip_options_set_disable_multicast_loopback(_options: Id, _disable: bool) {}

extern "C" fn tcp_set_maximum_pacing_rate(_metadata: Id, _rate: u64) {}

extern "C" fn path_enumerate_gateways(_path: Id, _block: usize) {}

extern "C" fn path_get_link_quality(_path: Id) -> i32 {
    LINK_QUALITY_GOOD
}

extern "C" fn path_monitor_prohibit_interface_type(_monitor: Id, _interface_type: i32) {}

extern "C" fn listener_get_new_connection_limit(listener: Id) -> u32 {
    listener_limits()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&listener)
        .copied()
        .unwrap_or(u32::MAX)
}

extern "C" fn listener_set_new_connection_limit(listener: Id, limit: u32) {
    if listener == 0 {
        return;
    }
    listener_limits()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(listener, limit);
}

extern "C" fn listener_set_new_connection_group_handler(listener: Id, handler: usize) {
    if listener == 0 {
        return;
    }
    let copied = copy_block(handler);
    let previous = listener_group_handlers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(listener, copied)
        .unwrap_or(0);
    release_block(previous);
}
