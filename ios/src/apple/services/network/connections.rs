//! Network framework connections (`nw_connection_t`) state, registry, and C entry points.
//!
//! Used by `super::register` and `super::listener_worker` to create outbound and inbound
//! connections, configure dispatch queues and callbacks, control start/restart/cancel/batch
//! lifecycle operations, and enqueue sends and receives.
//!
//! Uses `super::{connection_worker, content_context, endpoints, parameters, path_monitor,
//! protocols, socket_helpers, support}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: connection state constants, shared `ConnectionInner` and queue types,
//! `register`, inbound-connection builders for listeners, and the `nw_connection_*` C entry
//! points.

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::os::unix::io::RawFd;
use std::sync::{Arc, Mutex, OnceLock};

use super::connection_worker::{
    clean_up_connection_inner, deliver_receive_completion, deliver_send_completion, finalize_cancelled,
    finish_worker_failed, run_connection_worker, ConnectionInnerHandle, InboundUdpChannel,
};
use super::content_context::{context_is_final, create_received_context, is_idempotent_completion};
use super::endpoints::create_endpoint_from_socket_address;
use super::parameters::{self, ParametersSnapshot};
use super::path_monitor::{create_connection_path, PATH_STATUS_SATISFIED, PATH_STATUS_UNSATISFIED};
use super::protocols::{
    self, allocate_metadata, IpMetadataState, ProtocolKind, ProtocolMetadataState, TcpMetadataState,
};
use super::socket_helpers::{query_tcp_buffers, set_nonblocking, WakePipe, DARWIN_ECANCELED, DARWIN_EINVAL};
use super::support::{
    bytes_from_dispatch_data, copy_block, create_posix_error, define_network_class, release_block, ERROR_DOMAIN_POSIX,
};
use super::websocket_frames::{
    create_connection_websocket_metadata, extract_context_websocket_metadata, WebSocketSendMetadata,
};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach;
use crate::loader::symbols::Registry;

/// `nw_connection_state_t` values matching `<Network/connection.h>`.
pub(super) const CONNECTION_STATE_WAITING: i32 = 1;
pub(super) const CONNECTION_STATE_PREPARING: i32 = 2;
pub(super) const CONNECTION_STATE_READY: i32 = 3;
pub(super) const CONNECTION_STATE_FAILED: i32 = 4;
pub(super) const CONNECTION_STATE_CANCELLED: i32 = 5;

pub(super) const STREAM_MESSAGE_CHUNK_BYTES: usize = 65536;

pub(super) struct PendingSend {
    pub(super) bytes: Vec<u8>,
    pub(super) offset: usize,
    pub(super) is_complete: bool,
    pub(super) is_final_close: bool,
    pub(super) websocket: Option<WebSocketSendMetadata>,
    pub(super) completion: usize,
}

pub(super) struct PendingReceive {
    pub(super) minimum_length: usize,
    pub(super) maximum_length: usize,
    pub(super) is_message: bool,
    pub(super) accumulated: Vec<u8>,
    pub(super) completion: usize,
}

pub(super) enum ConnectionTransport {
    Outbound,
    AcceptedTcp {
        descriptor: RawFd,
        local_address: Option<SocketAddr>,
        remote_address: Option<SocketAddr>,
    },
    AcceptedUdp {
        channel: Arc<Mutex<InboundUdpChannel>>,
        local_address: Option<SocketAddr>,
        remote_address: SocketAddr,
    },
}

pub(super) struct ConnectionCore {
    pub(super) endpoint: Id,
    pub(super) parameters: ParametersSnapshot,
    pub(super) transport: ConnectionTransport,
    pub(super) queue: usize,
    pub(super) self_retain: Id,
    pub(super) state: i32,
    pub(super) started: bool,
    pub(super) worker_exited: bool,
    pub(super) viable: bool,
    pub(super) failing: bool,
    pub(super) cancelled: bool,
    pub(super) force_cancelled: bool,
    pub(super) cancel_current_attempt: bool,
    pub(super) restart_requested: bool,
    pub(super) eof_reached: bool,
    /// Why the connection failed (a Darwin error), or what a cancelled one reports.
    pub(super) failure_code: i32,
    pub(super) batch_depth: usize,
    pub(super) socket_descriptor: RawFd,
    pub(super) local_address: Option<SocketAddr>,
    pub(super) remote_address: Option<SocketAddr>,
    pub(super) is_loopback: bool,
    pub(super) state_handler: usize,
    pub(super) viability_handler: usize,
    pub(super) better_path_handler: usize,
    pub(super) path_handler: usize,
    pub(super) websocket_server_response: Id,
    pub(super) pending_sends: VecDeque<PendingSend>,
    pub(super) pending_receives: VecDeque<PendingReceive>,
}

pub(super) struct ConnectionInner {
    pub(super) core: Mutex<ConnectionCore>,
    pub(super) wake_pipe: Option<WakePipe>,
}

impl ConnectionInner {
    pub(super) fn wake(&self) {
        if let Some(pipe) = &self.wake_pipe {
            pipe.wake();
        }
    }
}

static CONNECTION_CLASS: OnceLock<Class> = OnceLock::new();

fn connections() -> &'static Mutex<HashMap<Id, Arc<ConnectionInner>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, Arc<ConnectionInner>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the `nw_connection_*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    CONNECTION_CLASS.set(define_network_class("OS_nw_connection")).ok();

    registry.function("nw_connection_create", connection_create as usize);
    registry.function("nw_connection_get_maximum_datagram_size", largest_datagram as usize);
    registry.function("nw_connection_copy_endpoint", connection_copy_endpoint as usize);
    registry.function("nw_connection_copy_current_path", connection_copy_current_path as usize);
    registry.function(
        "nw_connection_copy_protocol_metadata",
        connection_copy_protocol_metadata as usize,
    );
    registry.function("nw_connection_set_queue", connection_set_queue as usize);
    registry.function(
        "nw_connection_set_state_changed_handler",
        connection_set_state_changed_handler as usize,
    );
    registry.function(
        "nw_connection_set_viability_changed_handler",
        connection_set_viability_changed_handler as usize,
    );
    registry.function(
        "nw_connection_set_better_path_available_handler",
        connection_set_better_path_available_handler as usize,
    );
    registry.function(
        "nw_connection_set_path_changed_handler",
        connection_set_path_changed_handler as usize,
    );
    registry.function("nw_connection_start", connection_start as usize);
    registry.function("nw_connection_restart", connection_restart as usize);
    registry.function("nw_connection_cancel", connection_cancel as usize);
    registry.function("nw_connection_force_cancel", connection_force_cancel as usize);
    registry.function(
        "nw_connection_cancel_current_endpoint",
        connection_cancel_current_endpoint as usize,
    );
    registry.function("nw_connection_batch", connection_batch as usize);
    registry.function("nw_connection_send", connection_send as usize);
    registry.function("nw_connection_receive", connection_receive as usize);
    registry.function("nw_connection_receive_message", connection_receive_message as usize);
}

/// Creates a `+1` inbound TCP `nw_connection_t` wrapping an accepted descriptor.
pub(super) fn create_inbound_tcp_connection(
    descriptor: RawFd,
    local_address: Option<SocketAddr>,
    remote_address: Option<SocketAddr>,
    parameters: ParametersSnapshot,
) -> Id {
    set_nonblocking(descriptor, true);
    let endpoint = remote_address.map_or(0, create_endpoint_from_socket_address);
    let connection = allocate_connection(
        endpoint,
        parameters,
        ConnectionTransport::AcceptedTcp {
            descriptor,
            local_address,
            remote_address,
        },
    );
    if endpoint != 0 {
        counted::release(endpoint);
    }
    connection
}

/// Creates a `+1` inbound UDP `nw_connection_t` taking ownership of a duplicated send descriptor.
pub(super) fn create_inbound_udp_connection(
    send_descriptor: RawFd,
    local_address: Option<SocketAddr>,
    remote_address: SocketAddr,
    parameters: ParametersSnapshot,
) -> (Id, Arc<Mutex<InboundUdpChannel>>, Arc<ConnectionInnerHandle>) {
    let channel = Arc::new(Mutex::new(InboundUdpChannel {
        send_descriptor,
        peer_address: remote_address,
        incoming: VecDeque::new(),
        closed: false,
    }));
    let endpoint = create_endpoint_from_socket_address(remote_address);
    let connection = allocate_connection(
        endpoint,
        parameters,
        ConnectionTransport::AcceptedUdp {
            channel: channel.clone(),
            local_address,
            remote_address,
        },
    );
    counted::release(endpoint);
    let inner = lookup_connection(connection);
    (connection, channel, Arc::new(ConnectionInnerHandle::new(inner)))
}

fn allocate_connection(endpoint: Id, parameters: ParametersSnapshot, transport: ConnectionTransport) -> Id {
    let Some(&class) = CONNECTION_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    if endpoint != 0 {
        counted::retain(endpoint);
    }
    let inner = Arc::new(ConnectionInner {
        core: Mutex::new(ConnectionCore {
            endpoint,
            parameters,
            transport,
            queue: 0,
            self_retain: 0,
            state: 0,
            started: false,
            worker_exited: false,
            viable: false,
            failing: false,
            cancelled: false,
            force_cancelled: false,
            cancel_current_attempt: false,
            restart_requested: false,
            eof_reached: false,
            failure_code: DARWIN_ECANCELED,
            batch_depth: 0,
            socket_descriptor: -1,
            local_address: None,
            remote_address: None,
            is_loopback: true,
            state_handler: 0,
            viability_handler: 0,
            better_path_handler: 0,
            path_handler: 0,
            websocket_server_response: 0,
            pending_sends: VecDeque::new(),
            pending_receives: VecDeque::new(),
        }),
        wake_pipe: WakePipe::create(),
    });
    connections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, inner);
    counted::track(object_id, clean_up_connection);
    object_id
}

fn lookup_connection(connection: Id) -> Option<Arc<ConnectionInner>> {
    connections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&connection)
        .cloned()
}

fn clean_up_connection(object_id: Id) {
    let removed = connections()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(inner) = removed {
        clean_up_connection_inner(&inner);
    }
    runtime::object_finished(object_id);
}

fn set_handler(connection: Id, handler: usize, pick: impl FnOnce(&mut ConnectionCore) -> &mut usize) {
    let copied = copy_block(handler);
    let previous = match lookup_connection(connection) {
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

fn cancel_connection(connection: Id, force: bool) {
    let Some(inner) = lookup_connection(connection) else {
        return;
    };
    let finalize_now = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if core.cancelled {
            if force {
                core.force_cancelled = true;
            }
            return;
        }
        core.cancelled = true;
        core.force_cancelled = force;
        !core.started || core.worker_exited
    };
    if finalize_now {
        finalize_cancelled(&inner);
    } else {
        inner.wake();
    }
}

fn enqueue_receive(connection: Id, minimum_length: usize, maximum_length: usize, is_message: bool, completion: usize) {
    let completion_copy = copy_block(completion);
    let Some(inner) = lookup_connection(connection) else {
        release_block(completion_copy);
        return;
    };
    let bounded_minimum = if maximum_length > 0 {
        minimum_length.min(maximum_length)
    } else {
        minimum_length
    };
    let (rejected_queue, eof_queue, should_wake) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if core.cancelled || core.failing || core.state == CONNECTION_STATE_FAILED {
            (Some((core.queue, core.failure_code)), None, false)
        } else if core.eof_reached {
            (None, Some(core.queue), false)
        } else {
            core.pending_receives.push_back(PendingReceive {
                minimum_length: bounded_minimum,
                maximum_length,
                is_message,
                accumulated: Vec::new(),
                completion: completion_copy,
            });
            (None, None, core.batch_depth == 0)
        }
    };
    if let Some((queue, code)) = rejected_queue {
        let error = create_posix_error(code);
        deliver_receive_completion(queue, completion_copy, None, 0, true, error);
    } else if let Some(queue) = eof_queue {
        let context = create_received_context(true, Vec::new());
        deliver_receive_completion(queue, completion_copy, None, context, true, 0);
    } else if should_wake {
        inner.wake();
    }
}

extern "C" fn connection_create(endpoint: Id, parameters: Id) -> Id {
    if endpoint == 0 {
        return 0;
    }
    let snapshot = parameters::snapshot(parameters);
    allocate_connection(endpoint, snapshot, ConnectionTransport::Outbound)
}

extern "C" fn connection_copy_endpoint(connection: Id) -> Id {
    let Some(inner) = lookup_connection(connection) else {
        return 0;
    };
    let endpoint = inner
        .core
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .endpoint;
    if endpoint != 0 {
        counted::retain(endpoint);
    }
    endpoint
}

extern "C" fn connection_copy_current_path(connection: Id) -> Id {
    let Some(inner) = lookup_connection(connection) else {
        return 0;
    };
    let (state, local_address, remote_address, is_loopback) = {
        let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (core.state, core.local_address, core.remote_address, core.is_loopback)
    };
    let status = if state == CONNECTION_STATE_READY {
        PATH_STATUS_SATISFIED
    } else {
        PATH_STATUS_UNSATISFIED
    };
    create_connection_path(status, local_address, remote_address, is_loopback)
}

extern "C" fn connection_copy_protocol_metadata(connection: Id, definition: Id) -> Id {
    let (Some(inner), Some(wanted_kind)) = (lookup_connection(connection), protocols::definition_kind(definition))
    else {
        return 0;
    };
    let (descriptor, transport_kind, service_class, has_websocket, server_response) = {
        let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let response = if wanted_kind == ProtocolKind::WebSocket && core.websocket_server_response != 0 {
            counted::retain(core.websocket_server_response);
            core.websocket_server_response
        } else {
            0
        };
        (
            core.socket_descriptor,
            core.parameters.stack.transport_kind,
            core.parameters.service_class,
            core.parameters.stack.websocket_options.is_some(),
            response,
        )
    };
    match wanted_kind {
        ProtocolKind::Ip => allocate_metadata(ProtocolMetadataState::Ip(IpMetadataState {
            ecn_flag: 0,
            service_class,
            receive_time: 0,
        })),
        ProtocolKind::Tcp if transport_kind != Some(ProtocolKind::Udp) => {
            let (receive_buffer, send_buffer) = if descriptor >= 0 {
                query_tcp_buffers(descriptor)
            } else {
                (0, 0)
            };
            allocate_metadata(ProtocolMetadataState::Tcp(TcpMetadataState {
                available_receive_buffer: receive_buffer,
                available_send_buffer: send_buffer,
            }))
        }
        ProtocolKind::Udp if transport_kind == Some(ProtocolKind::Udp) => allocate_metadata(ProtocolMetadataState::Udp),
        ProtocolKind::WebSocket if has_websocket => create_connection_websocket_metadata(server_response),
        _ => {
            if server_response != 0 {
                counted::release(server_response);
            }
            0
        }
    }
}

extern "C" fn connection_set_queue(connection: Id, queue: usize) {
    if queue != 0 {
        counted::retain(queue);
    }
    let previous = match lookup_connection(connection) {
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

extern "C" fn connection_set_state_changed_handler(connection: Id, handler: usize) {
    set_handler(connection, handler, |core| &mut core.state_handler);
}

extern "C" fn connection_set_viability_changed_handler(connection: Id, handler: usize) {
    set_handler(connection, handler, |core| &mut core.viability_handler);
}

extern "C" fn connection_set_better_path_available_handler(connection: Id, handler: usize) {
    set_handler(connection, handler, |core| &mut core.better_path_handler);
}

extern "C" fn connection_set_path_changed_handler(connection: Id, handler: usize) {
    set_handler(connection, handler, |core| &mut core.path_handler);
}

extern "C" fn connection_start(connection: Id) {
    let Some(inner) = lookup_connection(connection) else {
        return;
    };
    counted::retain(connection);
    let should_start = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if core.started || core.cancelled {
            false
        } else {
            core.started = true;
            core.self_retain = connection;
            true
        }
    };
    if !should_start {
        counted::release(connection);
        return;
    }
    let worker_inner = inner.clone();
    if std::thread::Builder::new()
        .name("nw-connection".into())
        .spawn(move || run_connection_worker(worker_inner))
        .is_err()
    {
        finish_worker_failed(&inner, ERROR_DOMAIN_POSIX, DARWIN_EINVAL);
    }
}

extern "C" fn connection_restart(connection: Id) {
    if let Some(inner) = lookup_connection(connection) {
        {
            let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if core.state == CONNECTION_STATE_WAITING && !core.cancelled {
                core.restart_requested = true;
            }
        }
        inner.wake();
    }
}

/// What fits a usual 1500-byte network packet after the IPv6 and UDP headers.
extern "C" fn largest_datagram(_connection: Id) -> u32 {
    const PACKET: u32 = 1500;
    const HEADERS: u32 = 40 + 8;
    PACKET - HEADERS
}

extern "C" fn connection_cancel(connection: Id) {
    cancel_connection(connection, false);
}

extern "C" fn connection_force_cancel(connection: Id) {
    cancel_connection(connection, true);
}

extern "C" fn connection_cancel_current_endpoint(connection: Id) {
    if let Some(inner) = lookup_connection(connection) {
        {
            let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            core.cancel_current_attempt = true;
        }
        inner.wake();
    }
}

extern "C" fn connection_batch(connection: Id, batch_block: usize) {
    if batch_block == 0 {
        return;
    }
    let inner = lookup_connection(connection);
    if let Some(inner_ref) = &inner {
        inner_ref
            .core
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .batch_depth += 1;
    }
    unsafe { mach::call_block(batch_block) };
    if let Some(inner_ref) = &inner {
        let should_wake = {
            let mut core = inner_ref.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            core.batch_depth = core.batch_depth.saturating_sub(1);
            core.batch_depth == 0
        };
        if should_wake {
            inner_ref.wake();
        }
    }
}

extern "C" fn connection_send(connection: Id, content: Id, context: Id, is_complete: bool, completion: usize) {
    let completion_copy = if completion == 0 || is_idempotent_completion(completion) {
        0
    } else {
        copy_block(completion)
    };
    let Some(inner) = lookup_connection(connection) else {
        release_block(completion_copy);
        return;
    };
    let bytes = bytes_from_dispatch_data(content);
    let is_final_close = is_complete && context_is_final(context);
    let websocket = extract_context_websocket_metadata(context);
    let mut rejected_pong = None;
    let (rejected_queue, should_wake) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if core.cancelled || core.failing || core.state == CONNECTION_STATE_FAILED {
            rejected_pong = websocket.and_then(|metadata| metadata.pong_callback);
            (Some(core.queue), false)
        } else {
            core.pending_sends.push_back(PendingSend {
                bytes,
                offset: 0,
                is_complete,
                is_final_close,
                websocket,
                completion: completion_copy,
            });
            (None, core.batch_depth == 0)
        }
    };
    if let Some(queue) = rejected_queue {
        let error = create_posix_error(DARWIN_ECANCELED);
        deliver_send_completion(queue, completion_copy, error);
        if let Some(callback) = rejected_pong {
            callback.deliver(create_posix_error(DARWIN_ECANCELED));
        }
    } else if should_wake {
        inner.wake();
    }
}

extern "C" fn connection_receive(
    connection: Id,
    minimum_incomplete_length: u32,
    maximum_length: u32,
    completion: usize,
) {
    enqueue_receive(
        connection,
        minimum_incomplete_length as usize,
        maximum_length as usize,
        false,
        completion,
    );
}

extern "C" fn connection_receive_message(connection: Id, completion: usize) {
    enqueue_receive(connection, 1, STREAM_MESSAGE_CHUNK_BYTES, true, completion);
}
