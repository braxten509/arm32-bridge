//! `CFNetwork` HTTP message and `CFReadStream` stand-ins backed by `super::transport`.
//!
//! Used by `super::register` to cover older iPhone games and C/Obj-C libraries (such as
//! ASIHTTPRequest and Reachability-based downloaders) that talk directly to `CFHTTPMessage*` and
//! `CFReadStreamCreateForHTTPRequest`.
//!
//! Main parts, in order: internal message and stream state tables, `register`, `CFHTTPMessage*`
//! functions, and `CFReadStream*` / `CFStreamCreatePairWithSocketToHost` functions.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use gamebridge_offline::http::{effective_port, split_url};
use gamebridge_offline::{Request, Response};

use super::transport::{execute_http, extract_url_string};
use crate::apple::core_data::{collections, data, string};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const STREAM_STATUS_NOT_OPEN: isize = 0;
const STREAM_STATUS_OPEN: isize = 2;
const STREAM_STATUS_AT_END: isize = 5;
const STREAM_STATUS_CLOSED: isize = 6;
const STREAM_STATUS_ERROR: isize = 7;

#[derive(Clone)]
struct HttpMessageState {
    is_request: bool,
    method: String,
    url: String,
    status_code: isize,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

struct ReadStreamState {
    request_message: usize,
    opened: bool,
    closed: bool,
    failed: bool,
    response_message: usize,
    body: Vec<u8>,
    cursor: usize,
}

static NEXT_HANDLE: AtomicUsize = AtomicUsize::new(0x6F00_0001);

fn messages() -> &'static Mutex<HashMap<usize, HttpMessageState>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, HttpMessageState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn streams() -> &'static Mutex<HashMap<usize, ReadStreamState>> {
    static TABLE: OnceLock<Mutex<HashMap<usize, ReadStreamState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers CoreFoundation HTTP message and read-stream C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFHTTPMessageCreateRequest", cf_http_create_request as usize);
    registry.function("CFHTTPMessageCreateEmpty", cf_http_create_empty as usize);
    registry.function("CFHTTPMessageSetHeaderFieldValue", cf_http_set_header as usize);
    registry.function("CFHTTPMessageSetBody", cf_http_set_body as usize);
    registry.function("CFHTTPMessageCopyBody", cf_http_copy_body as usize);
    registry.function("CFHTTPMessageCopyAllHeaderFields", cf_http_copy_headers as usize);
    registry.function("CFHTTPMessageGetResponseStatusCode", cf_http_status_code as usize);
    registry.function("CFReadStreamCreateForHTTPRequest", cf_read_stream_for_http as usize);
    registry.function("CFReadStreamOpen", cf_read_stream_open as usize);
    registry.function("CFReadStreamRead", cf_read_stream_read as usize);
    registry.function("CFReadStreamClose", cf_read_stream_close as usize);
    registry.function("CFReadStreamHasBytesAvailable", cf_read_stream_has_bytes as usize);
    registry.function("CFReadStreamGetStatus", cf_read_stream_status as usize);
    registry.function("CFReadStreamCopyProperty", cf_read_stream_copy_property as usize);
    registry.function("CFStreamCreatePairWithSocketToHost", cf_stream_pair_to_host as usize);
}

fn allocate_handle() -> usize {
    NEXT_HANDLE.fetch_add(1, Ordering::Relaxed)
}

extern "C" fn cf_http_create_request(_allocator: usize, method: Id, url: Id, _version: Id) -> usize {
    let handle = allocate_handle();
    let method_text = if method == 0 {
        "GET".to_string()
    } else {
        string::get(method)
    };
    let url_text = extract_url_string(url).unwrap_or_default();
    messages().lock().unwrap_or_else(|poison| poison.into_inner()).insert(
        handle,
        HttpMessageState {
            is_request: true,
            method: method_text,
            url: url_text,
            status_code: 0,
            headers: Vec::new(),
            body: Vec::new(),
        },
    );
    handle
}

extern "C" fn cf_http_create_empty(_allocator: usize, is_request: bool) -> usize {
    let handle = allocate_handle();
    messages().lock().unwrap_or_else(|poison| poison.into_inner()).insert(
        handle,
        HttpMessageState {
            is_request,
            method: "GET".to_string(),
            url: String::new(),
            status_code: 200,
            headers: Vec::new(),
            body: Vec::new(),
        },
    );
    handle
}

extern "C" fn cf_http_set_header(message: usize, header_field: Id, value: Id) {
    let name = string::get(header_field);
    if name.is_empty() {
        return;
    }
    let mut table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = table.get_mut(&message) else {
        return;
    };
    state
        .headers
        .retain(|(existing, _)| !existing.eq_ignore_ascii_case(&name));
    if value != 0 {
        state.headers.push((name, string::get(value)));
    }
}

extern "C" fn cf_http_set_body(message: usize, body_data: Id) {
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

extern "C" fn cf_http_copy_body(message: usize) -> Id {
    let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
    match table.get(&message) {
        Some(state) => data::make(&state.body),
        None => 0,
    }
}

extern "C" fn cf_http_copy_headers(message: usize) -> Id {
    let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = table.get(&message) else {
        return collections::dictionary_from(&[]);
    };
    let pairs: Vec<(Id, Id)> = state
        .headers
        .iter()
        .map(|(name, value)| (string::make(name), string::make(value)))
        .collect();
    collections::dictionary_from(&pairs)
}

extern "C" fn cf_http_status_code(message: usize) -> isize {
    let table = messages().lock().unwrap_or_else(|poison| poison.into_inner());
    table.get(&message).map_or(0, |state| state.status_code)
}

extern "C" fn cf_read_stream_for_http(_allocator: usize, request_message: usize) -> usize {
    let handle = allocate_handle();
    streams().lock().unwrap_or_else(|poison| poison.into_inner()).insert(
        handle,
        ReadStreamState {
            request_message,
            opened: false,
            closed: false,
            failed: false,
            response_message: 0,
            body: Vec::new(),
            cursor: 0,
        },
    );
    handle
}

extern "C" fn cf_read_stream_open(stream: usize) -> bool {
    let request_message = {
        let table = streams().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = table.get(&stream) else {
            return false;
        };
        state.request_message
    };
    let message_copy = messages()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&request_message)
        .cloned();
    let response = message_copy.and_then(|message| run_cf_http_request(&message));
    let mut stream_table = streams().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = stream_table.get_mut(&stream) else {
        return false;
    };
    state.opened = true;
    match response {
        Some(answer) => {
            let body = answer.materialized_body();
            let response_handle = allocate_handle();
            messages().lock().unwrap_or_else(|poison| poison.into_inner()).insert(
                response_handle,
                HttpMessageState {
                    is_request: false,
                    method: String::new(),
                    url: String::new(),
                    status_code: answer.status as isize,
                    headers: answer.headers,
                    body: body.clone(),
                },
            );
            state.response_message = response_handle;
            state.body = body;
            state.cursor = 0;
            state.failed = false;
            true
        }
        None => {
            state.failed = true;
            false
        }
    }
}

extern "C" fn cf_read_stream_read(stream: usize, buffer: *mut u8, max_length: isize) -> isize {
    if buffer.is_null() || max_length <= 0 {
        return 0;
    }
    let mut table = streams().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = table.get_mut(&stream) else {
        return -1;
    };
    if !state.opened || state.failed {
        return -1;
    }
    if state.cursor >= state.body.len() {
        return 0;
    }
    let remaining = &state.body[state.cursor..];
    let count = remaining.len().min(max_length as usize);
    unsafe {
        std::ptr::copy_nonoverlapping(remaining.as_ptr(), buffer, count);
    }
    state.cursor += count;
    count as isize
}

extern "C" fn cf_read_stream_close(stream: usize) {
    let mut table = streams().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&stream) {
        state.closed = true;
    }
}

extern "C" fn cf_read_stream_has_bytes(stream: usize) -> bool {
    let table = streams().lock().unwrap_or_else(|poison| poison.into_inner());
    table
        .get(&stream)
        .is_some_and(|state| state.opened && !state.failed && !state.closed && state.cursor < state.body.len())
}

extern "C" fn cf_read_stream_status(stream: usize) -> isize {
    let table = streams().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = table.get(&stream) else {
        return STREAM_STATUS_ERROR;
    };
    if state.closed {
        STREAM_STATUS_CLOSED
    } else if state.failed {
        STREAM_STATUS_ERROR
    } else if !state.opened {
        STREAM_STATUS_NOT_OPEN
    } else if state.cursor >= state.body.len() {
        STREAM_STATUS_AT_END
    } else {
        STREAM_STATUS_OPEN
    }
}

extern "C" fn cf_read_stream_copy_property(stream: usize, property_name: Id) -> usize {
    let name = string::get(property_name);
    if name.contains("HTTPResponseHeader") {
        let table = streams().lock().unwrap_or_else(|poison| poison.into_inner());
        return table.get(&stream).map_or(0, |state| state.response_message);
    }
    0
}

extern "C" fn cf_stream_pair_to_host(
    _allocator: usize,
    _host: Id,
    _port: u32,
    read_stream: *mut usize,
    write_stream: *mut usize,
) {
    unsafe {
        if !read_stream.is_null() {
            *read_stream = 0;
        }
        if !write_stream.is_null() {
            *write_stream = 0;
        }
    }
}

fn run_cf_http_request(message: &HttpMessageState) -> Option<Response> {
    if !message.is_request {
        return None;
    }
    let (scheme, host, port, uri) = split_url(&message.url)?;
    let request = Request {
        scheme: scheme.clone(),
        host,
        port: effective_port(&scheme, port),
        method: if message.method.is_empty() {
            "GET".to_string()
        } else {
            message.method.clone()
        },
        uri,
        headers: message.headers.clone(),
        body: message.body.clone(),
    };
    execute_http(&request)
}
