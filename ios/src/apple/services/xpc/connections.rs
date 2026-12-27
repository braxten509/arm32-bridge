//! In-process XPC connections and anonymous endpoints (`xpc_connection_*`, `xpc_endpoint_create`).
//!
//! Used by `super::register`. Uses `super::{allocate_object, collections, singletons, xpc_release,
//! xpc_retain, xpc_store, XpcValue}`, `crate::apple_system::mach::blocks`, and `Registry`.
//!
//! Main parts, in order: `register`, connection state, creation and configuration calls, and
//! message delivery helpers.

use super::collections::set_dictionary_remote_connection;
use super::{allocate_object, singletons, xpc_release, xpc_retain, xpc_store, XpcValue};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;
use std::sync::{Arc, Mutex};

pub(super) struct ConnectionState {
    is_listener: bool,
    resumed: bool,
    cancelled: bool,
    event_handler: usize,
    peer_connection: Option<Id>,
    peer_state: Option<Arc<Mutex<ConnectionState>>>,
}

impl Drop for ConnectionState {
    fn drop(&mut self) {
        if self.event_handler != 0 {
            block_release(self.event_handler as *mut BlockHeader);
            self.event_handler = 0;
        }
    }
}

/// Registers `xpc_connection_*` and `xpc_endpoint_create` C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("xpc_connection_create", connection_create as usize);
    registry.function(
        "xpc_connection_create_mach_service",
        connection_create_mach_service as usize,
    );
    registry.function(
        "xpc_connection_create_from_endpoint",
        connection_create_from_endpoint as usize,
    );
    registry.function("xpc_endpoint_create", endpoint_create as usize);
    registry.function(
        "xpc_connection_set_event_handler",
        connection_set_event_handler as usize,
    );
    registry.function("xpc_connection_set_target_queue", connection_set_target_queue as usize);
    registry.function("xpc_connection_resume", connection_resume as usize);
    registry.function("xpc_connection_activate", connection_resume as usize);
    registry.function("xpc_connection_suspend", connection_suspend as usize);
    registry.function("xpc_connection_cancel", connection_cancel as usize);
    registry.function("xpc_connection_send_message", connection_send_message as usize);
    registry.function(
        "xpc_connection_send_message_with_reply",
        connection_send_message_with_reply as usize,
    );
    registry.function(
        "xpc_connection_send_message_with_reply_sync",
        connection_send_message_with_reply_sync as usize,
    );
}

fn new_connection(is_listener: bool) -> (Id, Arc<Mutex<ConnectionState>>) {
    let state = Arc::new(Mutex::new(ConnectionState {
        is_listener,
        resumed: false,
        cancelled: false,
        event_handler: 0,
        peer_connection: None,
        peer_state: None,
    }));
    let object = allocate_object(XpcValue::Connection(Arc::clone(&state)));
    (object, state)
}

fn connection_state_of(connection: Id) -> Option<Arc<Mutex<ConnectionState>>> {
    match xpc_store().lock().unwrap().get(&connection) {
        Some(XpcValue::Connection(state)) => Some(Arc::clone(state)),
        _ => None,
    }
}

unsafe fn invoke_event_handler(handler: usize, event: Id) {
    if handler == 0 || event == 0 {
        return;
    }
    let invoke = (*(handler as *const BlockHeader)).invoke;
    if invoke != 0 {
        let callback: extern "C" fn(usize, Id) = std::mem::transmute(invoke);
        callback(handler, event);
    }
}

extern "C" fn connection_create(name: *const libc::c_char, _target_queue: usize) -> Id {
    let (connection, _) = new_connection(name.is_null());
    connection
}

extern "C" fn connection_create_mach_service(_name: *const libc::c_char, _target_queue: usize, _flags: u64) -> Id {
    let (connection, _) = new_connection(false);
    connection
}

extern "C" fn endpoint_create(listener: Id) -> Id {
    let Some(state) = connection_state_of(listener) else {
        return 0;
    };
    allocate_object(XpcValue::Endpoint(state))
}

extern "C" fn connection_create_from_endpoint(endpoint: Id) -> Id {
    let listener_state = match xpc_store().lock().unwrap().get(&endpoint) {
        Some(XpcValue::Endpoint(state)) => Arc::clone(state),
        _ => return 0,
    };
    let (client, client_state) = new_connection(false);
    let (server_peer, server_state) = new_connection(false);
    {
        let mut client_guard = client_state.lock().unwrap();
        client_guard.peer_connection = Some(server_peer);
        client_guard.peer_state = Some(Arc::clone(&server_state));
    }
    {
        let mut server_guard = server_state.lock().unwrap();
        server_guard.peer_connection = Some(client);
        server_guard.peer_state = Some(client_state);
    }
    let listener_handler = {
        let guard = listener_state.lock().unwrap();
        if guard.is_listener && guard.resumed && !guard.cancelled {
            guard.event_handler
        } else {
            0
        }
    };
    if listener_handler != 0 {
        unsafe { invoke_event_handler(listener_handler, server_peer) };
    }
    client
}

extern "C" fn connection_set_event_handler(connection: Id, handler: usize) {
    let Some(state) = connection_state_of(connection) else {
        return;
    };
    let copied = if handler == 0 {
        0
    } else {
        block_copy(handler as *mut BlockHeader) as usize
    };
    let previous = {
        let mut guard = state.lock().unwrap();
        std::mem::replace(&mut guard.event_handler, copied)
    };
    if previous != 0 {
        block_release(previous as *mut BlockHeader);
    }
}

extern "C" fn connection_set_target_queue(_connection: Id, _queue: usize) {}

extern "C" fn connection_resume(connection: Id) {
    if let Some(state) = connection_state_of(connection) {
        state.lock().unwrap().resumed = true;
    }
}

extern "C" fn connection_suspend(connection: Id) {
    if let Some(state) = connection_state_of(connection) {
        state.lock().unwrap().resumed = false;
    }
}

extern "C" fn connection_cancel(connection: Id) {
    let Some(state) = connection_state_of(connection) else {
        return;
    };
    let handler = {
        let mut guard = state.lock().unwrap();
        if guard.cancelled {
            return;
        }
        guard.cancelled = true;
        guard.event_handler
    };
    if handler != 0 {
        unsafe { invoke_event_handler(handler, singletons().error_invalid) };
    }
}

extern "C" fn connection_send_message(connection: Id, message: Id) {
    if connection == 0 || message == 0 {
        return;
    }
    let Some(state) = connection_state_of(connection) else {
        return;
    };
    let (peer_connection, peer_state) = {
        let guard = state.lock().unwrap();
        if guard.cancelled {
            return;
        }
        (guard.peer_connection, guard.peer_state.clone())
    };
    let (Some(remote), Some(target_state)) = (peer_connection, peer_state) else {
        return;
    };
    let handler = {
        let guard = target_state.lock().unwrap();
        if guard.cancelled || !guard.resumed {
            0
        } else {
            guard.event_handler
        }
    };
    if handler == 0 {
        return;
    }
    set_dictionary_remote_connection(message, remote);
    xpc_retain(message);
    unsafe { invoke_event_handler(handler, message) };
    xpc_release(message);
}

extern "C" fn connection_send_message_with_reply(
    _connection: Id,
    _message: Id,
    _reply_queue: usize,
    reply_handler: usize,
) {
    if reply_handler != 0 {
        unsafe { invoke_event_handler(reply_handler, singletons().error_invalid) };
    }
}

extern "C" fn connection_send_message_with_reply_sync(_connection: Id, _message: Id) -> Id {
    singletons().error_invalid
}
