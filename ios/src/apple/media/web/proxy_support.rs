//! `CFProxySupport` system proxy settings, URL proxy matching, and PAC directive evaluation.
//!
//! Used by `super::register` to expose all 5 `CFProxySupport.h` functions.
//!
//! Uses `super::{network_constants, transport}`, `crate::apple::core_data::{collections,
//! run_loop, string}`, `crate::apple::shared::{counted, object, type_ids}`,
//! `crate::apple_objects::runtime`, `crate::loader::symbols`, and `gamebridge_offline::http`.
//!
//! Main parts, in order: proxy run-loop source lifecycle, `register`, all 5 `CFProxySupport` C
//! entry points, and PAC/exception-list parsing helpers.

use std::sync::OnceLock;

use gamebridge_offline::http::split_url;

use super::network_constants::{ClientContext, OwnedClientContext};
use super::transport::extract_url_string;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;

type ProxyAutoConfigCallback = extern "C" fn(usize, Id, Id);

static PROXY_SOURCE_CLASS: OnceLock<Class> = OnceLock::new();

/// Registers all 5 `CFProxySupport.h` C functions.
pub(super) fn register(registry: &mut Registry) {
    let source_class = object::define_class("CFProxyAutoConfigRunLoopSource", "NSObject", INSTANCE_SIZE);
    type_ids::bind_counted_class(source_class);
    PROXY_SOURCE_CLASS.set(source_class).ok();

    registry.function(
        "CFNetworkCopySystemProxySettings",
        cf_network_copy_system_proxy_settings as usize,
    );
    registry.function("CFNetworkCopyProxiesForURL", cf_network_copy_proxies_for_url as usize);
    registry.function(
        "CFNetworkCopyProxiesForAutoConfigurationScript",
        cf_network_copy_proxies_for_pac_script as usize,
    );
    registry.function(
        "CFNetworkExecuteProxyAutoConfigurationScript",
        cf_network_execute_pac_script as usize,
    );
    registry.function(
        "CFNetworkExecuteProxyAutoConfigurationURL",
        cf_network_execute_pac_url as usize,
    );
}

fn allocate_proxy_source() -> Id {
    let Some(&class) = PROXY_SOURCE_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    counted::track(object_id, clean_up_proxy_source);
    object_id
}

fn clean_up_proxy_source(object_id: Id) {
    runtime::object_finished(object_id);
}

extern "C" fn cf_network_copy_system_proxy_settings() -> Id {
    collections::dictionary_from(&[])
}

fn direct_proxy_list() -> Id {
    let entry = collections::dictionary_from(&[(
        string::hand_out("kCFProxyTypeKey"),
        string::hand_out("kCFProxyTypeNone"),
    )]);
    collections::array_from(&[crate::apple::shared::counted::autorelease(entry)])
}

extern "C" fn cf_network_copy_proxies_for_url(url: Id, proxy_settings: Id) -> Id {
    let Some(url_text) = extract_url_string(url) else {
        return direct_proxy_list();
    };
    if proxy_settings == 0 || !collections::is_dictionary(proxy_settings) {
        return direct_proxy_list();
    }
    let Some((scheme, host, _, _)) = split_url(&url_text) else {
        return direct_proxy_list();
    };
    if is_bypassed_host(&host, proxy_settings) {
        return direct_proxy_list();
    }
    let mut proxies = Vec::new();
    let check_list: &[(&str, &str, &str, &str)] = match scheme.to_ascii_lowercase().as_str() {
        "http" => &[
            ("HTTPEnable", "HTTPProxy", "HTTPPort", "kCFProxyTypeHTTP"),
            ("SOCKSEnable", "SOCKSProxy", "SOCKSPort", "kCFProxyTypeSOCKS"),
        ],
        "https" => &[
            ("HTTPSEnable", "HTTPSProxy", "HTTPSPort", "kCFProxyTypeHTTPS"),
            ("SOCKSEnable", "SOCKSProxy", "SOCKSPort", "kCFProxyTypeSOCKS"),
        ],
        "ftp" => &[
            ("FTPEnable", "FTPProxy", "FTPPort", "kCFProxyTypeFTP"),
            ("SOCKSEnable", "SOCKSProxy", "SOCKSPort", "kCFProxyTypeSOCKS"),
        ],
        _ => &[("SOCKSEnable", "SOCKSProxy", "SOCKSPort", "kCFProxyTypeSOCKS")],
    };
    for &(enable_key, host_key, port_key, proxy_type) in check_list {
        let enabled = dictionary_int(proxy_settings, enable_key).unwrap_or(0) != 0;
        if enabled {
            if let Some(host_text) = dictionary_string(proxy_settings, host_key) {
                let mut pairs = vec![
                    (string::hand_out("kCFProxyTypeKey"), string::hand_out(proxy_type)),
                    (string::hand_out("kCFProxyHostNameKey"), string::hand_out(&host_text)),
                ];
                if let Some(port) = dictionary_int(proxy_settings, port_key) {
                    pairs.push((string::hand_out("kCFProxyPortNumberKey"), collections::number_int(port)));
                }
                proxies.push(crate::apple::shared::counted::autorelease(
                    collections::dictionary_from(&pairs),
                ));
            }
        }
    }
    if dictionary_int(proxy_settings, "ProxyAutoConfigEnable").unwrap_or(0) != 0 {
        if let Some(pac_url) = dictionary_string(proxy_settings, "ProxyAutoConfigURLString") {
            let url_object = runtime::send(
                runtime::class_named("NSURL"),
                "URLWithString:",
                &[string::hand_out(&pac_url)],
            );
            let mut pairs = vec![(
                string::hand_out("kCFProxyTypeKey"),
                string::hand_out("kCFProxyTypeAutoConfigurationURL"),
            )];
            if url_object != 0 {
                pairs.push((string::hand_out("kCFProxyAutoConfigurationURLKey"), url_object));
            }
            proxies.push(crate::apple::shared::counted::autorelease(
                collections::dictionary_from(&pairs),
            ));
        }
    }
    if proxies.is_empty() {
        direct_proxy_list()
    } else {
        collections::array_from(&proxies)
    }
}

extern "C" fn cf_network_copy_proxies_for_pac_script(script: Id, _target_url: Id, error: *mut Id) -> Id {
    if !error.is_null() {
        unsafe { *error = 0 };
    }
    if script == 0 {
        return direct_proxy_list();
    }
    parse_pac_proxies(&string::get(script))
}

extern "C" fn cf_network_execute_pac_script(
    script: Id,
    _target_url: Id,
    callback: Option<ProxyAutoConfigCallback>,
    client_context: *const ClientContext,
) -> Id {
    let source = allocate_proxy_source();
    let script_text = if script == 0 {
        String::new()
    } else {
        string::get(script)
    };
    schedule_pac_delivery(callback, client_context, script_text);
    source
}

extern "C" fn cf_network_execute_pac_url(
    _pac_url: Id,
    _target_url: Id,
    callback: Option<ProxyAutoConfigCallback>,
    client_context: *const ClientContext,
) -> Id {
    let source = allocate_proxy_source();
    schedule_pac_delivery(callback, client_context, String::new());
    source
}

fn schedule_pac_delivery(
    callback: Option<ProxyAutoConfigCallback>,
    client_context: *const ClientContext,
    script_text: String,
) {
    let Some(client_callback) = callback else {
        return;
    };
    let owned = OwnedClientContext::from_pointer(client_context);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let proxies = parse_pac_proxies(&script_text);
        client_callback(owned.info(), proxies, 0);
        counted::release(proxies);
        owned.release_now();
    })));
}

fn parse_pac_proxies(script_text: &str) -> Id {
    let mut entries = Vec::new();
    for segment in script_text.split(';') {
        let trimmed = segment
            .trim()
            .trim_matches(|character| matches!(character, '"' | '\'' | ')'));
        for keyword in ["PROXY ", "HTTPS ", "SOCKS ", "SOCKS5 ", "DIRECT"] {
            if let Some(position) = trimmed.find(keyword) {
                let directive = trimmed[position..].trim();
                let mut tokens = directive.split_whitespace();
                let kind = tokens.next().unwrap_or("");
                if kind == "DIRECT" {
                    let none = collections::dictionary_from(&[(
                        string::hand_out("kCFProxyTypeKey"),
                        string::hand_out("kCFProxyTypeNone"),
                    )]);
                    entries.push(crate::apple::shared::counted::autorelease(none));
                } else if let Some(host_port) = tokens.next() {
                    let clean_host_port =
                        host_port.trim_matches(|character| matches!(character, '"' | '\'' | ';' | ')'));
                    let (proxy_host, proxy_port) = match clean_host_port.rsplit_once(':') {
                        Some((host_part, port_part)) => (host_part, port_part.parse::<i64>().ok()),
                        None => (clean_host_port, None),
                    };
                    let proxy_type = match kind {
                        "HTTPS" => "kCFProxyTypeHTTPS",
                        "SOCKS" | "SOCKS5" => "kCFProxyTypeSOCKS",
                        _ => "kCFProxyTypeHTTP",
                    };
                    if !proxy_host.is_empty() {
                        let mut pairs = vec![
                            (string::hand_out("kCFProxyTypeKey"), string::hand_out(proxy_type)),
                            (string::hand_out("kCFProxyHostNameKey"), string::hand_out(proxy_host)),
                        ];
                        if let Some(port) = proxy_port {
                            pairs.push((string::hand_out("kCFProxyPortNumberKey"), collections::number_int(port)));
                        }
                        entries.push(crate::apple::shared::counted::autorelease(
                            collections::dictionary_from(&pairs),
                        ));
                    }
                }
            }
        }
    }
    if entries.is_empty() {
        direct_proxy_list()
    } else {
        collections::array_from(&entries)
    }
}

fn is_bypassed_host(host: &str, proxy_settings: Id) -> bool {
    if dictionary_int(proxy_settings, "ExcludeSimpleHostnames").unwrap_or(0) != 0 && !host.contains('.') {
        return true;
    }
    let exceptions = collections::dictionary_named(proxy_settings, "ExceptionsList");
    if exceptions == 0 || !collections::is_array(exceptions) {
        return false;
    }
    let host_lower = host.to_ascii_lowercase();
    for item in collections::array_items(exceptions) {
        let pattern = string::get(item).trim().to_ascii_lowercase();
        if pattern.is_empty() {
            continue;
        }
        if pattern == host_lower {
            return true;
        }
        if let Some(suffix) = pattern.strip_prefix('*') {
            if host_lower.ends_with(suffix) {
                return true;
            }
        } else if pattern.starts_with('.') && host_lower.ends_with(&pattern) {
            return true;
        }
    }
    false
}

fn dictionary_string(dictionary: Id, key: &str) -> Option<String> {
    let value = collections::dictionary_named(dictionary, key);
    if value == 0 {
        return None;
    }
    let text = string::get(value);
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn dictionary_int(dictionary: Id, key: &str) -> Option<i64> {
    let value = collections::dictionary_named(dictionary, key);
    if value == 0 {
        return None;
    }
    if collections::is_number(value) {
        Some(collections::number_as_i64(value))
    } else {
        string::get(value).parse::<i64>().ok()
    }
}
