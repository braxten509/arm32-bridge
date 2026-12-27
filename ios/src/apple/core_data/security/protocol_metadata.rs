//! Security `sec_protocol_metadata_t` negotiated TLS metadata object and C entry points.
//!
//! Used by `super::register` and `crate::apple::services::network` (`nw_tls_*`,
//! `connection_worker`, `tls_transport`) to expose negotiated protocol version, cipher suite, ALPN,
//! SNI server name, peer public key, and peer certificate chain to iPhone apps.
//!
//! Uses `crate::apple::core_data::data`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach::BlockHeader`,
//! `crate::apple_system::secure_channel::ChannelMetadata`, `crate::loader::symbols`, and
//! `super::{certificate, protocol_options, protocol_types, trust}`.
//!
//! Main parts, in order: `MetadataState` and table, `register`, Rust constructor
//! (`create_sec_protocol_metadata`), and all `sec_protocol_metadata_*` C entry points.

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::{Arc, Mutex, OnceLock};

use crate::apple::core_data::data;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::apple_system::secure_channel::ChannelMetadata;
use crate::loader::symbols::Registry;

use super::certificate::Certificate;
use super::protocol_options::wire_to_legacy_ssl_protocol;
use super::protocol_types::{define_sec_class, wrap_sec_certificate};
use super::trust::make_certificate_object;

struct MetadataState {
    protocol_version: u16,
    cipher_suite: u16,
    negotiated_alpn: Option<CString>,
    server_name: Option<CString>,
    peer_certificates_der: Vec<Vec<u8>>,
    early_data_accepted: bool,
    session_resumed: bool,
}

static SEC_METADATA_CLASS: OnceLock<Class> = OnceLock::new();

fn metadata_table() -> &'static Mutex<HashMap<Id, MetadataState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, MetadataState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `OS_sec_protocol_metadata` and every `sec_protocol_metadata_*` C entry point.
pub(super) fn register(registry: &mut Registry) {
    let class = define_sec_class("OS_sec_protocol_metadata");
    let _ = SEC_METADATA_CLASS.set(class);

    for (name, function) in [
        (
            "sec_protocol_metadata_get_negotiated_protocol",
            get_negotiated_protocol as usize,
        ),
        (
            "sec_protocol_metadata_copy_peer_public_key",
            copy_peer_public_key as usize,
        ),
        (
            "sec_protocol_metadata_get_negotiated_tls_protocol_version",
            get_negotiated_tls_protocol_version as usize,
        ),
        (
            "sec_protocol_metadata_get_negotiated_protocol_version",
            get_negotiated_legacy_protocol_version as usize,
        ),
        (
            "sec_protocol_metadata_get_negotiated_tls_ciphersuite",
            get_negotiated_tls_ciphersuite as usize,
        ),
        (
            "sec_protocol_metadata_get_negotiated_ciphersuite",
            get_negotiated_tls_ciphersuite as usize,
        ),
        (
            "sec_protocol_metadata_get_early_data_accepted",
            get_early_data_accepted as usize,
        ),
        ("sec_protocol_metadata_get_server_name", get_server_name as usize),
        (
            "sec_protocol_metadata_access_peer_certificate_chain",
            access_peer_certificate_chain as usize,
        ),
        (
            "sec_protocol_metadata_access_distinguished_names",
            access_distinguished_names as usize,
        ),
        (
            "sec_protocol_metadata_access_pre_shared_keys",
            access_pre_shared_keys as usize,
        ),
        (
            "sec_protocol_metadata_access_ocsp_response",
            access_ocsp_response as usize,
        ),
        (
            "sec_protocol_metadata_access_signed_certificate_timestamps",
            access_signed_certificate_timestamps as usize,
        ),
        ("sec_protocol_metadata_peers_are_equal", peers_are_equal as usize),
        (
            "sec_protocol_metadata_challenge_parameters_are_equal",
            challenge_parameters_are_equal as usize,
        ),
        ("sec_protocol_metadata_create_secret", create_secret as usize),
        (
            "sec_protocol_metadata_create_secret_with_context",
            create_secret_with_context as usize,
        ),
        ("sec_protocol_metadata_get_ticket_offered", get_ticket_offered as usize),
        (
            "sec_protocol_metadata_get_ticket_received",
            get_ticket_received as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

/// Allocates a `+1` retained `sec_protocol_metadata_t` from negotiated `ChannelMetadata`.
pub fn create_sec_protocol_metadata(metadata: ChannelMetadata) -> Id {
    let Some(&class) = SEC_METADATA_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    let negotiated_alpn = metadata
        .negotiated_alpn
        .and_then(|protocol| CString::new(protocol).ok());
    let server_name = metadata.server_name.and_then(|name| CString::new(name).ok());
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            MetadataState {
                protocol_version: metadata.protocol_version,
                cipher_suite: metadata.cipher_suite,
                negotiated_alpn,
                server_name,
                peer_certificates_der: metadata.peer_certificates_der,
                early_data_accepted: metadata.early_data_accepted,
                session_resumed: metadata.session_resumed,
            },
        );
    counted::track(object_id, clean_up_metadata);
    object_id
}

fn clean_up_metadata(object_id: Id) {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

extern "C" fn get_negotiated_protocol(metadata: Id) -> *const libc::c_char {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| state.negotiated_alpn.as_ref().map(|text| text.as_ptr()))
        .unwrap_or(std::ptr::null())
}

extern "C" fn copy_peer_public_key(metadata: Id) -> Id {
    let leaf_der = metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| state.peer_certificates_der.first().cloned());
    let Some(der) = leaf_der else {
        return 0;
    };
    let Some(parsed) = Certificate::from_der(&der) else {
        return 0;
    };
    data::make(&parsed.spki_raw)
}

extern "C" fn get_negotiated_tls_protocol_version(metadata: Id) -> u16 {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .map_or(0, |state| state.protocol_version)
}

extern "C" fn get_negotiated_legacy_protocol_version(metadata: Id) -> i32 {
    wire_to_legacy_ssl_protocol(get_negotiated_tls_protocol_version(metadata))
}

extern "C" fn get_negotiated_tls_ciphersuite(metadata: Id) -> u16 {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .map_or(0, |state| state.cipher_suite)
}

extern "C" fn get_early_data_accepted(metadata: Id) -> bool {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .is_some_and(|state| state.early_data_accepted)
}

extern "C" fn get_server_name(metadata: Id) -> *const libc::c_char {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .and_then(|state| state.server_name.as_ref().map(|text| text.as_ptr()))
        .unwrap_or(std::ptr::null())
}

extern "C" fn access_peer_certificate_chain(metadata: Id, handler: usize) -> bool {
    if metadata == 0 || handler == 0 {
        return false;
    }
    let chain = {
        let table = metadata_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&metadata) else {
            return false;
        };
        if state.peer_certificates_der.is_empty() {
            return false;
        }
        state.peer_certificates_der.clone()
    };
    let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
    let mut visited = false;
    for der in chain {
        let Some(parsed) = Certificate::from_der(&der) else {
            continue;
        };
        let Some(certificate_ref) = make_certificate_object(Arc::new(parsed)) else {
            continue;
        };
        let wrapped = wrap_sec_certificate(certificate_ref);
        counted::release(certificate_ref);
        if wrapped != 0 {
            invoke(handler, wrapped);
            counted::release(wrapped);
            visited = true;
        }
    }
    visited
}

extern "C" fn access_distinguished_names(_metadata: Id, _handler: usize) -> bool {
    false
}

extern "C" fn access_pre_shared_keys(_metadata: Id, _handler: usize) -> bool {
    false
}

extern "C" fn access_ocsp_response(_metadata: Id, _handler: usize) -> bool {
    false
}

extern "C" fn access_signed_certificate_timestamps(_metadata: Id, _handler: usize) -> bool {
    false
}

extern "C" fn peers_are_equal(first: Id, second: Id) -> bool {
    if first == second {
        return first != 0;
    }
    if first == 0 || second == 0 {
        return false;
    }
    let table = metadata_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (Some(left), Some(right)) = (table.get(&first), table.get(&second)) else {
        return false;
    };
    left.server_name == right.server_name && left.peer_certificates_der == right.peer_certificates_der
}

extern "C" fn challenge_parameters_are_equal(first: Id, second: Id) -> bool {
    peers_are_equal(first, second)
}

extern "C" fn create_secret(
    _metadata: Id,
    _label_length: usize,
    _label: *const libc::c_char,
    _exporter_length: usize,
) -> Id {
    0
}

extern "C" fn create_secret_with_context(
    _metadata: Id,
    _label_length: usize,
    _label: *const libc::c_char,
    _context_length: usize,
    _context: *const u8,
    _exporter_length: usize,
) -> Id {
    0
}

extern "C" fn get_ticket_offered(metadata: Id) -> bool {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .is_some_and(|state| state.session_resumed)
}

extern "C" fn get_ticket_received(metadata: Id) -> bool {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .is_some_and(|state| state.session_resumed)
}
