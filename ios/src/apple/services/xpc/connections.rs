//! In-process XPC connections, anonymous endpoints, and request/reply delivery (`xpc_connection_*`).
//!
//! Used by `super::register`. Uses `super::{allocate_object, collections, singletons, xpc_release,
//! xpc_retain, xpc_store, XpcValue}`, `crate::apple::services::network::support::dispatch_closure`,
//! `crate::apple::shared::counted`, `crate::apple_system::mach`, and `Registry`.
//!
//! Main parts, in order: reply waiter types and `ConnectionState`, `register`, lifecycle and
//! delivery helpers, and exported C entry points.

use super::collections::{clear_dictionary_reply_token, dictionary_reply_token, prepare_dictionary_delivery};
use super::{allocate_object, singletons, xpc_release, xpc_retain, xpc_store, XpcValue};
use crate::apple::services::network::support::dispatch_closure;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

static NEXT_REPLY_TOKEN: AtomicU64 = AtomicU64::new(1);

struct SyncReplyWaiter {
    result: Mutex<Option<Id>>,
    ready: Condvar,
}

enum PendingReply {
    Async { queue: usize, handler: usize },
    Sync(Arc<SyncReplyWaiter>),
}

pub(super) struct ConnectionState {
    is_listener: bool,
    resumed: bool,
    cancelled: bool,
    event_handler: usize,
    target_queue: usize,
    peer_connection: Option<Id>,
    peer_state: Option<Arc<Mutex<ConnectionState>>>,
    pending_replies: HashMap<u64, PendingReply>,
    pending_incoming: VecDeque<Id>,
    pending_peers: VecDeque<Id>,
}

impl Drop for ConnectionState {
    fn drop(&mut self) {
        release_block(std::mem::replace(&mut self.event_handler, 0));
        let queue = std::mem::replace(&mut self.target_queue, 0);
        if queue != 0 {
            counted::release(queue);
        }
        let error = singletons().error_invalid;
        for (_, pending) in self.pending_replies.drain() {
            deliver_pending_reply(pending, error);
        }
        for message in self.pending_incoming.drain(..) {
            xpc_release(message);
        }
        for peer in self.pending_peers.drain(..) {
            xpc_release(peer);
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

fn next_reply_token() -> u64 {
    NEXT_REPLY_TOKEN.fetch_add(1, Ordering::Relaxed)
}

fn copy_block(block: usize) -> usize {
    if block == 0 {
        0
    } else {
        block_copy(block as *mut BlockHeader) as usize
    }
}

fn release_block(block: usize) {
    if block != 0 {
        block_release(block as *mut BlockHeader);
    }
}

fn new_connection(is_listener: bool, target_queue: usize) -> (Id, Arc<Mutex<ConnectionState>>) {
    if target_queue != 0 {
        counted::retain(target_queue);
    }
    let state = Arc::new(Mutex::new(ConnectionState {
        is_listener,
        resumed: false,
        cancelled: false,
        event_handler: 0,
        target_queue,
        peer_connection: None,
        peer_state: None,
        pending_replies: HashMap::new(),
        pending_incoming: VecDeque::new(),
        pending_peers: VecDeque::new(),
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

fn deliver_pending_reply(pending: PendingReply, reply: Id) {
    match pending {
        PendingReply::Async { queue, handler } => {
            if handler == 0 {
                if queue != 0 {
                    counted::release(queue);
                }
                return;
            }
            xpc_retain(reply);
            dispatch_closure(queue, move || {
                unsafe { invoke_event_handler(handler, reply) };
                xpc_release(reply);
                release_block(handler);
            });
            if queue != 0 {
                counted::release(queue);
            }
        }
        PendingReply::Sync(waiter) => {
            xpc_retain(reply);
            let mut slot = waiter.result.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if slot.is_none() {
                *slot = Some(reply);
                drop(slot);
                waiter.ready.notify_all();
            } else {
                drop(slot);
                xpc_release(reply);
            }
        }
    }
}

fn deliver_async_error(reply_queue: usize, reply_handler: usize) {
    let copied = copy_block(reply_handler);
    if copied == 0 {
        return;
    }
    let error = singletons().error_invalid;
    dispatch_closure(reply_queue, move || {
        unsafe { invoke_event_handler(copied, error) };
        release_block(copied);
    });
}

fn deliver_to_peer(target_state: &Arc<Mutex<ConnectionState>>, message: Id) -> bool {
    let handler = {
        let mut guard = target_state.lock().unwrap();
        if guard.cancelled {
            return false;
        }
        if !guard.resumed {
            xpc_retain(message);
            guard.pending_incoming.push_back(message);
            return true;
        }
        if guard.event_handler == 0 {
            return false;
        }
        copy_block(guard.event_handler)
    };
    if handler == 0 {
        return false;
    }
    xpc_retain(message);
    unsafe { invoke_event_handler(handler, message) };
    xpc_release(message);
    release_block(handler);
    true
}

fn flush_queued_events(state: &Arc<Mutex<ConnectionState>>) {
    let (handler, peers, messages) = {
        let mut guard = state.lock().unwrap();
        if guard.cancelled || !guard.resumed || guard.event_handler == 0 {
            return;
        }
        if guard.pending_peers.is_empty() && guard.pending_incoming.is_empty() {
            return;
        }
        (
            copy_block(guard.event_handler),
            guard.pending_peers.drain(..).collect::<Vec<Id>>(),
            guard.pending_incoming.drain(..).collect::<Vec<Id>>(),
        )
    };
    if handler == 0 {
        for peer in peers {
            xpc_release(peer);
        }
        for message in messages {
            xpc_release(message);
        }
        return;
    }
    for peer in peers {
        unsafe { invoke_event_handler(handler, peer) };
        xpc_release(peer);
    }
    for message in messages {
        unsafe { invoke_event_handler(handler, message) };
        xpc_release(message);
    }
    release_block(handler);
}

extern "C" fn connection_create(name: *const libc::c_char, target_queue: usize) -> Id {
    let (connection, _) = new_connection(name.is_null(), target_queue);
    connection
}

extern "C" fn connection_create_mach_service(_name: *const libc::c_char, target_queue: usize, _flags: u64) -> Id {
    let (connection, _) = new_connection(false, target_queue);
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
    let (client, client_state) = new_connection(false, 0);
    let (server_peer, server_state) = new_connection(false, 0);
    {
        let mut client_guard = client_state.lock().unwrap();
        client_guard.peer_connection = Some(server_peer);
        client_guard.peer_state = Some(Arc::clone(&server_state));
    }
    {
        let mut server_guard = server_state.lock().unwrap();
        server_guard.peer_connection = Some(client);
        server_guard.peer_state = Some(Arc::clone(&client_state));
    }
    let (listener_handler, listener_cancelled) = {
        let mut guard = listener_state.lock().unwrap();
        if guard.cancelled {
            (0, true)
        } else if guard.is_listener && guard.resumed {
            (copy_block(guard.event_handler), false)
        } else if guard.is_listener {
            xpc_retain(server_peer);
            guard.pending_peers.push_back(server_peer);
            (0, false)
        } else {
            (0, false)
        }
    };
    if listener_cancelled {
        {
            let mut client_guard = client_state.lock().unwrap();
            client_guard.peer_connection = None;
            client_guard.peer_state = None;
        }
        {
            let mut server_guard = server_state.lock().unwrap();
            server_guard.cancelled = true;
            server_guard.peer_connection = None;
            server_guard.peer_state = None;
        }
        xpc_release(server_peer);
        return client;
    }
    if listener_handler != 0 {
        xpc_retain(server_peer);
        unsafe { invoke_event_handler(listener_handler, server_peer) };
        xpc_release(server_peer);
        release_block(listener_handler);
    }
    client
}

extern "C" fn connection_set_event_handler(connection: Id, handler: usize) {
    let Some(state) = connection_state_of(connection) else {
        return;
    };
    let copied = copy_block(handler);
    let previous = {
        let mut guard = state.lock().unwrap();
        std::mem::replace(&mut guard.event_handler, copied)
    };
    release_block(previous);
    flush_queued_events(&state);
}

extern "C" fn connection_set_target_queue(connection: Id, queue: usize) {
    let Some(state) = connection_state_of(connection) else {
        return;
    };
    if queue != 0 {
        counted::retain(queue);
    }
    let previous = {
        let mut guard = state.lock().unwrap();
        std::mem::replace(&mut guard.target_queue, queue)
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn connection_resume(connection: Id) {
    let Some(state) = connection_state_of(connection) else {
        return;
    };
    state.lock().unwrap().resumed = true;
    flush_queued_events(&state);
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
    let (handler, own_replies, peer_state, incoming, peers) = {
        let mut guard = state.lock().unwrap();
        if guard.cancelled {
            return;
        }
        guard.cancelled = true;
        let handler = copy_block(guard.event_handler);
        let own_replies: Vec<PendingReply> = guard.pending_replies.drain().map(|(_, entry)| entry).collect();
        let peer_state = guard.peer_state.take();
        let incoming: Vec<Id> = guard.pending_incoming.drain(..).collect();
        let peers: Vec<Id> = guard.pending_peers.drain(..).collect();
        (handler, own_replies, peer_state, incoming, peers)
    };
    let error = singletons().error_invalid;
    let mut peer_handler = 0;
    if let Some(peer) = peer_state {
        let peer_replies: Vec<PendingReply> = {
            let mut peer_guard = peer.lock().unwrap();
            // The other end hears once that the conversation is over, and is over itself.
            if peer_guard.resumed && !peer_guard.cancelled {
                peer_guard.cancelled = true;
                peer_handler = copy_block(peer_guard.event_handler);
            }
            if peer_guard
                .peer_state
                .as_ref()
                .is_some_and(|back| Arc::ptr_eq(back, &state))
            {
                peer_guard.peer_state = None;
            }
            peer_guard.pending_replies.drain().map(|(_, entry)| entry).collect()
        };
        for pending in peer_replies {
            deliver_pending_reply(pending, error);
        }
    }
    for pending in own_replies {
        deliver_pending_reply(pending, error);
    }
    for message in incoming {
        xpc_release(message);
    }
    for peer in peers {
        connection_cancel(peer);
        xpc_release(peer);
    }
    for told in [handler, peer_handler] {
        if told != 0 {
            unsafe { invoke_event_handler(told, error) };
            release_block(told);
        }
    }
}

extern "C" fn connection_send_message(connection: Id, message: Id) {
    if connection == 0 || message == 0 {
        return;
    }
    let Some(state) = connection_state_of(connection) else {
        return;
    };
    if let Some(token) = dictionary_reply_token(message) {
        let peer_state = {
            let guard = state.lock().unwrap();
            if guard.cancelled {
                return;
            }
            guard.peer_state.clone()
        };
        if let Some(target_state) = peer_state {
            let waiter = target_state.lock().unwrap().pending_replies.remove(&token);
            if let Some(pending) = waiter {
                clear_dictionary_reply_token(message);
                deliver_pending_reply(pending, message);
            }
        }
        return;
    }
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
    prepare_dictionary_delivery(message, remote, None);
    let _ = deliver_to_peer(&target_state, message);
}

extern "C" fn connection_send_message_with_reply(
    connection: Id,
    message: Id,
    reply_queue: usize,
    reply_handler: usize,
) {
    if connection == 0 || message == 0 {
        deliver_async_error(reply_queue, reply_handler);
        return;
    }
    let Some(state) = connection_state_of(connection) else {
        deliver_async_error(reply_queue, reply_handler);
        return;
    };
    let copied_handler = copy_block(reply_handler);
    let token = next_reply_token();
    let route = {
        let mut guard = state.lock().unwrap();
        if guard.cancelled {
            None
        } else if let (Some(remote), Some(target_state)) = (guard.peer_connection, guard.peer_state.clone()) {
            if reply_queue != 0 {
                counted::retain(reply_queue);
            }
            guard.pending_replies.insert(
                token,
                PendingReply::Async {
                    queue: reply_queue,
                    handler: copied_handler,
                },
            );
            Some((remote, target_state))
        } else {
            None
        }
    };
    let Some((remote, target_state)) = route else {
        if copied_handler != 0 {
            let error = singletons().error_invalid;
            dispatch_closure(reply_queue, move || {
                unsafe { invoke_event_handler(copied_handler, error) };
                release_block(copied_handler);
            });
        }
        return;
    };
    let prepared = prepare_dictionary_delivery(message, remote, Some(token));
    if !prepared || !deliver_to_peer(&target_state, message) {
        let leftover = state.lock().unwrap().pending_replies.remove(&token);
        if let Some(pending) = leftover {
            deliver_pending_reply(pending, singletons().error_invalid);
        }
    }
}

extern "C" fn connection_send_message_with_reply_sync(connection: Id, message: Id) -> Id {
    let error = singletons().error_invalid;
    if connection == 0 || message == 0 {
        return error;
    }
    let Some(state) = connection_state_of(connection) else {
        return error;
    };
    let waiter = Arc::new(SyncReplyWaiter {
        result: Mutex::new(None),
        ready: Condvar::new(),
    });
    let token = next_reply_token();
    let route = {
        let mut guard = state.lock().unwrap();
        if guard.cancelled {
            None
        } else if let (Some(remote), Some(target_state)) = (guard.peer_connection, guard.peer_state.clone()) {
            guard
                .pending_replies
                .insert(token, PendingReply::Sync(Arc::clone(&waiter)));
            Some((remote, target_state))
        } else {
            None
        }
    };
    let Some((remote, target_state)) = route else {
        return error;
    };
    let prepared = prepare_dictionary_delivery(message, remote, Some(token));
    if !prepared || !deliver_to_peer(&target_state, message) {
        let leftover = state.lock().unwrap().pending_replies.remove(&token);
        if let Some(pending) = leftover {
            deliver_pending_reply(pending, error);
        }
    }
    let mut slot = waiter.result.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while slot.is_none() {
        slot = waiter.ready.wait(slot).unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    slot.take().unwrap_or(error)
}
