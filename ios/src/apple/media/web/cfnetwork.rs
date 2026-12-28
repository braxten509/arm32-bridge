//! `CFReadStream` and `CFHTTPStream` stand-ins backed by `super::transport`.
//!
//! Used by `super::register`, `super::socket_stream`, and `super::ftp_stream` to cover older
//! iPhone games and C/Obj-C libraries (such as ASIHTTPRequest) that talk directly to
//! `CFReadStream*` and `CFHTTPReadStream*`.
//!
//! Uses `super::{http_message, transport}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! `crate::loader::symbols`, and `gamebridge_offline`.
//!
//! Main parts, in order: `StreamKind` and read-stream state, `register`, sibling stream helpers,
//! `CFHTTPStream` constructors/setters, and core `CFReadStream*` C entry points.

use std::collections::HashMap;
use std::sync::{Condvar, Mutex, OnceLock};

use gamebridge_offline::http::{effective_port, split_url};
use gamebridge_offline::{Request, Response};

use super::http_message::{self, HttpMessageState};
use super::session_transfer::Failure;
use super::socket_pair_tls;
use super::stream_methods;
use super::transport::execute_http_or_why;
use crate::apple::core_data::core_foundation::read_streams as streams;
use crate::apple::core_data::core_foundation::stream_clients::{
    self, EVENT_END_ENCOUNTERED, EVENT_HAS_BYTES, EVENT_OPEN_COMPLETED,
};
use crate::apple::core_data::system_version::newer_rules;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;
/// `kCFURLErrorNotConnectedToInternet`.
const NOT_CONNECTED: isize = -1009;
/// Darwin's `ECONNREFUSED`.
const CONNECTION_REFUSED: isize = 61;
/// `ENETUNREACH`.
pub(super) const NETWORK_UNREACHABLE: isize = 51;

pub(super) const STREAM_STATUS_NOT_OPEN: isize = 0;
pub(super) const STREAM_STATUS_OPEN: isize = 2;
const STREAM_STATUS_AT_END: isize = 5;
pub(super) const STREAM_STATUS_CLOSED: isize = 6;
pub(super) const STREAM_STATUS_ERROR: isize = 7;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StreamKind {
    Http,
    Socket,
    Ftp,
}

struct ReadStreamState {
    kind: StreamKind,
    request_message: Id,
    body_stream: Id,
    opened: bool,
    closed: bool,
    failed: bool,
    /// The answer to the request has yet to come.
    is_waiting: bool,
    response_message: Id,
    body: Vec<u8>,
    cursor: usize,
    properties: HashMap<String, Id>,
}

/// Woken when an answer has come or a stream was closed; goes with the lock of `read_streams`.
static ANSWERED: Condvar = Condvar::new();
static READ_STREAM_CLASS: OnceLock<Class> = OnceLock::new();
static READ_STREAM_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn read_streams() -> &'static Mutex<HashMap<Id, ReadStreamState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ReadStreamState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the `CFReadStream` class, `CFHTTPStream` functions, and core `CFReadStream*` calls.
pub(super) fn register(registry: &mut Registry) {
    let read_class = object::define_class("CFReadStream", "NSObject", INSTANCE_SIZE);
    let read_type_id = type_ids::bind_counted_class(read_class);
    READ_STREAM_CLASS.set(read_class).ok();
    READ_STREAM_TYPE_ID.set(read_type_id).ok();

    registry.function("CFReadStreamCreateForHTTPRequest", cf_read_stream_for_http as usize);
    registry.function(
        "CFReadStreamCreateForStreamedHTTPRequest",
        cf_read_stream_for_streamed_http as usize,
    );
    registry.function("CFHTTPReadStreamSetProxy", cf_http_stream_set_proxy as usize);
    registry.function(
        "CFHTTPReadStreamSetRedirectsAutomatically",
        cf_http_stream_set_redirects as usize,
    );

    stream_methods::register(read_class);
    registry.function("CFReadStreamGetTypeID", cf_read_stream_get_type_id as usize);
    registry.function("CFReadStreamOpen", cf_read_stream_open as usize);
    registry.function("CFReadStreamRead", cf_read_stream_read as usize);
    registry.function("CFReadStreamClose", cf_read_stream_close as usize);
    registry.function("CFReadStreamHasBytesAvailable", cf_read_stream_has_bytes as usize);
    registry.function("CFReadStreamGetStatus", cf_read_stream_status as usize);
    registry.function("CFReadStreamCopyProperty", cf_read_stream_copy_property as usize);
    registry.function("CFReadStreamSetProperty", cf_read_stream_set_property as usize);
}

pub(super) fn create_empty_read_stream(kind: StreamKind, request_message: Id, body_stream: Id) -> Id {
    let Some(&class) = READ_STREAM_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    read_streams()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(
            object_id,
            ReadStreamState {
                kind,
                request_message,
                body_stream,
                opened: false,
                closed: false,
                failed: false,
                is_waiting: false,
                response_message: 0,
                body: Vec::new(),
                cursor: 0,
                properties: HashMap::new(),
            },
        );
    counted::track(object_id, clean_up_read_stream);
    object_id
}

fn clean_up_read_stream(object_id: Id) {
    let removed = read_streams()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(&object_id);
    socket_pair_tls::forget_stream(object_id);
    stream_clients::forget(object_id);
    if let Some(state) = removed {
        release_if_nonzero(state.request_message);
        release_if_nonzero(state.body_stream);
        release_if_nonzero(state.response_message);
        for (_, property_value) in state.properties {
            release_if_nonzero(property_value);
        }
    }
    runtime::object_finished(object_id);
}

pub(super) fn retain_if_nonzero(object_id: Id) -> Id {
    if object_id != 0 {
        counted::retain(object_id);
    }
    object_id
}

pub(super) fn release_if_nonzero(object_id: Id) {
    if object_id != 0 {
        counted::release(object_id);
    }
}

pub(super) fn store_read_property(stream: Id, key: String, value: Id) -> bool {
    retain_if_nonzero(value);
    let previous = {
        let mut table = read_streams().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = table.get_mut(&stream) else {
            drop(table);
            release_if_nonzero(value);
            return false;
        };
        if value == 0 {
            state.properties.remove(&key)
        } else {
            state.properties.insert(key, value)
        }
    };
    if let Some(old_value) = previous {
        release_if_nonzero(old_value);
    }
    true
}

extern "C" fn cf_read_stream_for_http(_allocator: usize, request_message: Id) -> Id {
    if request_message == 0 {
        return 0;
    }
    retain_if_nonzero(request_message);
    create_empty_read_stream(StreamKind::Http, request_message, 0)
}

extern "C" fn cf_read_stream_for_streamed_http(_allocator: usize, request_headers: Id, request_body: Id) -> Id {
    if request_headers == 0 {
        return 0;
    }
    retain_if_nonzero(request_headers);
    retain_if_nonzero(request_body);
    create_empty_read_stream(StreamKind::Http, request_headers, request_body)
}

extern "C" fn cf_http_stream_set_proxy(http_stream: Id, proxy_host: Id, proxy_port: isize) {
    if http_stream == 0 || proxy_host == 0 {
        return;
    }
    let pairs = [
        (string::hand_out("HTTPProxy"), proxy_host),
        (string::hand_out("HTTPPort"), collections::number_int(proxy_port as i64)),
    ];
    let dictionary = collections::dictionary_from(&pairs);
    for part in [pairs[0].0, pairs[1].0, pairs[1].1] {
        release_if_nonzero(part);
    }
    store_read_property(http_stream, "kCFStreamPropertyHTTPProxy".to_string(), dictionary);
    release_if_nonzero(dictionary);
}

extern "C" fn cf_http_stream_set_redirects(http_stream: Id, should_auto_redirect: bool) {
    if http_stream == 0 {
        return;
    }
    let value = collections::number_bool(should_auto_redirect);
    store_read_property(
        http_stream,
        "kCFStreamPropertyHTTPShouldAutoredirect".to_string(),
        value,
    );
    release_if_nonzero(value);
}

extern "C" fn cf_read_stream_get_type_id() -> usize {
    *READ_STREAM_TYPE_ID.get().unwrap_or(&0)
}

pub(super) extern "C" fn cf_read_stream_open(stream: Id) -> bool {
    if let Some(result) = streams::open_read_stream(stream) {
        return result;
    }
    if let Some(result) = socket_pair_tls::open_stream(stream, false) {
        return result;
    }
    if is_foreign(stream) {
        runtime::send(stream, "open", &[]);
        return true;
    }
    let (kind, request_message, body_stream) = {
        let table = read_streams().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = table.get(&stream) else {
            return false;
        };
        (state.kind, state.request_message, state.body_stream)
    };
    if kind != StreamKind::Http {
        let mut table = read_streams().lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(state) = table.get_mut(&stream) {
            state.opened = true;
            state.failed = true;
        }
        drop(table);
        // As on an iPhone without a network: the stream opens, and then fails.
        stream_clients::fail(stream, "NSPOSIXErrorDomain", NETWORK_UNREACHABLE);
        return stream_clients::is_heard(stream);
    }
    // Whoever listens is told later; whoever doesn't gets the answer by the time this returns.
    if stream_clients::is_heard(stream) {
        if let Some(state) = read_streams()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get_mut(&stream)
        {
            (state.opened, state.is_waiting) = (true, true);
        }
        stream_clients::tell(stream, EVENT_OPEN_COMPLETED);
        retain_if_nonzero(stream);
        let work = move || {
            answer(stream, request_message, body_stream);
            release_if_nonzero(stream);
        };
        if std::thread::Builder::new().spawn(work).is_err() {
            work();
        }
        return true;
    }
    stream_clients::tell(stream, EVENT_OPEN_COMPLETED);
    answer(stream, request_message, body_stream);
    // Also when the request failed, as measured: reading then says so.
    true
}

/// Runs the request and tells how it went.
fn answer(stream: Id, request_message: Id, body_stream: Id) {
    match fetch(stream, request_message, body_stream) {
        Ok(()) => tell_what_is_next(stream),
        // iOS 26 and later tell a connection nobody took with the system's own error.
        Err(why) if newer_rules() && matches!(why.map(Failure::told), Some(Failure::Connect)) => {
            stream_clients::fail(stream, "NSPOSIXErrorDomain", CONNECTION_REFUSED);
        }
        Err(_) => stream_clients::fail(stream, "kCFErrorDomainCFNetwork", NOT_CONNECTED),
    }
}

/// Tells the client that there is more to read, or that there never will be.
fn tell_what_is_next(stream: Id) {
    match cf_read_stream_status(stream) {
        STREAM_STATUS_OPEN => stream_clients::tell(stream, EVENT_HAS_BYTES),
        STREAM_STATUS_AT_END => stream_clients::tell(stream, EVENT_END_ENCOUNTERED),
        _ => {}
    }
}

/// Runs the request and keeps its answer in the stream; without one, why, if it was sent at all.
fn fetch(stream: Id, request_message: Id, body_stream: Id) -> Result<(), Option<Failure>> {
    let mut message_copy = http_message::clone_state(request_message);
    if let (Some(ref mut message), true) = (&mut message_copy, body_stream != 0) {
        let streamed_body = drain_read_stream(body_stream);
        if !streamed_body.is_empty() {
            message.body = streamed_body;
        }
    }
    let response = message_copy
        .ok_or(None)
        .and_then(|message| run_cf_http_request(&message));
    let response_object = response.as_ref().ok().map(|answer| {
        let body = answer.materialized_body();
        let response_message =
            http_message::create_transport_response(answer.status as isize, answer.headers.clone(), body.clone());
        (response_message, body)
    });
    let previous_response = {
        let mut stream_table = read_streams().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = stream_table.get_mut(&stream) else {
            if let Some((response_id, _)) = response_object {
                release_if_nonzero(response_id);
            }
            return Err(None);
        };
        (state.opened, state.is_waiting) = (true, false);
        ANSWERED.notify_all();
        match response_object {
            Some((response_id, body)) => {
                let old = state.response_message;
                state.response_message = response_id;
                state.body = body;
                state.cursor = 0;
                state.failed = false;
                old
            }
            None => {
                state.failed = true;
                0
            }
        }
    };
    release_if_nonzero(previous_response);
    response.map(|_| ())
}

/// Whether this is an `NSInputStream`, which goes by its own methods.
fn is_foreign(stream: Id) -> bool {
    let known = read_streams()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .contains_key(&stream);
    !known && stream != 0 && runtime::is_kind_of(stream, runtime::class_named("NSInputStream"))
}

fn drain_read_stream(stream: Id) -> Vec<u8> {
    if is_foreign(stream) && runtime::send(stream, "streamStatus", &[]) == 0 {
        runtime::send(stream, "open", &[]);
    }
    let mut collected = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read_count = cf_read_stream_read(stream, chunk.as_mut_ptr(), chunk.len() as isize);
        if read_count <= 0 {
            break;
        }
        collected.extend_from_slice(&chunk[..read_count as usize]);
    }
    collected
}

pub(super) extern "C" fn cf_read_stream_read(stream: Id, buffer: *mut u8, max_length: isize) -> isize {
    if let Some(result) = streams::read_from_stream(stream, buffer, max_length) {
        return result;
    }
    if let Some(result) = socket_pair_tls::read_stream(stream, buffer, max_length) {
        return result;
    }
    if buffer.is_null() || max_length <= 0 {
        return 0;
    }
    if is_foreign(stream) {
        return runtime::send(stream, "read:maxLength:", &[buffer as usize, max_length as usize]) as isize;
    }
    let mut table = read_streams().lock().unwrap_or_else(|poison| poison.into_inner());
    // As on Apple's system, reading waits for the answer.
    while table
        .get(&stream)
        .is_some_and(|state| state.is_waiting && !state.closed)
    {
        table = ANSWERED.wait(table).unwrap_or_else(|poison| poison.into_inner());
    }
    let Some(state) = table.get_mut(&stream) else {
        return -1;
    };
    if !state.opened || state.failed || state.closed {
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
    drop(table);
    tell_what_is_next(stream);
    count as isize
}

pub(super) extern "C" fn cf_read_stream_close(stream: Id) {
    if streams::close_read_stream(stream) {
        return;
    }
    if socket_pair_tls::close_stream(stream, false) {
        return;
    }
    if is_foreign(stream) {
        runtime::send(stream, "close", &[]);
        return;
    }
    let mut table = read_streams().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&stream) {
        // One that failed stays failed.
        state.closed = !state.failed;
        ANSWERED.notify_all();
    }
}

pub(super) extern "C" fn cf_read_stream_has_bytes(stream: Id) -> bool {
    if let Some(result) = streams::read_stream_has_bytes(stream) {
        return result;
    }
    if let Some(result) = socket_pair_tls::has_bytes(stream) {
        return result;
    }
    if is_foreign(stream) {
        return runtime::send(stream, "hasBytesAvailable", &[]) & 0xFF != 0;
    }
    let table = read_streams().lock().unwrap_or_else(|poison| poison.into_inner());
    table
        .get(&stream)
        .is_some_and(|state| state.opened && !state.failed && !state.closed && state.cursor < state.body.len())
}

pub(super) extern "C" fn cf_read_stream_status(stream: Id) -> isize {
    if let Some(status) = streams::read_stream_status(stream) {
        return status;
    }
    if let Some(status) = socket_pair_tls::stream_status(stream, false) {
        return status;
    }
    if is_foreign(stream) {
        return runtime::send(stream, "streamStatus", &[]) as isize;
    }
    let table = read_streams().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = table.get(&stream) else {
        return STREAM_STATUS_ERROR;
    };
    if state.closed {
        STREAM_STATUS_CLOSED
    } else if state.failed {
        STREAM_STATUS_ERROR
    } else if !state.opened {
        STREAM_STATUS_NOT_OPEN
    } else if !state.is_waiting && state.cursor >= state.body.len() {
        STREAM_STATUS_AT_END
    } else {
        STREAM_STATUS_OPEN
    }
}

pub(super) extern "C" fn cf_read_stream_copy_property(stream: Id, property_name: Id) -> Id {
    if property_name == 0 {
        return 0;
    }
    let name = string::get(property_name);
    if let Some(found) = streams::read_stream_copy_property(stream, &name) {
        return found;
    }
    if let Some(found) = socket_pair_tls::copy_property(stream, &name) {
        return found;
    }
    let table = read_streams().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(state) = table.get(&stream) else {
        return 0;
    };
    let found = if name == "kCFStreamPropertyHTTPResponseHeader" || name.contains("HTTPResponseHeader") {
        state.response_message
    } else if name == "kCFStreamPropertyHTTPFinalRequest" {
        state.request_message
    } else {
        state.properties.get(&name).copied().unwrap_or(0)
    };
    retain_if_nonzero(found)
}

pub(super) extern "C" fn cf_read_stream_set_property(stream: Id, property_name: Id, property_value: Id) -> bool {
    if stream == 0 || property_name == 0 {
        return false;
    }
    let name = string::get(property_name);
    if let Some(result) = streams::read_stream_set_property(stream, &name, property_value) {
        return result;
    }
    if let Some(false) = socket_pair_tls::set_property(stream, &name, property_value) {
        return false;
    }
    store_read_property(stream, name, property_value)
}

fn run_cf_http_request(message: &HttpMessageState) -> Result<Response, Option<Failure>> {
    if !message.is_request {
        return Err(None);
    }
    let (scheme, host, port, uri) = split_url(&message.url).ok_or(None)?;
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
    execute_http_or_why(&request)
}
