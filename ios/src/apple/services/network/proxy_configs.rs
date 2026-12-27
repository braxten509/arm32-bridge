//! `nw_proxy_config_t` and relay hops: where a connection or a web view's pages should go first.
//!
//! Used by `super` for registration and by `services::web_kit`, which routes plain HTTP through them.
//! Uses `super::{endpoints, support}` and `crate::apple::shared::counted`.
//!
//! Main parts, in order: what a configuration holds, `register`, making them, their settings and
//! `proxy_of`.

use std::collections::HashMap;
use std::ffi::c_char;
use std::sync::{Mutex, OnceLock};

use super::endpoints::{endpoint_kind, EndpointKind};
use super::support::{define_network_class, read_cstring};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

/// A proxy as a connection needs it.
#[derive(Clone, Default)]
pub(crate) struct Proxy {
    pub host: String,
    pub port: u16,
    pub socks: bool,
    pub credential: Option<(String, String)>,
    failover: bool,
    matched: Vec<String>,
    excluded: Vec<String>,
}

impl Proxy {
    /// Whether `host` goes straight to the server instead.
    pub(crate) fn excludes(&self, host: &str) -> bool {
        let under = |domain: &String| {
            host.eq_ignore_ascii_case(domain)
                || host
                    .to_ascii_lowercase()
                    .ends_with(&format!(".{}", domain.to_ascii_lowercase()))
        };
        self.excluded.iter().any(under) || (!self.matched.is_empty() && !self.matched.iter().any(under))
    }

    /// Whether a connection that fails through the proxy may be tried directly.
    pub(crate) fn allows_failover(&self) -> bool {
        self.failover
    }
}

#[derive(Default)]
struct Config {
    proxy: Proxy,
    /// Relays and oblivious gateways need HTTP/2 or 3, which nothing here speaks.
    reachable: bool,
}

static CLASSES: OnceLock<(Class, Class)> = OnceLock::new();
static CONFIGS: Mutex<Option<HashMap<Id, Config>>> = Mutex::new(None);

pub(super) fn register(registry: &mut Registry) {
    let _ = CLASSES.set((
        define_network_class("OS_nw_proxy_config"),
        define_network_class("OS_nw_relay_hop"),
    ));
    for (name, function) in [
        ("nw_proxy_config_create_http_connect", http_connect as usize),
        ("nw_proxy_config_create_socksv5", socks as usize),
        ("nw_proxy_config_create_relay", relay as usize),
        ("nw_proxy_config_create_oblivious_http", oblivious as usize),
        ("nw_proxy_config_set_username_and_password", set_credential as usize),
        ("nw_proxy_config_set_failover_allowed", set_failover as usize),
        ("nw_proxy_config_get_failover_allowed", failover as usize),
        ("nw_proxy_config_add_match_domain", add_match as usize),
        ("nw_proxy_config_clear_match_domains", clear_match as usize),
        ("nw_proxy_config_enumerate_match_domains", each_match as usize),
        ("nw_proxy_config_add_excluded_domain", add_excluded as usize),
        ("nw_proxy_config_clear_excluded_domains", clear_excluded as usize),
        ("nw_proxy_config_enumerate_excluded_domains", each_excluded as usize),
        ("nw_relay_hop_create", relay_hop as usize),
        ("nw_relay_hop_add_additional_http_header_field", add_header as usize),
    ] {
        registry.function(name, function);
    }
}

fn with_config<T>(config: Id, look: impl FnOnce(&mut Config) -> T) -> Option<T> {
    let mut configs = CONFIGS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    configs.as_mut().and_then(|all| all.get_mut(&config)).map(look)
}

fn forget(config: Id) {
    if let Some(all) = CONFIGS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        all.remove(&config);
    }
    runtime::object_finished(config);
}

fn new_config(config: Config) -> Id {
    let Some(&(class, _)) = CLASSES.get() else {
        return 0;
    };
    let object = runtime::alloc_instance(class);
    CONFIGS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, config);
    counted::track(object, forget);
    object
}

/// A proxy at a host endpoint.
fn at(endpoint: Id, socks: bool) -> Id {
    let Some(EndpointKind::Host { hostname, port }) = endpoint_kind(endpoint) else {
        return 0;
    };
    new_config(Config {
        proxy: Proxy {
            host: hostname.to_string_lossy().into_owned(),
            port,
            socks,
            ..Proxy::default()
        },
        reachable: true,
    })
}

extern "C" fn http_connect(endpoint: Id, _tls: Id) -> Id {
    at(endpoint, false)
}

extern "C" fn socks(endpoint: Id) -> Id {
    at(endpoint, true)
}

extern "C" fn relay(_first: Id, _second: Id) -> Id {
    new_config(Config::default())
}

extern "C" fn oblivious(_relay: Id, _path: *const c_char, _keys: *const u8, _length: usize) -> Id {
    new_config(Config::default())
}

extern "C" fn relay_hop(_http3: Id, _http2: Id, _tls: Id) -> Id {
    let Some(&(_, class)) = CLASSES.get() else {
        return 0;
    };
    let object = runtime::alloc_instance(class);
    counted::track(object, runtime::object_finished);
    object
}

/// Relay connections are never made, so their headers are never sent.
extern "C" fn add_header(_hop: Id, _name: *const c_char, _value: *const c_char) {}

extern "C" fn set_credential(config: Id, name: *const c_char, password: *const c_char) {
    let credential = read_cstring(name).map(|name| (name, read_cstring(password).unwrap_or_default()));
    with_config(config, |config| config.proxy.credential = credential);
}

extern "C" fn set_failover(config: Id, allowed: bool) {
    with_config(config, |config| config.proxy.failover = allowed);
}

extern "C" fn failover(config: Id) -> bool {
    with_config(config, |config| config.proxy.failover).unwrap_or(false)
}

extern "C" fn add_match(config: Id, domain: *const c_char) {
    if let Some(domain) = read_cstring(domain) {
        with_config(config, |config| config.proxy.matched.push(domain));
    }
}

extern "C" fn clear_match(config: Id) {
    with_config(config, |config| config.proxy.matched.clear());
}

extern "C" fn add_excluded(config: Id, domain: *const c_char) {
    if let Some(domain) = read_cstring(domain) {
        with_config(config, |config| config.proxy.excluded.push(domain));
    }
}

extern "C" fn clear_excluded(config: Id) {
    with_config(config, |config| config.proxy.excluded.clear());
}

/// Hands each domain to a block `void (^)(const char *)`.
fn each(domains: Vec<String>, block: usize) {
    if block == 0 {
        return;
    }
    // SAFETY: the caller's block takes a C string.
    let call: extern "C" fn(usize, *const c_char) =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    for domain in domains {
        let text = std::ffi::CString::new(domain).unwrap_or_default();
        call(block, text.as_ptr());
    }
}

extern "C" fn each_match(config: Id, block: usize) {
    each(
        with_config(config, |config| config.proxy.matched.clone()).unwrap_or_default(),
        block,
    );
}

extern "C" fn each_excluded(config: Id, block: usize) {
    each(
        with_config(config, |config| config.proxy.excluded.clone()).unwrap_or_default(),
        block,
    );
}

/// The proxy a configuration object names, if it is one that can be reached.
pub(crate) fn proxy_of(config: Id) -> Option<Proxy> {
    with_config(config, |config| config.reachable.then(|| config.proxy.clone())).flatten()
}
