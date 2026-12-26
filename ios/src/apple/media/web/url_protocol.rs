//! Foundation `NSCachedURLResponse`, `NSURLCache` in-memory backing, and `NSURLProtocol`.
//!
//! Registered by `super::register` so games and SDKs can store cached URL responses in memory,
//! query usage, register protocol classes, and attach custom properties to `NSURLRequest`s.
//!
//! Uses `crate::apple::core_data::{data, string}`, `crate::apple::shared::{counted, object,
//! properties, stubs}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: cache/protocol tables, `register`, `NSCachedURLResponse` handlers,
//! `NSURLCache` handlers, and `NSURLProtocol` handlers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::url_cache_entries::{self, cached_data, cached_response, request_cache_key};
use crate::apple::core_data::{data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

type ProtocolCallback = Box<dyn FnOnce(Id, Vec<u8>, Id) + Send>;

struct ProtocolClientState {
    owner: Id,
    protocol: Id,
    response: Id,
    body: Vec<u8>,
    redirects: u8,
    on_done: Option<ProtocolCallback>,
}

impl Drop for ProtocolClientState {
    fn drop(&mut self) {
        if self.response != 0 {
            counted::release(self.response);
        }
        if self.protocol != 0 {
            counted::release(self.protocol);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveSlot {
    Starting,
    Cancelled,
    Active(Id),
}

static REGISTERED_PROTOCOLS: Mutex<Vec<Class>> = Mutex::new(Vec::new());
static REQUEST_PROPERTIES: Mutex<Option<HashMap<(Id, String), Id>>> = Mutex::new(None);
static PROTOCOL_CLIENTS: Mutex<Option<HashMap<Id, ProtocolClientState>>> = Mutex::new(None);
static ACTIVE_PROTOCOLS: Mutex<Option<HashMap<Id, ActiveSlot>>> = Mutex::new(None);

/// Registers `NSCachedURLResponse`, `NSURLCache` entry methods, and `NSURLProtocol`.
pub(super) fn register() {
    url_cache_entries::register();

    let protocol = define_class("NSURLProtocol", "NSObject", 8);
    class_methods(
        protocol,
        &[
            ("registerClass:", protocol_register_class as usize),
            ("unregisterClass:", protocol_unregister_class as usize),
            ("canInitWithRequest:", stubs::return_false as usize),
            ("canonicalRequestForRequest:", protocol_canonical_request as usize),
            (
                "requestIsCacheEquivalent:toRequest:",
                protocol_requests_equivalent as usize,
            ),
            ("propertyForKey:inRequest:", protocol_get_property as usize),
            ("setProperty:forKey:inRequest:", protocol_set_property as usize),
            ("removePropertyForKey:inRequest:", protocol_remove_property as usize),
        ],
    );
    methods(
        protocol,
        &[
            ("initWithRequest:cachedResponse:client:", protocol_init as usize),
            ("client", protocol_client as usize),
            ("request", protocol_request as usize),
            ("cachedResponse", protocol_cached_response as usize),
            ("startLoading", stubs::return_nothing as usize),
            ("stopLoading", stubs::return_nothing as usize),
        ],
    );

    let client = define_class("_GBURLProtocolClient", "NSObject", 8);
    methods(
        client,
        &[
            (
                "URLProtocol:didReceiveResponse:cacheStoragePolicy:",
                client_did_receive_response as usize,
            ),
            ("URLProtocol:didLoadData:", client_did_load_data as usize),
            ("URLProtocolDidFinishLoading:", client_did_finish as usize),
            ("URLProtocol:didFailWithError:", client_did_fail as usize),
            (
                "URLProtocol:wasRedirectedToRequest:redirectResponse:",
                client_was_redirected as usize,
            ),
            ("URLProtocol:cachedResponseIsValid:", client_cached_valid as usize),
        ],
    );
}

/// Attempts to handle `request` through the most recently registered `NSURLProtocol` subclass.
///
/// Tracks the active protocol atomically under `owner` so cancellation, completion, and redirects
/// never double-release or cancel a superseded redirect instance. A file on this phone, or an address
/// that holds its own content, is answered right here when no such class wants it.
pub(super) fn try_start_protocol(owner: Id, request: Id, on_done: ProtocolCallback) -> bool {
    let shared = Arc::new(Mutex::new(Some(on_done)));
    let of_game = shared.clone();
    let tell = move |shared: &Mutex<Option<ProtocolCallback>>, response, body, error| {
        let waiting = shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
        if let Some(done) = waiting {
            done(response, body, error);
        }
    };
    if start_protocol_with_depth(
        owner,
        0,
        request,
        0,
        Box::new(move |response, body, error| tell(&of_game, response, body, error)),
    ) {
        return true;
    }
    let Some((response, body, error)) = super::local_address::answer(request) else {
        return false;
    };
    tell(&shared, response, body, error);
    true
}

fn clear_starting(owner: Id, replacing: Id) -> bool {
    if replacing != 0 {
        return false;
    }
    let mut active = ACTIVE_PROTOCOLS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(table) = active.as_mut() else {
        return false;
    };
    match table.get(&owner).copied() {
        Some(ActiveSlot::Cancelled) => {
            table.remove(&owner);
            true
        }
        Some(ActiveSlot::Starting) => {
            table.remove(&owner);
            false
        }
        _ => false,
    }
}

fn start_protocol_with_depth(owner: Id, replacing: Id, request: Id, redirects: u8, on_done: ProtocolCallback) -> bool {
    if request == 0 || redirects >= 8 {
        return false;
    }
    let candidates: Vec<Class> = {
        let guard = REGISTERED_PROTOCOLS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_empty() {
            return false;
        }
        guard.iter().rev().copied().collect()
    };
    if replacing == 0 {
        ACTIVE_PROTOCOLS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(owner, ActiveSlot::Starting);
    }
    let Some(chosen) = candidates
        .into_iter()
        .find(|&candidate| runtime::send(candidate, "canInitWithRequest:", &[request]) & 0xFF != 0)
    else {
        return clear_starting(owner, replacing);
    };
    let canonical = runtime::send(chosen, "canonicalRequestForRequest:", &[request]);
    let effective = if canonical != 0 { canonical } else { request };
    let client = runtime::alloc_instance(runtime::class_named("_GBURLProtocolClient"));
    PROTOCOL_CLIENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            client,
            ProtocolClientState {
                owner,
                protocol: 0,
                response: 0,
                body: Vec::new(),
                redirects,
                on_done: Some(on_done),
            },
        );
    let allocated = runtime::send(chosen, "alloc", &[]);
    let instance = runtime::send(
        allocated,
        "initWithRequest:cachedResponse:client:",
        &[effective, 0, client],
    );
    if instance == 0 {
        let removed = PROTOCOL_CLIENTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|table| table.remove(&client));
        drop(removed);
        counted::release(client);
        return clear_starting(owner, replacing);
    }
    if let Some(state) = PROTOCOL_CLIENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&client))
    {
        state.protocol = instance;
    }
    // Hold one ref for `ACTIVE_PROTOCOLS` plus one local ref across `startLoading` before publishing.
    counted::keep(instance);
    counted::keep(instance);
    counted::release(client);
    let (installed, was_cancelled, previous) = {
        let mut active = ACTIVE_PROTOCOLS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let table = active.get_or_insert_with(HashMap::new);
        let expected = if replacing == 0 {
            ActiveSlot::Starting
        } else {
            ActiveSlot::Active(replacing)
        };
        if table.get(&owner).copied() == Some(expected) {
            let old = match table.insert(owner, ActiveSlot::Active(instance)) {
                Some(ActiveSlot::Active(previous_instance)) => previous_instance,
                _ => 0,
            };
            (true, false, old)
        } else {
            let cancelled = replacing == 0 && table.get(&owner).copied() == Some(ActiveSlot::Cancelled);
            if cancelled {
                table.remove(&owner);
            }
            (false, cancelled, 0)
        }
    };
    if previous != 0 {
        counted::release(previous);
    }
    if !installed {
        stop_protocol(instance);
        counted::release(instance);
        return was_cancelled;
    }
    let still_active = ACTIVE_PROTOCOLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&owner).copied())
        == Some(ActiveSlot::Active(instance));
    if still_active {
        runtime::send(instance, "startLoading", &[]);
    }
    counted::release(instance);
    true
}

/// Releases the active protocol reference for `owner` once delivery finishes (if not cancelled).
pub(super) fn finish_protocol(owner: Id) {
    let removed = ACTIVE_PROTOCOLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&owner));
    if let Some(ActiveSlot::Active(instance)) = removed {
        counted::release(instance);
    }
}

/// Atomically claims and stops `owner`'s active protocol (or marks an in-flight start cancelled).
pub(super) fn cancel_protocol(owner: Id) {
    let to_stop = {
        let mut active = ACTIVE_PROTOCOLS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        active
            .as_mut()
            .and_then(|table| match table.get(&owner).copied() {
                Some(ActiveSlot::Starting) => {
                    table.insert(owner, ActiveSlot::Cancelled);
                    None
                }
                Some(ActiveSlot::Active(instance)) => {
                    table.remove(&owner);
                    Some(instance)
                }
                _ => None,
            })
            .unwrap_or_default()
    };
    if to_stop != 0 {
        stop_protocol(to_stop);
    }
}

fn stop_protocol(instance: Id) {
    if instance == 0 {
        return;
    }
    let client = runtime::send(instance, "client", &[]);
    if client != 0 {
        let removed = PROTOCOL_CLIENTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|table| table.remove(&client));
        drop(removed);
    }
    runtime::send(instance, "stopLoading", &[]);
    counted::release(instance);
}

extern "C" fn protocol_register_class(_: Class, _: Sel, candidate: Class) -> bool {
    if candidate == 0 {
        return false;
    }
    let mut guard = REGISTERED_PROTOCOLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !guard.contains(&candidate) {
        guard.push(candidate);
    }
    true
}

extern "C" fn protocol_unregister_class(_: Class, _: Sel, candidate: Class) {
    REGISTERED_PROTOCOLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retain(|&existing| existing != candidate);
}

extern "C" fn protocol_canonical_request(_: Class, _: Sel, request: Id) -> Id {
    request
}

extern "C" fn protocol_requests_equivalent(_: Class, _: Sel, first: Id, second: Id) -> bool {
    match (request_cache_key(first), request_cache_key(second)) {
        (Some(left), Some(right)) => left == right,
        _ => first == second,
    }
}

extern "C" fn protocol_get_property(_: Class, _: Sel, key: Id, request: Id) -> Id {
    if key == 0 || request == 0 {
        return 0;
    }
    let found = {
        let guard = REQUEST_PROPERTIES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let value = guard
            .as_ref()
            .and_then(|table| table.get(&(request, string::get(key))).copied())
            .unwrap_or(0);
        if value != 0 {
            counted::keep(value);
        }
        value
    };
    if found != 0 {
        counted::autorelease(found)
    } else {
        0
    }
}

extern "C" fn protocol_set_property(_: Class, _: Sel, value: Id, key: Id, request: Id) {
    if key == 0 || request == 0 {
        return;
    }
    if value != 0 {
        counted::keep(value);
    }
    let previous = {
        let mut guard = REQUEST_PROPERTIES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let table = guard.get_or_insert_with(HashMap::new);
        if value == 0 {
            table.remove(&(request, string::get(key)))
        } else {
            table.insert((request, string::get(key)), value)
        }
    };
    if let Some(old) = previous {
        counted::release(old);
    }
}

extern "C" fn protocol_remove_property(_: Class, _: Sel, key: Id, request: Id) {
    if key == 0 || request == 0 {
        return;
    }
    let previous = REQUEST_PROPERTIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&(request, string::get(key))));
    if let Some(old) = previous {
        counted::release(old);
    }
}

extern "C" fn protocol_init(this: Id, _: Sel, request: Id, cached: Id, client: Id) -> Id {
    property_set_object(this, "request", request);
    property_set_object(this, "cachedResponse", cached);
    property_set_object(this, "client", client);
    this
}

extern "C" fn protocol_client(this: Id, _: Sel) -> Id {
    property_get(this, "client").unwrap_or(0) as Id
}

extern "C" fn protocol_request(this: Id, _: Sel) -> Id {
    property_get(this, "request").unwrap_or(0) as Id
}

extern "C" fn protocol_cached_response(this: Id, _: Sel) -> Id {
    property_get(this, "cachedResponse").unwrap_or(0) as Id
}

extern "C" fn client_did_receive_response(this: Id, _: Sel, _protocol: Id, response: Id, _policy: usize) {
    if response != 0 {
        counted::keep(response);
    }
    let previous = PROTOCOL_CLIENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
        .map(|state| std::mem::replace(&mut state.response, response))
        .unwrap_or(response);
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn client_did_load_data(this: Id, _: Sel, _protocol: Id, chunk: Id) {
    if chunk == 0 {
        return;
    }
    let bytes = data::bytes(chunk);
    if let Some(state) = PROTOCOL_CLIENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
    {
        state.body.extend_from_slice(&bytes);
    }
}

extern "C" fn client_did_finish(this: Id, _: Sel, _protocol: Id) {
    let removed = PROTOCOL_CLIENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&this));
    if let Some(mut state) = removed {
        let response = std::mem::replace(&mut state.response, 0);
        let body = std::mem::take(&mut state.body);
        if let Some(callback) = state.on_done.take() {
            callback(response, body, 0);
        }
        if response != 0 {
            counted::release(response);
        }
    }
}

extern "C" fn client_did_fail(this: Id, _: Sel, _protocol: Id, error: Id) {
    let removed = PROTOCOL_CLIENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&this));
    if let Some(mut state) = removed {
        if let Some(callback) = state.on_done.take() {
            callback(0, Vec::new(), error);
        }
    }
}

extern "C" fn client_was_redirected(this: Id, _: Sel, _protocol: Id, request: Id, _response: Id) {
    let removed = PROTOCOL_CLIENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&this));
    let Some(mut state) = removed else {
        return;
    };
    let Some(callback) = state.on_done.take() else {
        return;
    };
    let next_depth = state.redirects.saturating_add(1);
    let owner = state.owner;
    let current = state.protocol;
    if request != 0 {
        let holder = std::sync::Arc::new(std::sync::Mutex::new(Some(callback)));
        let forwarded = holder.clone();
        if start_protocol_with_depth(
            owner,
            current,
            request,
            next_depth,
            Box::new(move |next_response, body, error| {
                let waiting = forwarded.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
                if let Some(done) = waiting {
                    done(next_response, body, error);
                }
            }),
        ) {
            return;
        }
        let pending = holder.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
        if let Some(done) = pending {
            done(0, Vec::new(), super::transport::offline_error());
        }
    } else {
        callback(0, Vec::new(), super::transport::offline_error());
    }
}

extern "C" fn client_cached_valid(this: Id, _: Sel, protocol: Id, cached: Id) {
    if cached != 0 {
        client_did_receive_response(this, 0, protocol, cached_response(cached, 0), 0);
        client_did_load_data(this, 0, protocol, cached_data(cached, 0));
    }
    client_did_finish(this, 0, protocol);
}
