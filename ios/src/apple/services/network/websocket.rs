//! Network framework WebSocket protocol options, metadata, requests, and server responses (`nw_ws_*`).
//!
//! Used by `super::register`, `super::protocols`, `super::websocket_frames`,
//! `super::websocket_handshake`, and `super::websocket_transport`. Uses `super::{protocols,
//! support, websocket_frames}`, `crate::apple::shared::counted`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach::BlockHeader`, and `crate::loader::symbols`.
//!
//! Main parts, in order: opcode/close/response constants, state structs and global tables,
//! `register`, internal option/metadata/request/response helpers, and exported C entry points.

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::{Arc, Mutex, OnceLock};

use super::protocols::{
    allocate_metadata, allocate_options, create_definition, metadata_kind, metadata_table, options_table, ProtocolKind,
    ProtocolMetadataState, ProtocolOptionsState,
};
use super::support::{copy_block, define_network_class, read_cstring, release_block};
use super::websocket_frames::{ClientRequestHandler, PongCallback, WebSocketOptionsSnapshot, WebSocketSendMetadata};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

/// `nw_ws_opcode_t` values matching `<Network/ws_options.h>`.
pub(super) const OPCODE_INVALID: i32 = -1;
pub(super) const OPCODE_CONTINUATION: i32 = 0;
pub(super) const OPCODE_TEXT: i32 = 1;
pub(super) const OPCODE_BINARY: i32 = 2;
pub(super) const OPCODE_CLOSE: i32 = 8;
pub(super) const OPCODE_PING: i32 = 9;
pub(super) const OPCODE_PONG: i32 = 10;

/// `nw_ws_close_code_t` values matching `<Network/ws_options.h>` and RFC 6455 section 7.4.1.
pub(super) const CLOSE_CODE_NORMAL: u16 = 1000;
pub(super) const CLOSE_CODE_PROTOCOL_ERROR: u16 = 1002;
pub(super) const CLOSE_CODE_NO_STATUS_RECEIVED: u16 = 1005;
pub(super) const CLOSE_CODE_INVALID_PAYLOAD: u16 = 1007;
pub(super) const CLOSE_CODE_MESSAGE_TOO_BIG: u16 = 1009;

/// `nw_ws_response_status_t` values matching `<Network/ws_options.h>`.
pub(super) const RESPONSE_STATUS_ACCEPT: i32 = 1;

/// Apple Network framework's default 1 MiB WebSocket maximum message size.
pub(super) const DEFAULT_MAXIMUM_MESSAGE_SIZE: usize = 1024 * 1024;

#[derive(Clone, Default)]
pub(super) struct WebSocketOptionsState {
    pub(super) version: i32,
    pub(super) auto_reply_ping: bool,
    pub(super) skip_handshake: bool,
    pub(super) maximum_message_size: usize,
    pub(super) additional_headers: Vec<(String, String)>,
    pub(super) subprotocols: Vec<String>,
    pub(super) client_request_queue: usize,
    pub(super) client_request_handler: usize,
}

#[derive(Clone)]
pub(super) struct WebSocketMetadataState {
    pub(super) opcode: i32,
    pub(super) close_code: u16,
    pub(super) pong_queue: usize,
    pub(super) pong_handler: usize,
    pub(super) server_response: Id,
}

struct WebSocketRequestState {
    subprotocols: Vec<CString>,
    headers: Vec<(CString, CString)>,
}

struct WebSocketResponseState {
    status: i32,
    selected_subprotocol: Option<CString>,
    headers: Vec<(CString, CString)>,
}

static REQUEST_CLASS: OnceLock<Class> = OnceLock::new();
static RESPONSE_CLASS: OnceLock<Class> = OnceLock::new();

fn requests() -> &'static Mutex<HashMap<Id, WebSocketRequestState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, WebSocketRequestState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn responses() -> &'static Mutex<HashMap<Id, WebSocketResponseState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, WebSocketResponseState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers WebSocket protocol definition, metadata predicate, and all `nw_ws_*` C functions.
pub(super) fn register(registry: &mut Registry) {
    REQUEST_CLASS.set(define_network_class("OS_nw_ws_request")).ok();
    RESPONSE_CLASS.set(define_network_class("OS_nw_ws_response")).ok();

    for (name, function) in [
        ("nw_protocol_copy_ws_definition", copy_ws_definition as usize),
        ("nw_protocol_metadata_is_ws", metadata_is_ws as usize),
        ("nw_ws_create_options", ws_create_options as usize),
        ("nw_ws_options_add_additional_header", ws_options_add_header as usize),
        ("nw_ws_options_add_subprotocol", ws_options_add_subprotocol as usize),
        (
            "nw_ws_options_set_auto_reply_ping",
            ws_options_set_auto_reply_ping as usize,
        ),
        (
            "nw_ws_options_set_skip_handshake",
            ws_options_set_skip_handshake as usize,
        ),
        (
            "nw_ws_options_set_maximum_message_size",
            ws_options_set_maximum_message_size as usize,
        ),
        (
            "nw_ws_options_set_client_request_handler",
            ws_options_set_client_request_handler as usize,
        ),
        ("nw_ws_create_metadata", ws_create_metadata as usize),
        ("nw_ws_metadata_get_opcode", ws_metadata_get_opcode as usize),
        ("nw_ws_metadata_get_close_code", ws_metadata_get_close_code as usize),
        ("nw_ws_metadata_set_close_code", ws_metadata_set_close_code as usize),
        ("nw_ws_metadata_set_pong_handler", ws_metadata_set_pong_handler as usize),
        (
            "nw_ws_metadata_copy_server_response",
            ws_metadata_copy_server_response as usize,
        ),
        (
            "nw_ws_request_enumerate_additional_headers",
            ws_request_enumerate_headers as usize,
        ),
        (
            "nw_ws_request_enumerate_subprotocols",
            ws_request_enumerate_subprotocols as usize,
        ),
        ("nw_ws_response_create", ws_response_create as usize),
        ("nw_ws_response_get_status", ws_response_get_status as usize),
        (
            "nw_ws_response_get_selected_subprotocol",
            ws_response_get_selected_subprotocol as usize,
        ),
        (
            "nw_ws_response_add_additional_header",
            ws_response_add_additional_header as usize,
        ),
        (
            "nw_ws_response_enumerate_additional_headers",
            ws_response_enumerate_additional_headers as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

/// Releases retained blocks and queues owned by a `WebSocketOptionsState`.
pub(super) fn clean_up_ws_options(state: WebSocketOptionsState) {
    if state.client_request_queue != 0 {
        counted::release(state.client_request_queue);
    }
    release_block(state.client_request_handler);
}

/// Releases retained blocks, queues, and response owned by a `WebSocketMetadataState`.
pub(super) fn clean_up_ws_metadata(state: WebSocketMetadataState) {
    if state.pong_queue != 0 {
        counted::release(state.pong_queue);
    }
    release_block(state.pong_handler);
    if state.server_response != 0 {
        counted::release(state.server_response);
    }
}

/// Clones `WebSocketOptionsState`, retaining any stored queue and block.
pub(super) fn clone_ws_options(state: &WebSocketOptionsState) -> WebSocketOptionsState {
    if state.client_request_queue != 0 {
        counted::retain(state.client_request_queue);
    }
    WebSocketOptionsState {
        version: state.version,
        auto_reply_ping: state.auto_reply_ping,
        skip_handshake: state.skip_handshake,
        maximum_message_size: state.maximum_message_size,
        additional_headers: state.additional_headers.clone(),
        subprotocols: state.subprotocols.clone(),
        client_request_queue: state.client_request_queue,
        client_request_handler: copy_block(state.client_request_handler),
    }
}

/// Captures an owned worker snapshot of `WebSocketOptionsState`, retaining any request handler.
pub(super) fn snapshot_ws_options(state: &WebSocketOptionsState) -> WebSocketOptionsSnapshot {
    let client_request_handler = if state.client_request_handler != 0 {
        if state.client_request_queue != 0 {
            counted::retain(state.client_request_queue);
        }
        Some(Arc::new(ClientRequestHandler {
            queue: state.client_request_queue,
            handler: copy_block(state.client_request_handler),
        }))
    } else {
        None
    };
    WebSocketOptionsSnapshot {
        auto_reply_ping: state.auto_reply_ping,
        skip_handshake: state.skip_handshake,
        maximum_message_size: state.maximum_message_size,
        additional_headers: state.additional_headers.clone(),
        subprotocols: state.subprotocols.clone(),
        client_request_handler,
    }
}

/// Extracts outgoing WebSocket frame fields and any Pong callback from a metadata object.
pub(super) fn extract_ws_send_metadata(metadata: Id) -> Option<WebSocketSendMetadata> {
    let table = metadata_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(ProtocolMetadataState::WebSocket(state)) = table.get(&metadata) else {
        return None;
    };
    let pong_callback = if state.pong_handler != 0 {
        if state.pong_queue != 0 {
            counted::retain(state.pong_queue);
        }
        Some(PongCallback {
            queue: state.pong_queue,
            handler: copy_block(state.pong_handler),
        })
    } else {
        None
    };
    Some(WebSocketSendMetadata {
        opcode: state.opcode,
        close_code: state.close_code,
        pong_callback,
    })
}

/// Allocates a `+1` retained WebSocket protocol metadata object, retaining `server_response`.
pub(super) fn create_ws_metadata(opcode: i32, close_code: u16, server_response: Id) -> Id {
    if server_response != 0 {
        counted::retain(server_response);
    }
    let metadata = allocate_metadata(ProtocolMetadataState::WebSocket(WebSocketMetadataState {
        opcode,
        close_code,
        pong_queue: 0,
        pong_handler: 0,
        server_response,
    }));
    if metadata == 0 && server_response != 0 {
        counted::release(server_response);
    }
    metadata
}

/// Allocates a `+1` retained `OS_nw_ws_request` exposing a client's subprotocols and headers.
pub(super) fn create_ws_request(subprotocols: Vec<String>, headers: Vec<(String, String)>) -> Id {
    let Some(&class) = REQUEST_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    let cstring_subprotocols = subprotocols
        .into_iter()
        .filter_map(|value| CString::new(value).ok())
        .collect();
    let cstring_headers = headers
        .into_iter()
        .filter_map(|(name, value)| Some((CString::new(name).ok()?, CString::new(value).ok()?)))
        .collect();
    requests()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            WebSocketRequestState {
                subprotocols: cstring_subprotocols,
                headers: cstring_headers,
            },
        );
    counted::track(object_id, clean_up_request);
    object_id
}

/// Allocates a `+1` retained `OS_nw_ws_response` carrying status, subprotocol, and headers.
pub(super) fn create_ws_response(
    status: i32,
    selected_subprotocol: Option<&str>,
    headers: Vec<(String, String)>,
) -> Id {
    let Some(&class) = RESPONSE_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    let selected = selected_subprotocol.and_then(|text| CString::new(text).ok());
    let cstring_headers = headers
        .into_iter()
        .filter_map(|(name, value)| Some((CString::new(name).ok()?, CString::new(value).ok()?)))
        .collect();
    responses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            WebSocketResponseState {
                status,
                selected_subprotocol: selected,
                headers: cstring_headers,
            },
        );
    counted::track(object_id, clean_up_response);
    object_id
}

/// Reads status, selected subprotocol, and additional headers from an `OS_nw_ws_response`.
pub(super) fn read_ws_response(response: Id) -> Option<(i32, Option<String>, Vec<(String, String)>)> {
    let table = responses().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = table.get(&response)?;
    let selected = state
        .selected_subprotocol
        .as_ref()
        .map(|text| text.to_string_lossy().into_owned());
    let headers = state
        .headers
        .iter()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            )
        })
        .collect();
    Some((state.status, selected, headers))
}

fn clean_up_request(object_id: Id) {
    requests()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

fn clean_up_response(object_id: Id) {
    responses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

extern "C" fn copy_ws_definition() -> Id {
    create_definition(ProtocolKind::WebSocket)
}

extern "C" fn metadata_is_ws(metadata: Id) -> bool {
    metadata_kind(metadata) == Some(ProtocolKind::WebSocket)
}

extern "C" fn ws_create_options(version: i32) -> Id {
    allocate_options(ProtocolOptionsState::WebSocket(WebSocketOptionsState {
        version,
        ..WebSocketOptionsState::default()
    }))
}

extern "C" fn ws_options_add_header(options: Id, name: *const libc::c_char, value: *const libc::c_char) {
    let (Some(name_text), Some(value_text)) = (read_cstring(name), read_cstring(value)) else {
        return;
    };
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolOptionsState::WebSocket(state)) = table.get_mut(&options) {
        state.additional_headers.push((name_text, value_text));
    }
}

extern "C" fn ws_options_add_subprotocol(options: Id, subprotocol: *const libc::c_char) {
    let Some(protocol_text) = read_cstring(subprotocol) else {
        return;
    };
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolOptionsState::WebSocket(state)) = table.get_mut(&options) {
        state.subprotocols.push(protocol_text);
    }
}

extern "C" fn ws_options_set_auto_reply_ping(options: Id, auto_reply: bool) {
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolOptionsState::WebSocket(state)) = table.get_mut(&options) {
        state.auto_reply_ping = auto_reply;
    }
}

extern "C" fn ws_options_set_skip_handshake(options: Id, skip: bool) {
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolOptionsState::WebSocket(state)) = table.get_mut(&options) {
        state.skip_handshake = skip;
    }
}

extern "C" fn ws_options_set_maximum_message_size(options: Id, maximum_size: usize) {
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolOptionsState::WebSocket(state)) = table.get_mut(&options) {
        state.maximum_message_size = maximum_size;
    }
}

extern "C" fn ws_options_set_client_request_handler(options: Id, queue: usize, handler: usize) {
    if queue != 0 {
        counted::retain(queue);
    }
    let copied = copy_block(handler);
    let (old_queue, old_handler) = {
        let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&options) {
            Some(ProtocolOptionsState::WebSocket(state)) => (
                std::mem::replace(&mut state.client_request_queue, queue),
                std::mem::replace(&mut state.client_request_handler, copied),
            ),
            _ => (queue, copied),
        }
    };
    if old_queue != 0 {
        counted::release(old_queue);
    }
    release_block(old_handler);
}

extern "C" fn ws_create_metadata(opcode: i32) -> Id {
    allocate_metadata(ProtocolMetadataState::WebSocket(WebSocketMetadataState {
        opcode,
        close_code: CLOSE_CODE_NORMAL,
        pong_queue: 0,
        pong_handler: 0,
        server_response: 0,
    }))
}

extern "C" fn ws_metadata_get_opcode(metadata: Id) -> i32 {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| match state {
            ProtocolMetadataState::WebSocket(ws) => Some(ws.opcode),
            _ => None,
        })
        .unwrap_or(0)
}

extern "C" fn ws_metadata_get_close_code(metadata: Id) -> u16 {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| match state {
            ProtocolMetadataState::WebSocket(ws) => Some(ws.close_code),
            _ => None,
        })
        .unwrap_or(CLOSE_CODE_NORMAL)
}

extern "C" fn ws_metadata_set_close_code(metadata: Id, close_code: u16) {
    let mut table = metadata_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolMetadataState::WebSocket(ws)) = table.get_mut(&metadata) {
        ws.close_code = close_code;
    }
}

extern "C" fn ws_metadata_set_pong_handler(metadata: Id, queue: usize, handler: usize) {
    if queue != 0 {
        counted::retain(queue);
    }
    let copied = copy_block(handler);
    let (old_queue, old_handler) = {
        let mut table = metadata_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&metadata) {
            Some(ProtocolMetadataState::WebSocket(ws)) => (
                std::mem::replace(&mut ws.pong_queue, queue),
                std::mem::replace(&mut ws.pong_handler, copied),
            ),
            _ => (queue, copied),
        }
    };
    if old_queue != 0 {
        counted::release(old_queue);
    }
    release_block(old_handler);
}

extern "C" fn ws_metadata_copy_server_response(metadata: Id) -> Id {
    let response = metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| match state {
            ProtocolMetadataState::WebSocket(ws) => Some(ws.server_response),
            _ => None,
        })
        .unwrap_or(0);
    if response != 0 {
        counted::retain(response);
    }
    response
}

extern "C" fn ws_request_enumerate_headers(request: Id, block: usize) -> bool {
    if request == 0 || block == 0 {
        return false;
    }
    let headers = requests()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&request)
        .map(|state| state.headers.clone())
        .unwrap_or_default();
    let invoke: extern "C" fn(usize, *const libc::c_char, *const libc::c_char) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    for (name, value) in headers {
        if !invoke(block, name.as_ptr(), value.as_ptr()) {
            return false;
        }
    }
    true
}

extern "C" fn ws_request_enumerate_subprotocols(request: Id, block: usize) -> bool {
    if request == 0 || block == 0 {
        return false;
    }
    let subprotocols = requests()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&request)
        .map(|state| state.subprotocols.clone())
        .unwrap_or_default();
    let invoke: extern "C" fn(usize, *const libc::c_char) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    for name in subprotocols {
        if !invoke(block, name.as_ptr()) {
            return false;
        }
    }
    true
}

extern "C" fn ws_response_create(status: i32, subprotocol: *const libc::c_char) -> Id {
    let Some(&class) = RESPONSE_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    let selected = read_cstring(subprotocol).and_then(|text| CString::new(text).ok());
    responses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            WebSocketResponseState {
                status,
                selected_subprotocol: selected,
                headers: Vec::new(),
            },
        );
    counted::track(object_id, clean_up_response);
    object_id
}

extern "C" fn ws_response_get_status(response: Id) -> i32 {
    responses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&response)
        .map_or(0, |state| state.status)
}

extern "C" fn ws_response_get_selected_subprotocol(response: Id) -> *const libc::c_char {
    responses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&response)
        .and_then(|state| state.selected_subprotocol.as_ref().map(|text| text.as_ptr()))
        .unwrap_or(std::ptr::null())
}

extern "C" fn ws_response_add_additional_header(response: Id, name: *const libc::c_char, value: *const libc::c_char) {
    let (Some(name_text), Some(value_text)) = (read_cstring(name), read_cstring(value)) else {
        return;
    };
    let (Ok(name_c), Ok(value_c)) = (CString::new(name_text), CString::new(value_text)) else {
        return;
    };
    let mut table = responses().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = table.get_mut(&response) {
        state.headers.push((name_c, value_c));
    }
}

extern "C" fn ws_response_enumerate_additional_headers(response: Id, block: usize) -> bool {
    if response == 0 || block == 0 {
        return false;
    }
    let headers = responses()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&response)
        .map(|state| state.headers.clone())
        .unwrap_or_default();
    let invoke: extern "C" fn(usize, *const libc::c_char, *const libc::c_char) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    for (name, value) in headers {
        if !invoke(block, name.as_ptr(), value.as_ptr()) {
            return false;
        }
    }
    true
}
