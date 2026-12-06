//! `CFHTTPAuthentication` challenge parser and HTTP Basic/Digest credential applier.
//!
//! Used by `super::register` and `super::http_message` (for `CFHTTPMessageAddAuthentication`).
//!
//! Uses `super::http_message`, `super::network_constants`, `crate::apple::core_data::{collections,
//! crypto, plist, string}`, `crate::apple::shared::{counted, object, type_ids}`,
//! `crate::apple_objects::runtime`, `crate::loader::symbols`, and `gamebridge_offline::http`.
//!
//! Main parts, in order: authentication state table, `register`, all 12 `CFHTTPAuthentication*` /
//! `CFHTTPMessageApply*` C entry points, `add_authentication`, challenge header parsing, and
//! Basic/Digest `Authorization` header formatting.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use gamebridge_offline::http::split_url;

use super::http_message;
use super::network_constants::{
    write_stream_error, CFStreamError, AUTH_ERROR_BAD_PASSWORD, AUTH_ERROR_BAD_USERNAME, AUTH_ERROR_UNSUPPORTED,
    ERROR_DOMAIN_HTTP,
};
use crate::apple::core_data::{collections, crypto, plist, string};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;

#[derive(Clone, Default)]
struct AuthenticationState {
    scheme: String,
    realm: String,
    domains: Vec<String>,
    nonce: String,
    opaque: String,
    quality_of_protection: String,
    algorithm: String,
    for_proxy: bool,
    valid: bool,
    error_code: i32,
    nonce_count: u32,
}

static AUTH_CLASS: OnceLock<Class> = OnceLock::new();
static AUTH_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn table() -> &'static Mutex<HashMap<Id, AuthenticationState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, AuthenticationState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the `CFHTTPAuthentication` class and all 12 `CFHTTPAuthentication.h` C functions.
pub(super) fn register(registry: &mut Registry) {
    let class = object::define_class("CFHTTPAuthentication", "NSObject", INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    AUTH_CLASS.set(class).ok();
    AUTH_TYPE_ID.set(type_id).ok();

    registry.function("CFHTTPAuthenticationGetTypeID", cf_http_auth_get_type_id as usize);
    registry.function(
        "CFHTTPAuthenticationCreateFromResponse",
        cf_http_auth_create_from_response as usize,
    );
    registry.function("CFHTTPAuthenticationIsValid", cf_http_auth_is_valid as usize);
    registry.function(
        "CFHTTPAuthenticationAppliesToRequest",
        cf_http_auth_applies_to_request as usize,
    );
    registry.function(
        "CFHTTPAuthenticationRequiresOrderedRequests",
        cf_http_auth_requires_ordered_requests as usize,
    );
    registry.function("CFHTTPAuthenticationCopyRealm", cf_http_auth_copy_realm as usize);
    registry.function("CFHTTPAuthenticationCopyDomains", cf_http_auth_copy_domains as usize);
    registry.function("CFHTTPAuthenticationCopyMethod", cf_http_auth_copy_method as usize);
    registry.function(
        "CFHTTPAuthenticationRequiresUserNameAndPassword",
        cf_http_auth_requires_username_password as usize,
    );
    registry.function(
        "CFHTTPAuthenticationRequiresAccountDomain",
        cf_http_auth_requires_account_domain as usize,
    );
    registry.function(
        "CFHTTPMessageApplyCredentials",
        cf_http_message_apply_credentials as usize,
    );
    registry.function(
        "CFHTTPMessageApplyCredentialDictionary",
        cf_http_message_apply_credential_dictionary as usize,
    );
}

fn allocate_authentication(state: AuthenticationState) -> Id {
    let Some(&class) = AUTH_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    table()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_authentication);
    object_id
}

fn clean_up_authentication(object_id: Id) {
    table()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

fn fail_http_error(error: *mut CFStreamError, code: i32) -> bool {
    write_stream_error(error, CFStreamError::new(ERROR_DOMAIN_HTTP as isize, code));
    false
}

extern "C" fn cf_http_auth_get_type_id() -> usize {
    *AUTH_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_http_auth_create_from_response(_allocator: usize, response: Id) -> Id {
    let Some(response_state) = http_message::clone_state(response) else {
        return 0;
    };
    if response_state.is_request {
        return 0;
    }
    let for_proxy = response_state.status_code == 407;
    let primary_header = if for_proxy {
        "Proxy-Authenticate"
    } else {
        "WWW-Authenticate"
    };
    let mut challenges = http_message::header_values(response, primary_header);
    if challenges.is_empty() && !for_proxy {
        challenges = http_message::header_values(response, "Proxy-Authenticate");
    }
    if challenges.is_empty() {
        return allocate_authentication(AuthenticationState {
            for_proxy,
            error_code: AUTH_ERROR_UNSUPPORTED,
            ..AuthenticationState::default()
        });
    }
    allocate_authentication(parse_challenge(&challenges.join(", "), for_proxy))
}

extern "C" fn cf_http_auth_is_valid(authentication: Id, error: *mut CFStreamError) -> bool {
    let entry = table()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&authentication)
        .cloned();
    match entry {
        Some(state) if state.valid => {
            write_stream_error(error, CFStreamError::NONE);
            true
        }
        Some(state) => fail_http_error(error, state.error_code),
        None => fail_http_error(error, AUTH_ERROR_UNSUPPORTED),
    }
}

extern "C" fn cf_http_auth_applies_to_request(authentication: Id, request: Id) -> bool {
    let Some(auth_state) = table()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&authentication)
        .cloned()
    else {
        return false;
    };
    let Some(request_state) = http_message::clone_state(request) else {
        return false;
    };
    if !auth_state.valid || !request_state.is_request {
        return false;
    }
    if auth_state.domains.is_empty() {
        return true;
    }
    let request_path = split_url(&request_state.url)
        .map(|(_, _, _, path)| path)
        .unwrap_or_else(|| request_state.url.clone());
    auth_state
        .domains
        .iter()
        .any(|domain| request_state.url.starts_with(domain) || request_path.starts_with(domain))
}

extern "C" fn cf_http_auth_requires_ordered_requests(authentication: Id) -> bool {
    table()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&authentication)
        .is_some_and(|state| state.valid && !state.scheme.eq_ignore_ascii_case("Basic"))
}

extern "C" fn cf_http_auth_copy_realm(authentication: Id) -> Id {
    let realm = table()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&authentication)
        .filter(|state| !state.realm.is_empty())
        .map(|state| state.realm.clone());
    realm.map_or(0, |text| string::make(&text))
}

extern "C" fn cf_http_auth_copy_domains(authentication: Id) -> Id {
    let domains = table()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&authentication)
        .map(|state| state.domains.clone())
        .unwrap_or_default();
    if domains.is_empty() {
        return 0;
    }
    let url_class = runtime::class_named("NSURL");
    let items: Vec<Id> = domains
        .iter()
        .filter_map(|domain| {
            let url_object = runtime::send(url_class, "URLWithString:", &[string::make(domain)]);
            (url_object != 0).then_some(url_object)
        })
        .collect();
    if items.is_empty() {
        0
    } else {
        collections::array_from(&items)
    }
}

extern "C" fn cf_http_auth_copy_method(authentication: Id) -> Id {
    let scheme = table()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&authentication)
        .filter(|state| !state.scheme.is_empty())
        .map(|state| state.scheme.clone());
    scheme.map_or(0, |text| string::make(&text))
}

extern "C" fn cf_http_auth_requires_username_password(authentication: Id) -> bool {
    table()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&authentication)
        .is_some_and(|state| {
            matches!(
                state.scheme.as_str(),
                "Basic" | "Digest" | "NTLM" | "X-MobileMe-AuthToken"
            )
        })
}

extern "C" fn cf_http_auth_requires_account_domain(authentication: Id) -> bool {
    table()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&authentication)
        .is_some_and(|state| state.scheme.eq_ignore_ascii_case("NTLM"))
}

extern "C" fn cf_http_message_apply_credentials(
    request: Id,
    authentication: Id,
    username: Id,
    password: Id,
    error: *mut CFStreamError,
) -> bool {
    if username == 0 {
        return fail_http_error(error, AUTH_ERROR_BAD_USERNAME);
    }
    if password == 0 {
        return fail_http_error(error, AUTH_ERROR_BAD_PASSWORD);
    }
    apply_credentials_internal(
        request,
        authentication,
        &string::get(username),
        &string::get(password),
        None,
        error,
    )
}

extern "C" fn cf_http_message_apply_credential_dictionary(
    request: Id,
    authentication: Id,
    dictionary: Id,
    error: *mut CFStreamError,
) -> bool {
    if dictionary == 0 || !collections::is_dictionary(dictionary) {
        return fail_http_error(error, AUTH_ERROR_BAD_USERNAME);
    }
    let username_value = collections::dictionary_get(dictionary, string::make("kCFHTTPAuthenticationUsername"));
    let password_value = collections::dictionary_get(dictionary, string::make("kCFHTTPAuthenticationPassword"));
    let domain_value = collections::dictionary_get(dictionary, string::make("kCFHTTPAuthenticationAccountDomain"));
    if username_value == 0 {
        return fail_http_error(error, AUTH_ERROR_BAD_USERNAME);
    }
    if password_value == 0 {
        return fail_http_error(error, AUTH_ERROR_BAD_PASSWORD);
    }
    let account_domain = (domain_value != 0).then(|| string::get(domain_value));
    apply_credentials_internal(
        request,
        authentication,
        &string::get(username_value),
        &string::get(password_value),
        account_domain.as_deref(),
        error,
    )
}

/// Implements `CFHTTPMessageAddAuthentication` directly onto `request`.
pub(super) fn add_authentication(
    request: Id,
    failure_response: Id,
    username: Id,
    password: Id,
    authentication_scheme: Id,
    for_proxy: bool,
) -> bool {
    if request == 0 || username == 0 || password == 0 {
        return false;
    }
    let Some(request_state) = http_message::clone_state(request) else {
        return false;
    };
    if !request_state.is_request {
        return false;
    }
    let mut challenge_state = if failure_response != 0 {
        let header_name = if for_proxy {
            "Proxy-Authenticate"
        } else {
            "WWW-Authenticate"
        };
        let header = http_message::header_value(failure_response, header_name).unwrap_or_default();
        if header.is_empty() {
            default_basic_state(for_proxy)
        } else {
            parse_challenge(&header, for_proxy)
        }
    } else {
        default_basic_state(for_proxy)
    };
    if authentication_scheme != 0 {
        let explicit_scheme = string::get(authentication_scheme);
        if !explicit_scheme.is_empty() {
            challenge_state.scheme = canonical_scheme(&explicit_scheme);
            challenge_state.valid = is_supported_scheme(&challenge_state.scheme);
        }
    }
    challenge_state.for_proxy = for_proxy;
    let Some(header_value) = format_authorization(
        &mut challenge_state,
        &request_state,
        &string::get(username),
        &string::get(password),
    ) else {
        return false;
    };
    let header_name = if for_proxy {
        "Proxy-Authorization"
    } else {
        "Authorization"
    };
    http_message::set_header_text(request, header_name, Some(&header_value))
}

fn apply_credentials_internal(
    request: Id,
    authentication: Id,
    username: &str,
    password: &str,
    account_domain: Option<&str>,
    error: *mut CFStreamError,
) -> bool {
    let Some(request_state) = http_message::clone_state(request) else {
        return fail_http_error(error, AUTH_ERROR_UNSUPPORTED);
    };
    let effective_user = match account_domain {
        Some(domain) if !domain.is_empty() && !username.contains('\\') => format!("{domain}\\{username}"),
        _ => username.to_string(),
    };
    let (header_name, header_value) = {
        let mut guard = table().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(auth_state) = guard.get_mut(&authentication) else {
            return fail_http_error(error, AUTH_ERROR_UNSUPPORTED);
        };
        if !auth_state.valid {
            return fail_http_error(error, auth_state.error_code);
        }
        let Some(formatted) = format_authorization(auth_state, &request_state, &effective_user, password) else {
            return fail_http_error(error, AUTH_ERROR_UNSUPPORTED);
        };
        let header = if auth_state.for_proxy {
            "Proxy-Authorization"
        } else {
            "Authorization"
        };
        (header, formatted)
    };
    if http_message::set_header_text(request, header_name, Some(&header_value)) {
        write_stream_error(error, CFStreamError::NONE);
        true
    } else {
        fail_http_error(error, AUTH_ERROR_UNSUPPORTED)
    }
}

fn default_basic_state(for_proxy: bool) -> AuthenticationState {
    AuthenticationState {
        scheme: "Basic".to_string(),
        for_proxy,
        valid: true,
        ..AuthenticationState::default()
    }
}

fn canonical_scheme(raw: &str) -> String {
    match raw.to_ascii_lowercase().as_str() {
        "basic" => "Basic".to_string(),
        "digest" => "Digest".to_string(),
        "ntlm" => "NTLM".to_string(),
        "negotiate" => "Negotiate".to_string(),
        "kerberos" => "Kerberos".to_string(),
        "nego2" => "Nego2".to_string(),
        "x-mobileme-authtoken" => "X-MobileMe-AuthToken".to_string(),
        _ => raw.to_string(),
    }
}

fn is_supported_scheme(scheme: &str) -> bool {
    matches!(
        scheme,
        "Basic" | "Digest" | "NTLM" | "Negotiate" | "Kerberos" | "Nego2" | "X-MobileMe-AuthToken"
    )
}

fn parse_challenge(header: &str, for_proxy: bool) -> AuthenticationState {
    let mut parts = header.trim().splitn(2, char::is_whitespace);
    let scheme = canonical_scheme(parts.next().unwrap_or("").trim());
    let parameters = parse_auth_parameters(parts.next().unwrap_or("").trim());
    let domains = parameters
        .get("domain")
        .map(|value| value.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default();
    let valid = is_supported_scheme(&scheme);
    AuthenticationState {
        scheme,
        realm: parameters.get("realm").cloned().unwrap_or_default(),
        domains,
        nonce: parameters.get("nonce").cloned().unwrap_or_default(),
        opaque: parameters.get("opaque").cloned().unwrap_or_default(),
        quality_of_protection: parameters.get("qop").cloned().unwrap_or_default(),
        algorithm: parameters.get("algorithm").cloned().unwrap_or_default(),
        for_proxy,
        valid,
        error_code: if valid { 0 } else { AUTH_ERROR_UNSUPPORTED },
        nonce_count: 0,
    }
}

fn parse_auth_parameters(text: &str) -> HashMap<String, String> {
    let mut result = HashMap::new();
    let bytes = text.as_bytes();
    let mut position = 0;
    while position < bytes.len() {
        while position < bytes.len() && matches!(bytes[position], b' ' | b'\t' | b',') {
            position += 1;
        }
        let key_start = position;
        while position < bytes.len() && bytes[position] != b'=' && bytes[position] != b',' {
            position += 1;
        }
        if position >= bytes.len() || bytes[position] != b'=' {
            break;
        }
        let key = text[key_start..position].trim().to_ascii_lowercase();
        position += 1;
        while position < bytes.len() && matches!(bytes[position], b' ' | b'\t') {
            position += 1;
        }
        let value = if position < bytes.len() && bytes[position] == b'"' {
            position += 1;
            let mut decoded = String::new();
            while position < bytes.len() {
                if bytes[position] == b'\\' && position + 1 < bytes.len() {
                    decoded.push(bytes[position + 1] as char);
                    position += 2;
                } else if bytes[position] == b'"' {
                    position += 1;
                    break;
                } else {
                    decoded.push(bytes[position] as char);
                    position += 1;
                }
            }
            decoded
        } else {
            let value_start = position;
            while position < bytes.len() && bytes[position] != b',' {
                position += 1;
            }
            text[value_start..position].trim().to_string()
        };
        if !key.is_empty() {
            result.insert(key, value);
        }
    }
    result
}

fn format_authorization(
    auth_state: &mut AuthenticationState,
    request_state: &http_message::HttpMessageState,
    username: &str,
    password: &str,
) -> Option<String> {
    if auth_state.scheme.eq_ignore_ascii_case("Basic") {
        let credentials = format!("{username}:{password}");
        return Some(format!("Basic {}", plist::base64_encode(credentials.as_bytes())));
    }
    if auth_state.scheme.eq_ignore_ascii_case("Digest") {
        let algorithm = auth_state.algorithm.trim();
        let is_md5_sess = algorithm.eq_ignore_ascii_case("MD5-sess");
        if !algorithm.is_empty() && !algorithm.eq_ignore_ascii_case("MD5") && !is_md5_sess {
            return None;
        }
        auth_state.nonce_count = auth_state.nonce_count.saturating_add(1);
        let method = if request_state.method.is_empty() {
            "GET"
        } else {
            &request_state.method
        };
        let uri = split_url(&request_state.url)
            .map(|(_, _, _, path)| {
                let clean = path.split('#').next().unwrap_or(&path);
                if clean.is_empty() {
                    "/".to_string()
                } else {
                    clean.to_string()
                }
            })
            .unwrap_or_else(|| {
                if request_state.url.is_empty() {
                    "/".to_string()
                } else {
                    request_state.url.split('#').next().unwrap_or("/").to_string()
                }
            });
        let client_nonce = "0a4f113b";
        let base_ha1 = md5_hex(format!("{username}:{}:{password}", auth_state.realm).as_bytes());
        let ha1 = if is_md5_sess {
            md5_hex(format!("{base_ha1}:{}:{client_nonce}", auth_state.nonce).as_bytes())
        } else {
            base_ha1
        };
        let qop_tokens: Vec<&str> = auth_state
            .quality_of_protection
            .split(',')
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .collect();
        let selected_qop = if qop_tokens.iter().any(|token| token.eq_ignore_ascii_case("auth")) {
            Some("auth")
        } else if qop_tokens.iter().any(|token| token.eq_ignore_ascii_case("auth-int")) {
            Some("auth-int")
        } else if !qop_tokens.is_empty() {
            return None;
        } else {
            None
        };
        let ha2 = if selected_qop == Some("auth-int") {
            let body_hash = md5_hex(&request_state.body);
            md5_hex(format!("{method}:{uri}:{body_hash}").as_bytes())
        } else {
            md5_hex(format!("{method}:{uri}").as_bytes())
        };
        let mut header = format!(
            "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{}\"",
            escape_quoted(username),
            escape_quoted(&auth_state.realm),
            escape_quoted(&auth_state.nonce),
            escape_quoted(&uri)
        );
        if let Some(qop_mode) = selected_qop {
            let count_hex = format!("{:08x}", auth_state.nonce_count);
            let digest =
                md5_hex(format!("{ha1}:{}:{count_hex}:{client_nonce}:{qop_mode}:{ha2}", auth_state.nonce).as_bytes());
            header.push_str(&format!(
                ", qop={qop_mode}, nc={count_hex}, cnonce=\"{client_nonce}\", response=\"{digest}\""
            ));
        } else {
            let digest = md5_hex(format!("{ha1}:{}:{ha2}", auth_state.nonce).as_bytes());
            header.push_str(&format!(", response=\"{digest}\""));
        }
        if !auth_state.opaque.is_empty() {
            header.push_str(&format!(", opaque=\"{}\"", escape_quoted(&auth_state.opaque)));
        }
        if !algorithm.is_empty() {
            header.push_str(&format!(", algorithm={algorithm}"));
        }
        return Some(header);
    }
    None
}

fn escape_quoted(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn md5_hex(bytes: &[u8]) -> String {
    crypto::md5(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}
