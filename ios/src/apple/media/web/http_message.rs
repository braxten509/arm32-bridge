//! `CFHTTPMessage` request/response representation, wire parser, and serializer.
//!
//! Used by `super::register`, `super::cfnetwork` (for HTTP read streams), and
//! `super::http_authentication` (for `WWW-Authenticate` and `Authorization` headers).
//!
//! Uses `super::transport::extract_url_string`, `crate::apple::core_data::{collections, data,
//! string}`, `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! and `gamebridge_offline::http::split_url`.
//!
//! Main parts, in order: `HttpMessageState` and object lifecycle, `register`, sibling helpers,
//! all 20 `CFHTTPMessage*` C entry points, and HTTP/1.x start-line/header parsing and formatting.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::http_authentication;
use super::transport::extract_url_string;
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;
const DEFAULT_HTTP_VERSION: &str = "HTTP/1.1";

#[derive(Clone)]
pub(super) struct HttpMessageState {
    pub(super) is_request: bool,
    pub(super) method: String,
    pub(super) url: String,
    pub(super) version: String,
    pub(super) status_code: isize,
    pub(super) status_reason: String,
    pub(super) headers: Vec<(String, String)>,
    pub(super) body: Vec<u8>,
    pub(super) header_complete: bool,
    pending_header_bytes: Vec<u8>,
}

static MESSAGE_CLASS: OnceLock<Class> = OnceLock::new();
static MESSAGE_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn messages() -> &'static Mutex<HashMap<Id, HttpMessageState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, HttpMessageState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the `CFHTTPMessage` class and all 20 `CFHTTPMessage*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let class = object::define_class("CFHTTPMessage", "NSObject", INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    MESSAGE_CLASS.set(class).ok();
    MESSAGE_TYPE_ID.set(type_id).ok();

    registry.function("CFHTTPMessageGetTypeID", cf_http_get_type_id as usize);
    registry.function("CFHTTPMessageCreateRequest", cf_http_create_request as usize);
    registry.function("CFHTTPMessageCreateResponse", cf_http_create_response as usize);
    registry.function("CFHTTPMessageCreateEmpty", cf_http_create_empty as usize);
    registry.function("CFHTTPMessageCreateCopy", cf_http_create_copy as usize);
    registry.function("CFHTTPMessageIsRequest", cf_http_is_request as usize);
    registry.function("CFHTTPMessageCopyVersion", cf_http_copy_version as usize);
    registry.function("CFHTTPMessageCopyBody", cf_http_copy_body as usize);
    registry.function("CFHTTPMessageSetBody", cf_http_set_body as usize);
    registry.function("CFHTTPMessageCopyHeaderFieldValue", cf_http_copy_header as usize);
    registry.function("CFHTTPMessageCopyAllHeaderFields", cf_http_copy_headers as usize);
    registry.function("CFHTTPMessageSetHeaderFieldValue", cf_http_set_header as usize);
    registry.function("CFHTTPMessageAppendBytes", cf_http_append_bytes as usize);
    registry.function("CFHTTPMessageIsHeaderComplete", cf_http_is_header_complete as usize);
    registry.function("CFHTTPMessageCopySerializedMessage", cf_http_copy_serialized as usize);
    registry.function("CFHTTPMessageCopyRequestURL", cf_http_copy_request_url as usize);
    registry.function("CFHTTPMessageCopyRequestMethod", cf_http_copy_request_method as usize);
    registry.function("CFHTTPMessageGetResponseStatusCode", cf_http_status_code as usize);
    registry.function("CFHTTPMessageCopyResponseStatusLine", cf_http_copy_status_line as usize);
    registry.function("CFHTTPMessageAddAuthentication", cf_http_add_authentication as usize);
}

fn allocate_message(state: HttpMessageState) -> Id {
    let Some(&class) = MESSAGE_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    messages()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_message);
    object_id
}

fn clean_up_message(object_id: Id) {
    messages()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

/// Clones the internal state of `message`, if `message` is a live `CFHTTPMessage`.
pub(super) fn clone_state(message: Id) -> Option<HttpMessageState> {
    messages()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&message)
        .cloned()
}

/// Creates a response `CFHTTPMessage` from transport status, headers, and body bytes.
pub(super) fn create_transport_response(status_code: isize, headers: Vec<(String, String)>, body: Vec<u8>) -> Id {
    allocate_message(HttpMessageState {
        is_request: false,
        method: String::new(),
        url: String::new(),
        version: DEFAULT_HTTP_VERSION.to_string(),
        status_code,
        status_reason: default_reason_phrase(status_code).to_string(),
        headers,
        body,
        header_complete: true,
        pending_header_bytes: Vec::new(),
    })
}

/// Sets or removes a header field on `message` by Rust string name and optional value.
pub(super) fn set_header_text(message: Id, name: &str, value: Option<&str>) -> bool {
    if name.is_empty() {
        return false;
    }
    let mut table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = table.get_mut(&message) else {
        return false;
    };
    state
        .headers
        .retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
    if let Some(header_value) = value {
        state.headers.push((name.to_string(), header_value.to_string()));
    }
    true
}

/// Returns the first value matching `name` (case-insensitive) on `message`.
pub(super) fn header_value(message: Id, name: &str) -> Option<String> {
    let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
    let state = table.get(&message)?;
    state
        .headers
        .iter()
        .find(|(existing, _)| existing.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

/// Returns all values matching `name` (case-insensitive) on `message`.
pub(super) fn header_values(message: Id, name: &str) -> Vec<String> {
    let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = table.get(&message) else {
        return Vec::new();
    };
    state
        .headers
        .iter()
        .filter(|(existing, _)| existing.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
        .collect()
}

extern "C" fn cf_http_get_type_id() -> usize {
    *MESSAGE_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_http_create_request(_allocator: usize, method: Id, url: Id, http_version: Id) -> Id {
    let method_text = if method == 0 {
        "GET".to_string()
    } else {
        let text = string::get(method);
        if text.is_empty() {
            "GET".to_string()
        } else {
            text
        }
    };
    let url_text = extract_url_string(url).unwrap_or_default();
    let version = read_http_version(http_version);
    allocate_message(HttpMessageState {
        is_request: true,
        method: method_text,
        url: url_text,
        version,
        status_code: 0,
        status_reason: String::new(),
        headers: Vec::new(),
        body: Vec::new(),
        header_complete: true,
        pending_header_bytes: Vec::new(),
    })
}

extern "C" fn cf_http_create_response(
    _allocator: usize,
    status_code: isize,
    status_description: Id,
    http_version: Id,
) -> Id {
    let status_reason = if status_description == 0 {
        default_reason_phrase(status_code).to_string()
    } else {
        string::get(status_description)
    };
    let version = read_http_version(http_version);
    allocate_message(HttpMessageState {
        is_request: false,
        method: String::new(),
        url: String::new(),
        version,
        status_code,
        status_reason,
        headers: Vec::new(),
        body: Vec::new(),
        header_complete: true,
        pending_header_bytes: Vec::new(),
    })
}

extern "C" fn cf_http_create_empty(_allocator: usize, is_request: bool) -> Id {
    allocate_message(HttpMessageState {
        is_request,
        method: if is_request { "GET".to_string() } else { String::new() },
        url: String::new(),
        version: DEFAULT_HTTP_VERSION.to_string(),
        status_code: 0,
        status_reason: String::new(),
        headers: Vec::new(),
        body: Vec::new(),
        header_complete: false,
        pending_header_bytes: Vec::new(),
    })
}

extern "C" fn cf_http_create_copy(_allocator: usize, message: Id) -> Id {
    let Some(cloned) = clone_state(message) else {
        return 0;
    };
    allocate_message(cloned)
}

extern "C" fn cf_http_is_request(message: Id) -> bool {
    let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
    table.get(&message).is_some_and(|state| state.is_request)
}

extern "C" fn cf_http_copy_version(message: Id) -> Id {
    let version = {
        let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
        table.get(&message).map(|state| state.version.clone())
    };
    version.map_or(0, |text| string::make(&text))
}

extern "C" fn cf_http_copy_body(message: Id) -> Id {
    let body = {
        let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
        table.get(&message).map(|state| state.body.clone())
    };
    body.map_or(0, |bytes| data::make(&bytes))
}

extern "C" fn cf_http_set_body(message: Id, body_data: Id) {
    let bytes = if body_data == 0 {
        Vec::new()
    } else {
        data::bytes(body_data)
    };
    let mut table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&message) {
        state.body = bytes;
    }
}

extern "C" fn cf_http_copy_header(message: Id, header_field: Id) -> Id {
    if header_field == 0 {
        return 0;
    }
    let name = string::get(header_field);
    header_value(message, &name).map_or(0, |value| string::make(&value))
}

extern "C" fn cf_http_copy_headers(message: Id) -> Id {
    let headers = {
        let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
        table.get(&message).map(|state| state.headers.clone())
    };
    let Some(headers) = headers else {
        return 0;
    };
    let pairs: Vec<(Id, Id)> = headers
        .iter()
        .map(|(name, value)| (string::hand_out(name), string::hand_out(value)))
        .collect();
    collections::dictionary_from(&pairs)
}

extern "C" fn cf_http_set_header(message: Id, header_field: Id, value: Id) {
    if header_field == 0 {
        return;
    }
    let name = string::get(header_field);
    let header_text = if value == 0 { None } else { Some(string::get(value)) };
    set_header_text(message, &name, header_text.as_deref());
}

extern "C" fn cf_http_append_bytes(message: Id, new_bytes: *const u8, byte_count: isize) -> bool {
    if byte_count < 0 || (byte_count > 0 && new_bytes.is_null()) {
        return false;
    }
    let slice = if byte_count == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(new_bytes, byte_count as usize) }
    };
    let mut table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = table.get_mut(&message) else {
        return false;
    };
    if state.header_complete {
        state.body.extend_from_slice(slice);
        return true;
    }
    state.pending_header_bytes.extend_from_slice(slice);
    let Some((header_end, separator_length)) = find_header_end(&state.pending_header_bytes) else {
        return true;
    };
    let header_block = state.pending_header_bytes[..header_end].to_vec();
    let remainder = state.pending_header_bytes[header_end + separator_length..].to_vec();
    state.pending_header_bytes.clear();
    if !parse_header_block(state, &header_block) {
        return false;
    }
    state.header_complete = true;
    state.body.extend_from_slice(&remainder);
    true
}

extern "C" fn cf_http_is_header_complete(message: Id) -> bool {
    let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
    table.get(&message).is_some_and(|state| state.header_complete)
}

extern "C" fn cf_http_copy_serialized(message: Id) -> Id {
    let Some(state) = clone_state(message) else {
        return 0;
    };
    let serialized = serialize_message(&state);
    data::make(&serialized)
}

extern "C" fn cf_http_copy_request_url(request: Id) -> Id {
    let url_text = {
        let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
        table
            .get(&request)
            .filter(|state| state.is_request && !state.url.is_empty())
            .map(|state| state.url.clone())
    };
    let Some(url_text) = url_text else {
        return 0;
    };
    let url_object = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make(&url_text)],
    );
    if url_object != 0 {
        counted::retain(url_object);
    }
    url_object
}

extern "C" fn cf_http_copy_request_method(request: Id) -> Id {
    let method = {
        let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
        table
            .get(&request)
            .filter(|state| state.is_request && !state.method.is_empty())
            .map(|state| state.method.clone())
    };
    method.map_or(0, |text| string::make(&text))
}

extern "C" fn cf_http_status_code(response: Id) -> isize {
    let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
    table.get(&response).map_or(0, |state| state.status_code)
}

extern "C" fn cf_http_copy_status_line(response: Id) -> Id {
    let line = {
        let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
        table.get(&response).filter(|state| !state.is_request).map(|state| {
            if state.status_reason.is_empty() {
                format!("{} {}", state.version, state.status_code)
            } else {
                format!("{} {} {}", state.version, state.status_code, state.status_reason)
            }
        })
    };
    line.map_or(0, |text| string::make(&text))
}

extern "C" fn cf_http_add_authentication(
    request: Id,
    failure_response: Id,
    username: Id,
    password: Id,
    authentication_scheme: Id,
    for_proxy: bool,
) -> bool {
    http_authentication::add_authentication(
        request,
        failure_response,
        username,
        password,
        authentication_scheme,
        for_proxy,
    )
}

fn read_http_version(http_version: Id) -> String {
    if http_version == 0 {
        return DEFAULT_HTTP_VERSION.to_string();
    }
    let text = string::get(http_version);
    if text.is_empty() {
        DEFAULT_HTTP_VERSION.to_string()
    } else {
        text
    }
}

fn find_header_end(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut index = 0;
    while index + 1 < bytes.len() {
        if index + 3 < bytes.len() && &bytes[index..index + 4] == b"\r\n\r\n" {
            return Some((index, 4));
        }
        if &bytes[index..index + 2] == b"\n\n" {
            return Some((index, 2));
        }
        index += 1;
    }
    None
}

fn parse_header_block(state: &mut HttpMessageState, block: &[u8]) -> bool {
    let text = String::from_utf8_lossy(block);
    let mut lines = text.split('\n').map(|line| line.trim_end_matches('\r'));
    let Some(start_line) = lines.next() else {
        return false;
    };
    if state.is_request {
        let mut parts = start_line.split_whitespace();
        let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next()) else {
            return false;
        };
        if !version.starts_with("HTTP/") {
            return false;
        }
        state.method = method.to_string();
        state.url = target.to_string();
        state.version = version.to_string();
    } else {
        let mut parts = start_line.splitn(3, ' ');
        let (Some(version), Some(code_text)) = (parts.next(), parts.next()) else {
            return false;
        };
        if !version.starts_with("HTTP/") {
            return false;
        }
        let Ok(status_code) = code_text.trim().parse::<isize>() else {
            return false;
        };
        state.version = version.to_string();
        state.status_code = status_code;
        state.status_reason = parts.next().unwrap_or("").trim().to_string();
    }

    state.headers.clear();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some((_, last_value)) = state.headers.last_mut() {
                last_value.push(' ');
                last_value.push_str(line.trim());
            }
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let trimmed_name = name.trim();
        let trimmed_value = value.trim();
        if trimmed_name.is_empty() {
            continue;
        }
        if !trimmed_name.eq_ignore_ascii_case("Set-Cookie") {
            if let Some((_, existing)) = state
                .headers
                .iter_mut()
                .find(|(existing_name, _)| existing_name.eq_ignore_ascii_case(trimmed_name))
            {
                existing.push_str(", ");
                existing.push_str(trimmed_value);
                continue;
            }
        }
        state
            .headers
            .push((trimmed_name.to_string(), trimmed_value.to_string()));
    }
    true
}

fn serialize_message(state: &HttpMessageState) -> Vec<u8> {
    let mut output = String::new();
    let mut implicit_host: Option<String> = None;
    if state.is_request {
        let method = if state.method.is_empty() {
            "GET"
        } else {
            state.method.as_str()
        };
        let target = if let Some((host_header, request_target)) = split_request_url(&state.url) {
            let has_host_header = state.headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("Host"));
            if !has_host_header && !host_header.is_empty() {
                implicit_host = Some(host_header);
            }
            request_target
        } else if state.url.is_empty() {
            "/".to_string()
        } else {
            state.url.split('#').next().unwrap_or("/").to_string()
        };
        output.push_str(&format!("{method} {target} {}\r\n", state.version));
    } else {
        let reason = if state.status_reason.is_empty() {
            default_reason_phrase(state.status_code)
        } else {
            state.status_reason.as_str()
        };
        output.push_str(&format!("{} {} {reason}\r\n", state.version, state.status_code));
    }
    if let Some(host_value) = implicit_host {
        output.push_str(&format!("Host: {host_value}\r\n"));
    }
    for (name, value) in &state.headers {
        output.push_str(&format!("{name}: {value}\r\n"));
    }
    output.push_str("\r\n");
    let mut bytes = output.into_bytes();
    bytes.extend_from_slice(&state.body);
    bytes
}

fn split_request_url(url: &str) -> Option<(String, String)> {
    let without_fragment = url.split('#').next().unwrap_or(url);
    let (scheme, after_scheme) = without_fragment.split_once("://")?;
    let authority_end = after_scheme.find(['/', '?']).unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let rest = &after_scheme[authority_end..];
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, right)| right);
    let host_header = if let Some((host, port_text)) = host_port.rsplit_once(':') {
        let is_default = (scheme.eq_ignore_ascii_case("http") && port_text == "80")
            || (scheme.eq_ignore_ascii_case("https") && port_text == "443");
        if is_default {
            host.to_string()
        } else {
            host_port.to_string()
        }
    } else {
        host_port.to_string()
    };
    let request_target = if rest.is_empty() {
        "/".to_string()
    } else if rest.starts_with('?') {
        format!("/{rest}")
    } else {
        rest.to_string()
    };
    Some((host_header, request_target))
}

fn default_reason_phrase(status_code: isize) -> &'static str {
    match status_code {
        100 => "Continue",
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        407 => "Proxy Authentication Required",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "",
    }
}
