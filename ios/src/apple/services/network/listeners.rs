//! Network framework inbound listeners (`nw_listener_t`), Bonjour advertisement, and C entry points.
//!
//! Used by `super::register` and `super::listener_worker` to create TCP/UDP listeners, report
//! bound ports, deliver state/new-connection/advertised-endpoint callbacks on the caller's queue,
//! and coordinate cancellation cleanly without leaking idle threads.
//!
//! Uses `super::{connection_io, endpoints, interfaces, listener_worker, parameters, socket_helpers,
//! support}`, `crate::apple::shared::counted`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach::BlockHeader`, and `crate::loader::symbols`.
//!
//! Main parts, in order: listener state constants, `ListenerCore`/`ListenerInner`, `register`,
//! shared notification/cleanup helpers for `listener_worker`, and all 10 `nw_listener_*` C entry
//! points.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};

use super::connection_io::{register_local_bonjour, unregister_local_bonjour};
use super::endpoints::{create_bonjour_endpoint_rust, parse_port_string, EndpointKind};
use super::interfaces::{advertise_descriptor_snapshot, AdvertiseDescriptorSnapshot};
use super::listener_worker::run_listener_worker;
use super::parameters::{self, ParametersSnapshot};
use super::socket_helpers::{WakePipe, DARWIN_EINVAL};
use super::support::{
    copy_block, create_posix_error, define_network_class, dispatch_closure, read_cstring, release_block,
};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

/// `nw_listener_state_t` values matching `<Network/listener.h>`.
pub(super) const LISTENER_STATE_READY: i32 = 2;
pub(super) const LISTENER_STATE_FAILED: i32 = 3;
pub(super) const LISTENER_STATE_CANCELLED: i32 = 4;

pub(super) struct ListenerCore {
    pub(super) parameters: ParametersSnapshot,
    pub(super) requested_port: u16,
    pub(super) bound_port: u16,
    pub(super) bound_address: Option<SocketAddr>,
    pub(super) queue: usize,
    pub(super) self_retain: Id,
    pub(super) state: i32,
    pub(super) started: bool,
    pub(super) worker_exited: bool,
    pub(super) cancelled: bool,
    pub(super) advertise_descriptor: Option<AdvertiseDescriptorSnapshot>,
    pub(super) advertised_active: Option<AdvertiseDescriptorSnapshot>,
    pub(super) state_handler: usize,
    pub(super) new_connection_handler: usize,
    pub(super) advertised_endpoint_handler: usize,
}

pub(super) struct ListenerInner {
    pub(super) core: Mutex<ListenerCore>,
    pub(super) wake_pipe: Option<WakePipe>,
}

impl ListenerInner {
    pub(super) fn wake(&self) {
        if let Some(pipe) = &self.wake_pipe {
            pipe.wake();
        }
    }
}

static LISTENER_CLASS: OnceLock<Class> = OnceLock::new();

fn listeners() -> &'static Mutex<HashMap<Id, Arc<ListenerInner>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, Arc<ListenerInner>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all 10 `nw_listener_*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    LISTENER_CLASS.set(define_network_class("OS_nw_listener")).ok();

    registry.function("nw_listener_create", listener_create as usize);
    registry.function("nw_listener_create_with_port", listener_create_with_port as usize);
    registry.function("nw_listener_get_port", listener_get_port as usize);
    registry.function("nw_listener_set_queue", listener_set_queue as usize);
    registry.function(
        "nw_listener_set_state_changed_handler",
        listener_set_state_changed_handler as usize,
    );
    registry.function(
        "nw_listener_set_new_connection_handler",
        listener_set_new_connection_handler as usize,
    );
    registry.function(
        "nw_listener_set_advertise_descriptor",
        listener_set_advertise_descriptor as usize,
    );
    registry.function(
        "nw_listener_set_advertised_endpoint_changed_handler",
        listener_set_advertised_endpoint_changed_handler as usize,
    );
    registry.function("nw_listener_start", listener_start as usize);
    registry.function("nw_listener_cancel", listener_cancel as usize);
}

/// Dispatches an accepted inbound `nw_connection_t` onto the listener's dispatch queue.
pub(super) fn deliver_new_connection(inner: &Arc<ListenerInner>, connection: Id) {
    if connection == 0 {
        return;
    }
    let (queue, handler) = {
        let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if core.cancelled {
            (0, 0)
        } else {
            (core.queue, copy_block(core.new_connection_handler))
        }
    };
    if handler == 0 {
        counted::release(connection);
        return;
    }
    dispatch_closure(queue, move || {
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        invoke(handler, connection);
        counted::release(connection);
        release_block(handler);
    });
}

/// Publishes the listener's configured Bonjour service in-process and notifies its handler.
pub(super) fn publish_bonjour_if_configured(inner: &Arc<ListenerInner>, bound_address: SocketAddr) {
    let (queue, handler, descriptor) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(entry) = core.advertise_descriptor.clone() else {
            return;
        };
        core.advertised_active = Some(entry.clone());
        (core.queue, copy_block(core.advertised_endpoint_handler), entry)
    };
    register_local_bonjour(
        &descriptor.domain,
        &descriptor.service_type,
        &descriptor.name,
        bound_address,
        &descriptor.text_record,
    );
    if handler != 0 {
        let endpoint = create_bonjour_endpoint_rust(&descriptor.name, &descriptor.service_type, &descriptor.domain);
        dispatch_closure(queue, move || {
            let invoke: extern "C" fn(usize, Id, bool) =
                unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
            invoke(handler, endpoint, true);
            counted::release(endpoint);
            release_block(handler);
        });
    }
}

/// Delivers a listener state transition onto its queue if not already cancelled or in `next_state`.
pub(super) fn transition_listener_state(inner: &Arc<ListenerInner>, next_state: i32, error: Id) {
    let (queue, handler) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if core.state == LISTENER_STATE_CANCELLED || core.state == next_state {
            return;
        }
        core.state = next_state;
        (core.queue, copy_block(core.state_handler))
    };
    if handler == 0 {
        return;
    }
    if error != 0 {
        counted::retain(error);
    }
    dispatch_closure(queue, move || {
        let invoke: extern "C" fn(usize, i32, Id) =
            unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        invoke(handler, next_state, error);
        if error != 0 {
            counted::release(error);
        }
        release_block(handler);
    });
}

/// Withdraws Bonjour advertisement, reports `nw_listener_state_cancelled`, and releases handlers.
pub(super) fn finalize_listener_cancelled(inner: &Arc<ListenerInner>) {
    withdraw_bonjour_if_active(inner);
    transition_listener_state(inner, LISTENER_STATE_CANCELLED, 0);
    let (handlers, self_retain) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core.worker_exited = true;
        (
            [
                std::mem::replace(&mut core.state_handler, 0),
                std::mem::replace(&mut core.new_connection_handler, 0),
                std::mem::replace(&mut core.advertised_endpoint_handler, 0),
            ],
            std::mem::replace(&mut core.self_retain, 0),
        )
    };
    for block in handlers {
        release_block(block);
    }
    if self_retain != 0 {
        counted::release(self_retain);
    }
}

fn allocate_listener(requested_port: u16, parameters: ParametersSnapshot) -> Id {
    let Some(&class) = LISTENER_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    let inner = Arc::new(ListenerInner {
        core: Mutex::new(ListenerCore {
            parameters,
            requested_port,
            bound_port: requested_port,
            bound_address: None,
            queue: 0,
            self_retain: 0,
            state: 0,
            started: false,
            worker_exited: false,
            cancelled: false,
            advertise_descriptor: None,
            advertised_active: None,
            state_handler: 0,
            new_connection_handler: 0,
            advertised_endpoint_handler: 0,
        }),
        wake_pipe: WakePipe::create(),
    });
    listeners()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, inner);
    counted::track(object_id, clean_up_listener);
    object_id
}

fn lookup_listener(listener: Id) -> Option<Arc<ListenerInner>> {
    listeners()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&listener)
        .cloned()
}

fn clean_up_listener(object_id: Id) {
    let removed = listeners()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(inner) = removed {
        let (queue, handlers, advertised) = {
            let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            core.cancelled = true;
            let queue = std::mem::replace(&mut core.queue, 0);
            let handlers = [
                std::mem::replace(&mut core.state_handler, 0),
                std::mem::replace(&mut core.new_connection_handler, 0),
                std::mem::replace(&mut core.advertised_endpoint_handler, 0),
            ];
            (queue, handlers, core.advertised_active.take())
        };
        inner.wake();
        if let Some(entry) = advertised {
            unregister_local_bonjour(&entry.domain, &entry.service_type, &entry.name);
        }
        if queue != 0 {
            counted::release(queue);
        }
        for block in handlers {
            release_block(block);
        }
    }
    super::privacy::forget_extra_listener(object_id);
    runtime::object_finished(object_id);
}

fn withdraw_bonjour_if_active(inner: &Arc<ListenerInner>) {
    let (queue, handler, removed) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(entry) = core.advertised_active.take() else {
            return;
        };
        (core.queue, copy_block(core.advertised_endpoint_handler), entry)
    };
    unregister_local_bonjour(&removed.domain, &removed.service_type, &removed.name);
    if handler != 0 {
        let endpoint = create_bonjour_endpoint_rust(&removed.name, &removed.service_type, &removed.domain);
        dispatch_closure(queue, move || {
            let invoke: extern "C" fn(usize, Id, bool) =
                unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
            invoke(handler, endpoint, false);
            counted::release(endpoint);
            release_block(handler);
        });
    }
}

fn set_listener_handler(listener: Id, handler: usize, pick: impl FnOnce(&mut ListenerCore) -> &mut usize) {
    let copied = copy_block(handler);
    let previous = match lookup_listener(listener) {
        Some(inner) => {
            let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if core.cancelled {
                copied
            } else {
                std::mem::replace(pick(&mut core), copied)
            }
        }
        None => copied,
    };
    release_block(previous);
}

extern "C" fn listener_create(parameters: Id) -> Id {
    let snapshot = parameters::snapshot(parameters);
    let port = match &snapshot.local_endpoint {
        Some(EndpointKind::Address { port, .. }) | Some(EndpointKind::Host { port, .. }) => *port,
        _ => 0,
    };
    allocate_listener(port, snapshot)
}

extern "C" fn listener_create_with_port(port: *const libc::c_char, parameters: Id) -> Id {
    let Some(port_text) = read_cstring(port) else {
        return 0;
    };
    let trimmed = port_text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let parsed_port = if trimmed == "0" {
        0
    } else {
        let number = parse_port_string(trimmed);
        if number == 0 {
            return 0;
        }
        number
    };
    let snapshot = parameters::snapshot(parameters);
    allocate_listener(parsed_port, snapshot)
}

extern "C" fn listener_get_port(listener: Id) -> u16 {
    lookup_listener(listener).map_or(0, |inner| {
        inner
            .core
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .bound_port
    })
}

extern "C" fn listener_set_queue(listener: Id, queue: usize) {
    if queue != 0 {
        counted::retain(queue);
    }
    let previous = match lookup_listener(listener) {
        Some(inner) => {
            let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if core.cancelled {
                queue
            } else {
                std::mem::replace(&mut core.queue, queue)
            }
        }
        None => queue,
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn listener_set_state_changed_handler(listener: Id, handler: usize) {
    set_listener_handler(listener, handler, |core| &mut core.state_handler);
}

extern "C" fn listener_set_new_connection_handler(listener: Id, handler: usize) {
    set_listener_handler(listener, handler, |core| &mut core.new_connection_handler);
}

extern "C" fn listener_set_advertise_descriptor(listener: Id, advertise_descriptor: Id) {
    let Some(inner) = lookup_listener(listener) else {
        return;
    };
    let next = advertise_descriptor_snapshot(advertise_descriptor);
    let bound_address = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core.advertise_descriptor = next;
        core.bound_address
    };
    if let Some(address) = bound_address {
        withdraw_bonjour_if_active(&inner);
        publish_bonjour_if_configured(&inner, address);
    }
}

extern "C" fn listener_set_advertised_endpoint_changed_handler(listener: Id, handler: usize) {
    set_listener_handler(listener, handler, |core| &mut core.advertised_endpoint_handler);
}

extern "C" fn listener_start(listener: Id) {
    let Some(inner) = lookup_listener(listener) else {
        return;
    };
    counted::retain(listener);
    let should_start = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if core.started || core.cancelled {
            false
        } else {
            core.started = true;
            core.self_retain = listener;
            true
        }
    };
    if !should_start {
        counted::release(listener);
        return;
    }
    let worker_inner = inner.clone();
    if std::thread::Builder::new()
        .name("nw-listener".into())
        .spawn(move || run_listener_worker(worker_inner))
        .is_err()
    {
        let error = create_posix_error(DARWIN_EINVAL);
        transition_listener_state(&inner, LISTENER_STATE_FAILED, error);
        counted::release(error);
        let should_finalize_cancel = {
            let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            core.worker_exited = true;
            core.cancelled
        };
        if should_finalize_cancel {
            finalize_listener_cancelled(&inner);
        }
    }
}

extern "C" fn listener_cancel(listener: Id) {
    let Some(inner) = lookup_listener(listener) else {
        return;
    };
    let finalize_now = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if core.cancelled {
            return;
        }
        core.cancelled = true;
        !core.started || core.worker_exited
    };
    if finalize_now {
        finalize_listener_cancelled(&inner);
    } else {
        inner.wake();
    }
}
