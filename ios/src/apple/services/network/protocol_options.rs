//! Network framework IP, TCP, and UDP protocol options and metadata accessors.
//!
//! Used by `super::register` and `super::connections` to expose all `nw_ip_*`, `nw_tcp_*`, and
//! `nw_udp_*` option constructors, setters, and metadata accessors backed by `super::protocols`.
//!
//! Uses `super::protocols`, `crate::apple_objects::runtime::Id`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, IP option/metadata functions, TCP option/buffer functions,
//! and UDP option/metadata functions.

use std::collections::HashMap;
use std::os::unix::io::RawFd;
use std::sync::{Arc, MutexGuard};

use super::protocols::{
    allocate_metadata, allocate_options, allocate_sec_options, metadata_table, options_table, ProtocolKind,
    ProtocolMetadataState, ProtocolOptionsState, IP_VERSION_ANY,
};
use super::socket_helpers::query_tcp_buffers;
use super::websocket_frames::create_connection_websocket_metadata;
use crate::apple::core_data::security::protocol_options::{snapshot_sec_protocol_options, SecProtocolOptionsSnapshot};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

#[derive(Clone, Copy, Debug)]
pub(super) struct IpOptionsState {
    pub(super) version: u32,
    pub(super) hop_limit: u8,
    pub(super) use_minimum_mtu: bool,
    pub(super) disable_fragmentation: bool,
    pub(super) calculate_receive_time: bool,
}

impl Default for IpOptionsState {
    fn default() -> Self {
        Self {
            version: IP_VERSION_ANY,
            hop_limit: 0,
            use_minimum_mtu: false,
            disable_fragmentation: false,
            calculate_receive_time: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct TcpOptionsState {
    pub(super) no_delay: bool,
    pub(super) no_push: bool,
    pub(super) no_options: bool,
    pub(super) enable_keepalive: bool,
    pub(super) keepalive_count: u32,
    pub(super) keepalive_idle_time: u32,
    pub(super) keepalive_interval: u32,
    pub(super) maximum_segment_size: u32,
    pub(super) connection_timeout: u32,
    pub(super) persist_timeout: u32,
    pub(super) retransmit_connection_drop_time: u32,
    pub(super) retransmit_fin_drop: bool,
    pub(super) disable_ack_stretching: bool,
    pub(super) enable_fast_open: bool,
    pub(super) disable_ecn: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct UdpOptionsState {
    pub(super) prefer_no_checksum: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct IpMetadataState {
    pub(super) ecn_flag: u32,
    pub(super) service_class: u32,
    pub(super) receive_time: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct TcpMetadataState {
    pub(super) available_receive_buffer: u32,
    pub(super) available_send_buffer: u32,
}

/// Retained `(definition, options)` pair for one custom `nw_framer` layer in a stack snapshot.
pub(super) struct RetainedFramerOption {
    pub(super) definition: Id,
    pub(super) options: Id,
}

impl Drop for RetainedFramerOption {
    fn drop(&mut self) {
        if self.definition != 0 {
            counted::release(self.definition);
        }
        if self.options != 0 {
            counted::release(self.options);
        }
    }
}

/// Retains a custom framer's `(definition, options)` if `options_id` is a framer protocol option.
pub(super) fn retain_framer_option(options_id: Id) -> Option<Arc<RetainedFramerOption>> {
    let table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match table.get(&options_id) {
        Some(ProtocolOptionsState::Framer { definition }) if *definition != 0 => {
            let definition_id = *definition;
            drop(table);
            counted::retain(definition_id);
            counted::retain(options_id);
            Some(Arc::new(RetainedFramerOption {
                definition: definition_id,
                options: options_id,
            }))
        }
        _ => None,
    }
}

/// Registers all `nw_ip_*`, `nw_tcp_*`, and `nw_udp_*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("nw_ip_create_metadata", ip_create_metadata as usize);
    registry.function("nw_ip_metadata_get_ecn_flag", ip_metadata_get_ecn_flag as usize);
    registry.function("nw_ip_metadata_set_ecn_flag", ip_metadata_set_ecn_flag as usize);
    registry.function("nw_ip_metadata_get_receive_time", ip_metadata_get_receive_time as usize);
    registry.function(
        "nw_ip_metadata_get_service_class",
        ip_metadata_get_service_class as usize,
    );
    registry.function(
        "nw_ip_metadata_set_service_class",
        ip_metadata_set_service_class as usize,
    );
    registry.function("nw_ip_options_set_version", ip_options_set_version as usize);
    registry.function("nw_ip_options_set_hop_limit", ip_options_set_hop_limit as usize);
    registry.function(
        "nw_ip_options_set_use_minimum_mtu",
        ip_options_set_use_minimum_mtu as usize,
    );
    registry.function(
        "nw_ip_options_set_disable_fragmentation",
        ip_options_set_disable_fragmentation as usize,
    );
    registry.function(
        "nw_ip_options_set_calculate_receive_time",
        ip_options_set_calculate_receive_time as usize,
    );

    registry.function("nw_tcp_create_options", tcp_create_options as usize);
    registry.function(
        "nw_tcp_get_available_receive_buffer",
        tcp_get_available_receive_buffer as usize,
    );
    registry.function(
        "nw_tcp_get_available_send_buffer",
        tcp_get_available_send_buffer as usize,
    );
    registry.function("nw_tcp_options_set_no_delay", tcp_options_set_no_delay as usize);
    registry.function("nw_tcp_options_set_no_push", tcp_options_set_no_push as usize);
    registry.function("nw_tcp_options_set_no_options", tcp_options_set_no_options as usize);
    registry.function(
        "nw_tcp_options_set_enable_keepalive",
        tcp_options_set_enable_keepalive as usize,
    );
    registry.function(
        "nw_tcp_options_set_keepalive_count",
        tcp_options_set_keepalive_count as usize,
    );
    registry.function(
        "nw_tcp_options_set_keepalive_idle_time",
        tcp_options_set_keepalive_idle_time as usize,
    );
    registry.function(
        "nw_tcp_options_set_keepalive_interval",
        tcp_options_set_keepalive_interval as usize,
    );
    registry.function(
        "nw_tcp_options_set_maximum_segment_size",
        tcp_options_set_maximum_segment_size as usize,
    );
    registry.function(
        "nw_tcp_options_set_connection_timeout",
        tcp_options_set_connection_timeout as usize,
    );
    registry.function(
        "nw_tcp_options_set_persist_timeout",
        tcp_options_set_persist_timeout as usize,
    );
    registry.function(
        "nw_tcp_options_set_retransmit_connection_drop_time",
        tcp_options_set_retransmit_connection_drop_time as usize,
    );
    registry.function(
        "nw_tcp_options_set_retransmit_fin_drop",
        tcp_options_set_retransmit_fin_drop as usize,
    );
    registry.function(
        "nw_tcp_options_set_disable_ack_stretching",
        tcp_options_set_disable_ack_stretching as usize,
    );
    registry.function(
        "nw_tcp_options_set_enable_fast_open",
        tcp_options_set_enable_fast_open as usize,
    );
    registry.function("nw_tcp_options_set_disable_ecn", tcp_options_set_disable_ecn as usize);

    registry.function("nw_udp_create_options", udp_create_options as usize);
    registry.function("nw_udp_create_metadata", udp_create_metadata as usize);
    registry.function(
        "nw_udp_options_set_prefer_no_checksum",
        udp_options_set_prefer_no_checksum as usize,
    );
    registry.function("nw_tls_create_options", tls_create_options as usize);
    registry.function(
        "nw_tls_copy_sec_protocol_options",
        tls_copy_sec_protocol_options as usize,
    );
    registry.function(
        "nw_tls_copy_sec_protocol_metadata",
        tls_copy_sec_protocol_metadata as usize,
    );
}

extern "C" fn ip_create_metadata() -> Id {
    allocate_metadata(ProtocolMetadataState::Ip(IpMetadataState::default()))
}

extern "C" fn ip_metadata_get_ecn_flag(metadata: Id) -> u32 {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| match state {
            ProtocolMetadataState::Ip(ip_state) => Some(ip_state.ecn_flag),
            _ => None,
        })
        .unwrap_or(0)
}

extern "C" fn ip_metadata_set_ecn_flag(metadata: Id, ecn_flag: u32) {
    let mut table = metadata_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolMetadataState::Ip(ip_state)) = table.get_mut(&metadata) {
        ip_state.ecn_flag = ecn_flag;
    }
}

extern "C" fn ip_metadata_get_receive_time(metadata: Id) -> u64 {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| match state {
            ProtocolMetadataState::Ip(ip_state) => Some(ip_state.receive_time),
            _ => None,
        })
        .unwrap_or(0)
}

extern "C" fn ip_metadata_get_service_class(metadata: Id) -> u32 {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| match state {
            ProtocolMetadataState::Ip(ip_state) => Some(ip_state.service_class),
            _ => None,
        })
        .unwrap_or(0)
}

extern "C" fn ip_metadata_set_service_class(metadata: Id, service_class: u32) {
    let mut table = metadata_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolMetadataState::Ip(ip_state)) = table.get_mut(&metadata) {
        ip_state.service_class = service_class;
    }
}

extern "C" fn ip_options_set_version(options: Id, version: u32) {
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolOptionsState::Ip(ip_state)) = table.get_mut(&options) {
        ip_state.version = version;
    }
}

extern "C" fn ip_options_set_hop_limit(options: Id, hop_limit: u8) {
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolOptionsState::Ip(ip_state)) = table.get_mut(&options) {
        ip_state.hop_limit = hop_limit;
    }
}

extern "C" fn ip_options_set_use_minimum_mtu(options: Id, use_minimum_mtu: bool) {
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolOptionsState::Ip(ip_state)) = table.get_mut(&options) {
        ip_state.use_minimum_mtu = use_minimum_mtu;
    }
}

extern "C" fn ip_options_set_disable_fragmentation(options: Id, disable_fragmentation: bool) {
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolOptionsState::Ip(ip_state)) = table.get_mut(&options) {
        ip_state.disable_fragmentation = disable_fragmentation;
    }
}

extern "C" fn ip_options_set_calculate_receive_time(options: Id, calculate_receive_time: bool) {
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolOptionsState::Ip(ip_state)) = table.get_mut(&options) {
        ip_state.calculate_receive_time = calculate_receive_time;
    }
}

pub(super) extern "C" fn tcp_create_options() -> Id {
    allocate_options(ProtocolOptionsState::Tcp(TcpOptionsState::default()))
}

extern "C" fn tcp_get_available_receive_buffer(metadata: Id) -> u32 {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| match state {
            ProtocolMetadataState::Tcp(tcp_state) => Some(tcp_state.available_receive_buffer),
            _ => None,
        })
        .unwrap_or(0)
}

extern "C" fn tcp_get_available_send_buffer(metadata: Id) -> u32 {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| match state {
            ProtocolMetadataState::Tcp(tcp_state) => Some(tcp_state.available_send_buffer),
            _ => None,
        })
        .unwrap_or(0)
}

extern "C" fn tcp_options_set_no_delay(options: Id, no_delay: bool) {
    update_tcp_options(options, |state| state.no_delay = no_delay);
}

extern "C" fn tcp_options_set_no_push(options: Id, no_push: bool) {
    update_tcp_options(options, |state| state.no_push = no_push);
}

extern "C" fn tcp_options_set_no_options(options: Id, no_options: bool) {
    update_tcp_options(options, |state| state.no_options = no_options);
}

extern "C" fn tcp_options_set_enable_keepalive(options: Id, enable_keepalive: bool) {
    update_tcp_options(options, |state| state.enable_keepalive = enable_keepalive);
}

extern "C" fn tcp_options_set_keepalive_count(options: Id, keepalive_count: u32) {
    update_tcp_options(options, |state| state.keepalive_count = keepalive_count);
}

extern "C" fn tcp_options_set_keepalive_idle_time(options: Id, keepalive_idle_time: u32) {
    update_tcp_options(options, |state| state.keepalive_idle_time = keepalive_idle_time);
}

extern "C" fn tcp_options_set_keepalive_interval(options: Id, keepalive_interval: u32) {
    update_tcp_options(options, |state| state.keepalive_interval = keepalive_interval);
}

extern "C" fn tcp_options_set_maximum_segment_size(options: Id, maximum_segment_size: u32) {
    update_tcp_options(options, |state| state.maximum_segment_size = maximum_segment_size);
}

extern "C" fn tcp_options_set_connection_timeout(options: Id, connection_timeout: u32) {
    update_tcp_options(options, |state| state.connection_timeout = connection_timeout);
}

extern "C" fn tcp_options_set_persist_timeout(options: Id, persist_timeout: u32) {
    update_tcp_options(options, |state| state.persist_timeout = persist_timeout);
}

extern "C" fn tcp_options_set_retransmit_connection_drop_time(options: Id, retransmit_connection_drop_time: u32) {
    update_tcp_options(options, |state| {
        state.retransmit_connection_drop_time = retransmit_connection_drop_time;
    });
}

extern "C" fn tcp_options_set_retransmit_fin_drop(options: Id, retransmit_fin_drop: bool) {
    update_tcp_options(options, |state| state.retransmit_fin_drop = retransmit_fin_drop);
}

extern "C" fn tcp_options_set_disable_ack_stretching(options: Id, disable_ack_stretching: bool) {
    update_tcp_options(options, |state| {
        state.disable_ack_stretching = disable_ack_stretching;
    });
}

extern "C" fn tcp_options_set_enable_fast_open(options: Id, enable_fast_open: bool) {
    update_tcp_options(options, |state| state.enable_fast_open = enable_fast_open);
}

extern "C" fn tcp_options_set_disable_ecn(options: Id, disable_ecn: bool) {
    update_tcp_options(options, |state| state.disable_ecn = disable_ecn);
}

pub(super) extern "C" fn udp_create_options() -> Id {
    allocate_options(ProtocolOptionsState::Udp(UdpOptionsState::default()))
}

extern "C" fn udp_create_metadata() -> Id {
    allocate_metadata(ProtocolMetadataState::Udp)
}

extern "C" fn udp_options_set_prefer_no_checksum(options: Id, prefer_no_checksum: bool) {
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolOptionsState::Udp(udp_state)) = table.get_mut(&options) {
        udp_state.prefer_no_checksum = prefer_no_checksum;
    }
}

fn update_tcp_options(options: Id, update: impl FnOnce(&mut TcpOptionsState)) {
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolOptionsState::Tcp(tcp_state)) = table.get_mut(&options) {
        update(tcp_state);
    }
}

pub(super) extern "C" fn tls_create_options() -> Id {
    let sec_options = allocate_sec_options();
    allocate_options(ProtocolOptionsState::Tls { sec_options })
}

extern "C" fn tls_copy_sec_protocol_options(options: Id) -> Id {
    let sec_options = options_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&options)
        .and_then(|state| match state {
            ProtocolOptionsState::Tls { sec_options } => Some(*sec_options),
            _ => None,
        })
        .unwrap_or(0);
    if sec_options != 0 {
        counted::retain(sec_options);
    }
    sec_options
}

extern "C" fn tls_copy_sec_protocol_metadata(metadata: Id) -> Id {
    let sec_metadata = metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| match state {
            ProtocolMetadataState::Tls(sec_metadata) => Some(*sec_metadata),
            _ => None,
        })
        .unwrap_or(0);
    if sec_metadata != 0 {
        counted::retain(sec_metadata);
    }
    sec_metadata
}

/// Captures a `SecProtocolOptionsSnapshot` outside `options_table()` lock.
pub(super) fn snapshot_tls_options(
    tls_sec_options_id: Id,
    has_tls: bool,
    options_guard: MutexGuard<'_, HashMap<Id, ProtocolOptionsState>>,
) -> Option<SecProtocolOptionsSnapshot> {
    if tls_sec_options_id != 0 {
        counted::retain(tls_sec_options_id);
    }
    drop(options_guard);
    if tls_sec_options_id != 0 {
        let captured = snapshot_sec_protocol_options(tls_sec_options_id);
        counted::release(tls_sec_options_id);
        Some(captured)
    } else if has_tls {
        Some(SecProtocolOptionsSnapshot::default())
    } else {
        None
    }
}

/// Builds a connection-level `nw_protocol_metadata_t` for `wanted_kind`.
pub(super) fn build_connection_metadata(
    wanted_kind: ProtocolKind,
    descriptor: RawFd,
    transport_kind: Option<ProtocolKind>,
    service_class: u32,
    has_websocket: bool,
    server_response: Id,
    tls_metadata: Id,
) -> Id {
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
        ProtocolKind::Tls if tls_metadata != 0 => allocate_metadata(ProtocolMetadataState::Tls(tls_metadata)),
        ProtocolKind::WebSocket if has_websocket => create_connection_websocket_metadata(server_response),
        _ => {
            if server_response != 0 {
                counted::release(server_response);
            }
            if tls_metadata != 0 {
                counted::release(tls_metadata);
            }
            0
        }
    }
}
