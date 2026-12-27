//! Network framework QUIC protocol options and metadata (`nw_quic_*`).
//!
//! Used by `super::register` and `super::protocols`. Stores QUIC option and metadata fields so
//! `NWProtocolQUIC` configures cleanly; actual QUIC connections and listeners report `ENOTSUP`
//! because this host has no QUIC transport stack.
//!
//! Uses `super::{protocols, support}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `QuicOptionsState` and `QuicMetadataState`, `register`, lifecycle
//! helpers for `protocols`, and all `nw_quic_*` C entry points.

use std::ffi::CString;

use super::protocols::{
    allocate_metadata, allocate_options, allocate_sec_options, create_definition, metadata_kind, metadata_table,
    options_table, ProtocolKind, ProtocolMetadataState, ProtocolOptionsState,
};
use super::support::read_cstring;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

#[derive(Clone, Default)]
pub(super) struct QuicOptionsState {
    pub(super) sec_options: Id,
    pub(super) alpn: Vec<String>,
    pub(super) is_unidirectional: bool,
    pub(super) is_datagram: bool,
    pub(super) idle_timeout: u32,
    pub(super) max_udp_payload_size: u16,
    pub(super) initial_max_data: u64,
    pub(super) initial_max_stream_data_bidi_local: u64,
    pub(super) initial_max_stream_data_bidi_remote: u64,
    pub(super) initial_max_stream_data_uni: u64,
    pub(super) initial_max_streams_bidi: u64,
    pub(super) initial_max_streams_uni: u64,
    pub(super) max_datagram_frame_size: u16,
}

#[derive(Clone, Default)]
pub(super) struct QuicMetadataState {
    pub(super) sec_metadata: Id,
    pub(super) stream_id: u64,
    pub(super) remote_idle_timeout: u64,
    pub(super) application_error: u64,
    pub(super) application_error_reason: Option<CString>,
    pub(super) stream_application_error: u64,
    pub(super) local_max_streams_uni: u64,
    pub(super) remote_max_streams_uni: u64,
    pub(super) local_max_streams_bidi: u64,
    pub(super) remote_max_streams_bidi: u64,
    pub(super) usable_datagram_frame_size: u16,
    pub(super) keepalive_interval: u16,
}

/// Registers QUIC protocol definition, metadata predicate, and all `nw_quic_*` C functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("nw_protocol_copy_quic_definition", copy_quic_definition as usize),
        ("nw_protocol_metadata_is_quic", metadata_is_quic as usize),
        ("nw_quic_create_options", quic_create_options as usize),
        (
            "nw_quic_add_tls_application_protocol",
            quic_add_tls_application_protocol as usize,
        ),
        (
            "nw_quic_copy_sec_protocol_options",
            quic_copy_sec_protocol_options as usize,
        ),
        (
            "nw_quic_copy_sec_protocol_metadata",
            quic_copy_sec_protocol_metadata as usize,
        ),
        ("nw_quic_set_idle_timeout", quic_set_idle_timeout as usize),
        (
            "nw_quic_set_max_udp_payload_size",
            quic_set_max_udp_payload_size as usize,
        ),
        ("nw_quic_set_initial_max_data", quic_set_initial_max_data as usize),
        (
            "nw_quic_set_initial_max_stream_data_bidirectional_local",
            quic_set_initial_max_stream_data_bidi_local as usize,
        ),
        (
            "nw_quic_set_initial_max_stream_data_bidirectional_remote",
            quic_set_initial_max_stream_data_bidi_remote as usize,
        ),
        (
            "nw_quic_set_initial_max_stream_data_unidirectional",
            quic_set_initial_max_stream_data_uni as usize,
        ),
        (
            "nw_quic_set_initial_max_streams_bidirectional",
            quic_set_initial_max_streams_bidi as usize,
        ),
        (
            "nw_quic_set_initial_max_streams_unidirectional",
            quic_set_initial_max_streams_uni as usize,
        ),
        (
            "nw_quic_set_max_datagram_frame_size",
            quic_set_max_datagram_frame_size as usize,
        ),
        (
            "nw_quic_set_stream_is_unidirectional",
            quic_set_stream_is_unidirectional as usize,
        ),
        ("nw_quic_set_stream_is_datagram", quic_set_stream_is_datagram as usize),
        ("nw_quic_get_stream_id", quic_get_stream_id as usize),
        ("nw_quic_get_remote_idle_timeout", quic_get_remote_idle_timeout as usize),
        ("nw_quic_get_application_error", quic_get_application_error as usize),
        (
            "nw_quic_get_application_error_reason",
            quic_get_application_error_reason as usize,
        ),
        ("nw_quic_set_application_error", quic_set_application_error as usize),
        (
            "nw_quic_get_stream_application_error",
            quic_get_stream_application_error as usize,
        ),
        (
            "nw_quic_set_stream_application_error",
            quic_set_stream_application_error as usize,
        ),
        (
            "nw_quic_get_local_max_streams_unidirectional",
            quic_get_local_max_streams_uni as usize,
        ),
        (
            "nw_quic_set_local_max_streams_unidirectional",
            quic_set_local_max_streams_uni as usize,
        ),
        (
            "nw_quic_get_remote_max_streams_unidirectional",
            quic_get_remote_max_streams_uni as usize,
        ),
        (
            "nw_quic_get_local_max_streams_bidirectional",
            quic_get_local_max_streams_bidi as usize,
        ),
        (
            "nw_quic_set_local_max_streams_bidirectional",
            quic_set_local_max_streams_bidi as usize,
        ),
        (
            "nw_quic_get_remote_max_streams_bidirectional",
            quic_get_remote_max_streams_bidi as usize,
        ),
        (
            "nw_quic_get_stream_usable_datagram_frame_size",
            quic_get_stream_usable_datagram_frame_size as usize,
        ),
        ("nw_quic_get_keepalive_interval", quic_get_keepalive_interval as usize),
        ("nw_quic_set_keepalive_interval", quic_set_keepalive_interval as usize),
        (
            "sec_protocol_metadata_get_negotiated_protocol",
            sec_protocol_metadata_get_negotiated_protocol as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

/// Releases retained security options owned by a `QuicOptionsState`.
pub(super) fn clean_up_quic_options(state: QuicOptionsState) {
    if state.sec_options != 0 {
        counted::release(state.sec_options);
    }
}

/// Releases retained security metadata owned by a `QuicMetadataState`.
pub(super) fn clean_up_quic_metadata(state: QuicMetadataState) {
    if state.sec_metadata != 0 {
        counted::release(state.sec_metadata);
    }
}

/// Clones `QuicOptionsState`, retaining its security options object.
pub(super) fn clone_quic_options(state: &QuicOptionsState) -> QuicOptionsState {
    if state.sec_options != 0 {
        counted::retain(state.sec_options);
    }
    state.clone()
}

fn update_options(options: Id, update: impl FnOnce(&mut QuicOptionsState)) {
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolOptionsState::Quic(state)) = table.get_mut(&options) {
        update(state);
    }
}

fn read_metadata<T>(metadata: Id, default: T, read: impl FnOnce(&QuicMetadataState) -> T) -> T {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| match state {
            ProtocolMetadataState::Quic(quic) => Some(read(quic)),
            _ => None,
        })
        .unwrap_or(default)
}

fn update_metadata(metadata: Id, update: impl FnOnce(&mut QuicMetadataState)) {
    let mut table = metadata_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(ProtocolMetadataState::Quic(state)) = table.get_mut(&metadata) {
        update(state);
    }
}

extern "C" fn copy_quic_definition() -> Id {
    create_definition(ProtocolKind::Quic)
}

extern "C" fn metadata_is_quic(metadata: Id) -> bool {
    metadata_kind(metadata) == Some(ProtocolKind::Quic)
}

pub(super) extern "C" fn quic_create_options() -> Id {
    let sec_options = allocate_sec_options();
    allocate_options(ProtocolOptionsState::Quic(QuicOptionsState {
        sec_options,
        ..QuicOptionsState::default()
    }))
}

extern "C" fn quic_add_tls_application_protocol(options: Id, protocol: *const libc::c_char) {
    let Some(name) = read_cstring(protocol) else {
        return;
    };
    update_options(options, |state| {
        if !state.alpn.contains(&name) {
            state.alpn.push(name);
        }
    });
}

extern "C" fn quic_copy_sec_protocol_options(options: Id) -> Id {
    let sec_options = options_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&options)
        .and_then(|state| match state {
            ProtocolOptionsState::Quic(quic) => Some(quic.sec_options),
            _ => None,
        })
        .unwrap_or(0);
    if sec_options != 0 {
        counted::retain(sec_options);
    }
    sec_options
}

extern "C" fn quic_copy_sec_protocol_metadata(metadata: Id) -> Id {
    let sec_metadata = read_metadata(metadata, 0, |state| state.sec_metadata);
    if sec_metadata != 0 {
        counted::retain(sec_metadata);
    }
    sec_metadata
}

extern "C" fn quic_set_idle_timeout(options: Id, timeout: u32) {
    update_options(options, |state| state.idle_timeout = timeout);
}

extern "C" fn quic_set_max_udp_payload_size(options: Id, size: u16) {
    update_options(options, |state| state.max_udp_payload_size = size);
}

extern "C" fn quic_set_initial_max_data(options: Id, limit: u64) {
    update_options(options, |state| state.initial_max_data = limit);
}

extern "C" fn quic_set_initial_max_stream_data_bidi_local(options: Id, limit: u64) {
    update_options(options, |state| state.initial_max_stream_data_bidi_local = limit);
}

extern "C" fn quic_set_initial_max_stream_data_bidi_remote(options: Id, limit: u64) {
    update_options(options, |state| state.initial_max_stream_data_bidi_remote = limit);
}

extern "C" fn quic_set_initial_max_stream_data_uni(options: Id, limit: u64) {
    update_options(options, |state| state.initial_max_stream_data_uni = limit);
}

extern "C" fn quic_set_initial_max_streams_bidi(options: Id, limit: u64) {
    update_options(options, |state| state.initial_max_streams_bidi = limit);
}

extern "C" fn quic_set_initial_max_streams_uni(options: Id, limit: u64) {
    update_options(options, |state| state.initial_max_streams_uni = limit);
}

extern "C" fn quic_set_max_datagram_frame_size(options: Id, size: u16) {
    update_options(options, |state| state.max_datagram_frame_size = size);
}

extern "C" fn quic_set_stream_is_unidirectional(options: Id, unidirectional: bool) {
    update_options(options, |state| state.is_unidirectional = unidirectional);
}

extern "C" fn quic_set_stream_is_datagram(options: Id, is_datagram: bool) {
    update_options(options, |state| state.is_datagram = is_datagram);
}

extern "C" fn quic_get_stream_id(metadata: Id) -> u64 {
    read_metadata(metadata, 0, |state| state.stream_id)
}

extern "C" fn quic_get_remote_idle_timeout(metadata: Id) -> u64 {
    read_metadata(metadata, 0, |state| state.remote_idle_timeout)
}

extern "C" fn quic_get_application_error(metadata: Id) -> u64 {
    read_metadata(metadata, 0, |state| state.application_error)
}

extern "C" fn quic_get_application_error_reason(metadata: Id) -> *const libc::c_char {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| match state {
            ProtocolMetadataState::Quic(quic) => quic.application_error_reason.as_ref().map(|text| text.as_ptr()),
            _ => None,
        })
        .unwrap_or(std::ptr::null())
}

extern "C" fn quic_set_application_error(metadata: Id, error_code: u64, reason: *const libc::c_char) {
    let reason_text = read_cstring(reason).and_then(|text| CString::new(text).ok());
    update_metadata(metadata, |state| {
        state.application_error = error_code;
        state.application_error_reason = reason_text;
    });
}

extern "C" fn quic_get_stream_application_error(metadata: Id) -> u64 {
    read_metadata(metadata, 0, |state| state.stream_application_error)
}

extern "C" fn quic_set_stream_application_error(metadata: Id, error_code: u64) {
    update_metadata(metadata, |state| state.stream_application_error = error_code);
}

extern "C" fn quic_get_local_max_streams_uni(metadata: Id) -> u64 {
    read_metadata(metadata, 0, |state| state.local_max_streams_uni)
}

extern "C" fn quic_set_local_max_streams_uni(metadata: Id, limit: u64) {
    update_metadata(metadata, |state| state.local_max_streams_uni = limit);
}

extern "C" fn quic_get_remote_max_streams_uni(metadata: Id) -> u64 {
    read_metadata(metadata, 0, |state| state.remote_max_streams_uni)
}

extern "C" fn quic_get_local_max_streams_bidi(metadata: Id) -> u64 {
    read_metadata(metadata, 0, |state| state.local_max_streams_bidi)
}

extern "C" fn quic_set_local_max_streams_bidi(metadata: Id, limit: u64) {
    update_metadata(metadata, |state| state.local_max_streams_bidi = limit);
}

extern "C" fn quic_get_remote_max_streams_bidi(metadata: Id) -> u64 {
    read_metadata(metadata, 0, |state| state.remote_max_streams_bidi)
}

extern "C" fn quic_get_stream_usable_datagram_frame_size(metadata: Id) -> u16 {
    read_metadata(metadata, 0, |state| state.usable_datagram_frame_size)
}

extern "C" fn quic_get_keepalive_interval(metadata: Id) -> u16 {
    read_metadata(metadata, 0, |state| state.keepalive_interval)
}

extern "C" fn quic_set_keepalive_interval(metadata: Id, interval: u16) {
    update_metadata(metadata, |state| state.keepalive_interval = interval);
}

/// Security protocol metadata accessor referenced by `NWProtocolQUIC.Metadata.negotiatedALPN`.
extern "C" fn sec_protocol_metadata_get_negotiated_protocol(_metadata: Id) -> *const libc::c_char {
    let _ = allocate_metadata;
    std::ptr::null()
}
