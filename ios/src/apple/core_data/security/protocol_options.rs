//! Security `sec_protocol_options_t` TLS configuration object and C entry points.
//!
//! Used by `super::register` and `crate::apple::services::network` (`nw_tls_*`, `nw_quic_*`,
//! `connection_worker`, `listener_worker`) to configure TLS protocol bounds, cipher suites, ALPN,
//! SNI server names, local identities, peer authentication flags, and verification/challenge blocks.
//!
//! Uses `crate::apple::core_data::data`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`,
//! `crate::apple_system::secure_channel`, `crate::loader::symbols`, and `super::protocol_types`.
//!
//! Main parts, in order: default version constants, `QueuedBlock`/`SecProtocolOptionsSnapshot`/
//! `SecProtocolOptionsState`, `register`, Rust allocation/snapshot helpers, and all
//! `sec_protocol_options_*` C entry points.

use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::{Arc, Mutex, OnceLock};

use crate::apple::core_data::data;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::{self, BlockHeader};
use crate::apple_system::secure_channel::{
    cipher_suites, LocalIdentity, TLS_VERSION_1_0, TLS_VERSION_1_1, TLS_VERSION_1_2, TLS_VERSION_1_3,
};
use crate::loader::symbols::Registry;

use super::protocol_types::{define_sec_class, local_identity_from_sec_wrapper, sec_identities_equal};

const DTLS_VERSION_1_2: u16 = 0xFEFD;

/// Owned `(block, dispatch_queue)` pair shared safely across snapshots and worker threads.
pub struct QueuedBlock {
    pub block: usize,
    pub queue: usize,
}

impl Drop for QueuedBlock {
    fn drop(&mut self) {
        if self.block != 0 {
            mach::block_release(self.block as *mut BlockHeader);
        }
        if self.queue != 0 {
            counted::release(self.queue);
        }
    }
}

/// Immutable snapshot of a `sec_protocol_options_t` captured when a connection or listener starts.
#[derive(Clone)]
pub struct SecProtocolOptionsSnapshot {
    pub min_tls_version: Option<u16>,
    pub max_tls_version: Option<u16>,
    pub ciphersuites: Vec<u16>,
    pub application_protocols: Vec<String>,
    pub server_name: Option<String>,
    pub local_identity: Option<LocalIdentity>,
    pub peer_authentication_required: Option<bool>,
    pub peer_authentication_optional: bool,
    pub tickets_enabled: bool,
    pub resumption_enabled: bool,
    pub false_start_enabled: bool,
    pub ocsp_enabled: bool,
    pub sct_enabled: bool,
    pub renegotiation_enabled: bool,
    pub is_fallback_attempt: bool,
    pub eddsa_enabled: bool,
    pub verify_block: Option<Arc<QueuedBlock>>,
    pub challenge_block: Option<Arc<QueuedBlock>>,
    pub key_update_block: Option<Arc<QueuedBlock>>,
    pub psk_selection_block: Option<Arc<QueuedBlock>>,
}

impl Default for SecProtocolOptionsSnapshot {
    fn default() -> Self {
        Self {
            min_tls_version: Some(TLS_VERSION_1_2),
            max_tls_version: Some(TLS_VERSION_1_3),
            ciphersuites: Vec::new(),
            application_protocols: Vec::new(),
            server_name: None,
            local_identity: None,
            peer_authentication_required: None,
            peer_authentication_optional: false,
            tickets_enabled: true,
            resumption_enabled: true,
            false_start_enabled: false,
            ocsp_enabled: false,
            sct_enabled: false,
            renegotiation_enabled: false,
            is_fallback_attempt: false,
            eddsa_enabled: false,
            verify_block: None,
            challenge_block: None,
            key_update_block: None,
            psk_selection_block: None,
        }
    }
}

struct SecProtocolOptionsState {
    min_tls_version: Option<u16>,
    max_tls_version: Option<u16>,
    ciphersuites: Vec<u16>,
    application_protocols: Vec<String>,
    server_name: Option<String>,
    local_identity: Id,
    dh_parameters: Vec<u8>,
    pre_shared_keys: Vec<(Vec<u8>, Vec<u8>)>,
    psk_identity_hint: Vec<u8>,
    peer_authentication_required: Option<bool>,
    peer_authentication_optional: bool,
    tickets_enabled: bool,
    resumption_enabled: bool,
    false_start_enabled: bool,
    ocsp_enabled: bool,
    sct_enabled: bool,
    renegotiation_enabled: bool,
    is_fallback_attempt: bool,
    eddsa_enabled: bool,
    verify_block: Option<Arc<QueuedBlock>>,
    challenge_block: Option<Arc<QueuedBlock>>,
    key_update_block: Option<Arc<QueuedBlock>>,
    psk_selection_block: Option<Arc<QueuedBlock>>,
}

impl Default for SecProtocolOptionsState {
    fn default() -> Self {
        Self {
            min_tls_version: Some(TLS_VERSION_1_2),
            max_tls_version: Some(TLS_VERSION_1_3),
            ciphersuites: Vec::new(),
            application_protocols: Vec::new(),
            server_name: None,
            local_identity: 0,
            dh_parameters: Vec::new(),
            pre_shared_keys: Vec::new(),
            psk_identity_hint: Vec::new(),
            peer_authentication_required: None,
            peer_authentication_optional: false,
            tickets_enabled: true,
            resumption_enabled: true,
            false_start_enabled: false,
            ocsp_enabled: false,
            sct_enabled: false,
            renegotiation_enabled: false,
            is_fallback_attempt: false,
            eddsa_enabled: false,
            verify_block: None,
            challenge_block: None,
            key_update_block: None,
            psk_selection_block: None,
        }
    }
}

static SEC_OPTIONS_CLASS: OnceLock<Class> = OnceLock::new();

fn options_table() -> &'static Mutex<HashMap<Id, SecProtocolOptionsState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, SecProtocolOptionsState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `OS_sec_protocol_options` and every `sec_protocol_options_*` C entry point.
pub(super) fn register(registry: &mut Registry) {
    let class = define_sec_class("OS_sec_protocol_options");
    let _ = SEC_OPTIONS_CLASS.set(class);

    for (name, function) in [
        ("sec_protocol_options_set_local_identity", set_local_identity as usize),
        (
            "sec_protocol_options_append_tls_ciphersuite",
            append_tls_ciphersuite as usize,
        ),
        (
            "sec_protocol_options_add_tls_ciphersuite",
            append_tls_ciphersuite as usize,
        ),
        (
            "sec_protocol_options_append_tls_ciphersuite_group",
            append_tls_ciphersuite_group as usize,
        ),
        (
            "sec_protocol_options_add_tls_ciphersuite_group",
            append_tls_ciphersuite_group as usize,
        ),
        (
            "sec_protocol_options_set_min_tls_protocol_version",
            set_min_tls_protocol_version as usize,
        ),
        (
            "sec_protocol_options_set_max_tls_protocol_version",
            set_max_tls_protocol_version as usize,
        ),
        (
            "sec_protocol_options_set_tls_min_version",
            set_legacy_tls_min_version as usize,
        ),
        (
            "sec_protocol_options_set_tls_max_version",
            set_legacy_tls_max_version as usize,
        ),
        (
            "sec_protocol_options_get_default_min_tls_protocol_version",
            get_default_min_tls_protocol_version as usize,
        ),
        (
            "sec_protocol_options_get_default_max_tls_protocol_version",
            get_default_max_tls_protocol_version as usize,
        ),
        (
            "sec_protocol_options_get_default_min_dtls_protocol_version",
            get_default_min_dtls_protocol_version as usize,
        ),
        (
            "sec_protocol_options_get_default_max_dtls_protocol_version",
            get_default_max_dtls_protocol_version as usize,
        ),
        (
            "sec_protocol_options_add_tls_application_protocol",
            add_tls_application_protocol as usize,
        ),
        ("sec_protocol_options_set_tls_server_name", set_tls_server_name as usize),
        (
            "sec_protocol_options_set_tls_diffie_hellman_parameters",
            set_tls_diffie_hellman_parameters as usize,
        ),
        ("sec_protocol_options_add_pre_shared_key", add_pre_shared_key as usize),
        (
            "sec_protocol_options_set_tls_pre_shared_key_identity_hint",
            set_tls_pre_shared_key_identity_hint as usize,
        ),
        (
            "sec_protocol_options_set_tls_tickets_enabled",
            set_tls_tickets_enabled as usize,
        ),
        (
            "sec_protocol_options_set_tls_is_fallback_attempt",
            set_tls_is_fallback_attempt as usize,
        ),
        (
            "sec_protocol_options_set_tls_resumption_enabled",
            set_tls_resumption_enabled as usize,
        ),
        (
            "sec_protocol_options_set_tls_false_start_enabled",
            set_tls_false_start_enabled as usize,
        ),
        (
            "sec_protocol_options_set_tls_ocsp_enabled",
            set_tls_ocsp_enabled as usize,
        ),
        ("sec_protocol_options_set_tls_sct_enabled", set_tls_sct_enabled as usize),
        (
            "sec_protocol_options_set_tls_renegotiation_enabled",
            set_tls_renegotiation_enabled as usize,
        ),
        (
            "sec_protocol_options_set_peer_authentication_required",
            set_peer_authentication_required as usize,
        ),
        (
            "sec_protocol_options_set_peer_authentication_optional",
            set_peer_authentication_optional as usize,
        ),
        ("sec_protocol_options_set_eddsa_enabled", set_eddsa_enabled as usize),
        (
            "sec_protocol_options_set_key_update_block",
            set_key_update_block as usize,
        ),
        ("sec_protocol_options_set_challenge_block", set_challenge_block as usize),
        ("sec_protocol_options_set_verify_block", set_verify_block as usize),
        (
            "sec_protocol_options_set_pre_shared_key_selection_block",
            set_pre_shared_key_selection_block as usize,
        ),
        ("sec_protocol_options_are_equal", options_are_equal as usize),
        (
            "sec_protocol_options_access_pre_shared_keys",
            access_pre_shared_keys as usize,
        ),
        ("sec_protocol_options_access_handle", access_handle as usize),
    ] {
        registry.function(name, function);
    }
}

/// Allocates a fresh `+1` retained `sec_protocol_options_t` instance.
pub fn allocate_sec_protocol_options() -> Id {
    let Some(&class) = SEC_OPTIONS_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    options_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, SecProtocolOptionsState::default());
    counted::track(object_id, clean_up_options);
    object_id
}

/// Captures an owned snapshot of `sec_options` for connection or listener setup.
pub fn snapshot_sec_protocol_options(sec_options: Id) -> SecProtocolOptionsSnapshot {
    let extracted = {
        let table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&sec_options) else {
            return SecProtocolOptionsSnapshot::default();
        };
        let retained_identity = if state.local_identity != 0 {
            counted::retain(state.local_identity)
        } else {
            0
        };
        (
            retained_identity,
            SecProtocolOptionsSnapshot {
                min_tls_version: state.min_tls_version,
                max_tls_version: state.max_tls_version,
                ciphersuites: state.ciphersuites.clone(),
                application_protocols: state.application_protocols.clone(),
                server_name: state.server_name.clone(),
                local_identity: None,
                peer_authentication_required: state.peer_authentication_required,
                peer_authentication_optional: state.peer_authentication_optional,
                tickets_enabled: state.tickets_enabled,
                resumption_enabled: state.resumption_enabled,
                false_start_enabled: state.false_start_enabled,
                ocsp_enabled: state.ocsp_enabled,
                sct_enabled: state.sct_enabled,
                renegotiation_enabled: state.renegotiation_enabled,
                is_fallback_attempt: state.is_fallback_attempt,
                eddsa_enabled: state.eddsa_enabled,
                verify_block: state.verify_block.clone(),
                challenge_block: state.challenge_block.clone(),
                key_update_block: state.key_update_block.clone(),
                psk_selection_block: state.psk_selection_block.clone(),
            },
        )
    };
    let (identity_id, mut snapshot) = extracted;
    if identity_id != 0 {
        snapshot.local_identity = local_identity_from_sec_wrapper(identity_id);
        counted::release(identity_id);
    }
    snapshot
}

/// Converts a legacy `SSLProtocol` enum value (or raw TLS version) into a wire TLS version.
pub fn legacy_ssl_protocol_to_wire(version: i32) -> Option<u16> {
    match version {
        4 | 0x0301 => Some(TLS_VERSION_1_0),
        7 | 0x0302 => Some(TLS_VERSION_1_1),
        8 | 0x0303 => Some(TLS_VERSION_1_2),
        10 | 0x0304 => Some(TLS_VERSION_1_3),
        _ => None,
    }
}

/// Converts a wire TLS version (`0x0301..=0x0304`) into Apple's legacy `SSLProtocol` enum value.
pub fn wire_to_legacy_ssl_protocol(wire: u16) -> i32 {
    match wire {
        TLS_VERSION_1_0 => 4,
        TLS_VERSION_1_1 => 7,
        TLS_VERSION_1_2 => 8,
        TLS_VERSION_1_3 => 10,
        _ => 0,
    }
}

fn clean_up_options(object_id: Id) {
    let removed = options_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.local_identity != 0 {
            counted::release(state.local_identity);
        }
        drop(state);
    }
    runtime::object_finished(object_id);
}

fn update(options: Id, change: impl FnOnce(&mut SecProtocolOptionsState)) {
    let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = table.get_mut(&options) {
        change(state);
    }
}

fn make_queued_block(block: usize, queue: usize) -> Option<Arc<QueuedBlock>> {
    if block == 0 {
        return None;
    }
    let copied = mach::block_copy(block as *mut BlockHeader) as usize;
    if queue != 0 {
        counted::retain(queue);
    }
    Some(Arc::new(QueuedBlock { block: copied, queue }))
}

extern "C" fn set_local_identity(options: Id, identity: Id) {
    if identity != 0 {
        counted::retain(identity);
    }
    let previous = {
        let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&options) {
            Some(state) => std::mem::replace(&mut state.local_identity, identity),
            None => identity,
        }
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn append_tls_ciphersuite(options: Id, ciphersuite: u16) {
    update(options, |state| {
        if !state.ciphersuites.contains(&ciphersuite) {
            state.ciphersuites.push(ciphersuite);
        }
    });
}

extern "C" fn append_tls_ciphersuite_group(options: Id, group: u16) {
    let codes = cipher_suites::codes_for_group(group);
    update(options, |state| {
        for code in codes {
            if !state.ciphersuites.contains(&code) {
                state.ciphersuites.push(code);
            }
        }
    });
}

extern "C" fn set_min_tls_protocol_version(options: Id, version: u16) {
    let wire = legacy_ssl_protocol_to_wire(i32::from(version)).unwrap_or(version);
    update(options, |state| state.min_tls_version = Some(wire));
}

extern "C" fn set_max_tls_protocol_version(options: Id, version: u16) {
    let wire = legacy_ssl_protocol_to_wire(i32::from(version)).unwrap_or(version);
    update(options, |state| state.max_tls_version = Some(wire));
}

extern "C" fn set_legacy_tls_min_version(options: Id, version: i32) {
    let wire = legacy_ssl_protocol_to_wire(version).unwrap_or(0xFFFF);
    update(options, |state| state.min_tls_version = Some(wire));
}

extern "C" fn set_legacy_tls_max_version(options: Id, version: i32) {
    let wire = legacy_ssl_protocol_to_wire(version).unwrap_or(0xFFFF);
    update(options, |state| state.max_tls_version = Some(wire));
}

extern "C" fn get_default_min_tls_protocol_version() -> u16 {
    TLS_VERSION_1_2
}

extern "C" fn get_default_max_tls_protocol_version() -> u16 {
    TLS_VERSION_1_3
}

extern "C" fn get_default_min_dtls_protocol_version() -> u16 {
    DTLS_VERSION_1_2
}

extern "C" fn get_default_max_dtls_protocol_version() -> u16 {
    DTLS_VERSION_1_2
}

extern "C" fn add_tls_application_protocol(options: Id, application_protocol: *const libc::c_char) {
    if application_protocol.is_null() {
        return;
    }
    let text = unsafe { CStr::from_ptr(application_protocol) }
        .to_string_lossy()
        .into_owned();
    if text.is_empty() {
        return;
    }
    update(options, |state| {
        if !state.application_protocols.contains(&text) {
            state.application_protocols.push(text);
        }
    });
}

extern "C" fn set_tls_server_name(options: Id, server_name: *const libc::c_char) {
    if server_name.is_null() {
        return;
    }
    let text = unsafe { CStr::from_ptr(server_name) }.to_string_lossy().into_owned();
    update(options, |state| state.server_name = Some(text));
}

extern "C" fn set_tls_diffie_hellman_parameters(options: Id, params: Id) {
    let bytes = read_dispatch_or_ns_data(params);
    update(options, |state| state.dh_parameters = bytes);
}

extern "C" fn add_pre_shared_key(options: Id, psk: Id, psk_identity: Id) {
    let key_bytes = read_dispatch_or_ns_data(psk);
    let identity_bytes = read_dispatch_or_ns_data(psk_identity);
    if key_bytes.is_empty() || identity_bytes.is_empty() {
        return;
    }
    update(options, |state| state.pre_shared_keys.push((key_bytes, identity_bytes)));
}

extern "C" fn set_tls_pre_shared_key_identity_hint(options: Id, hint: Id) {
    let bytes = read_dispatch_or_ns_data(hint);
    update(options, |state| state.psk_identity_hint = bytes);
}

extern "C" fn set_tls_tickets_enabled(options: Id, enabled: bool) {
    update(options, |state| state.tickets_enabled = enabled);
}

extern "C" fn set_tls_is_fallback_attempt(options: Id, fallback: bool) {
    update(options, |state| state.is_fallback_attempt = fallback);
}

extern "C" fn set_tls_resumption_enabled(options: Id, enabled: bool) {
    update(options, |state| state.resumption_enabled = enabled);
}

extern "C" fn set_tls_false_start_enabled(options: Id, enabled: bool) {
    update(options, |state| state.false_start_enabled = enabled);
}

extern "C" fn set_tls_ocsp_enabled(options: Id, enabled: bool) {
    update(options, |state| state.ocsp_enabled = enabled);
}

extern "C" fn set_tls_sct_enabled(options: Id, enabled: bool) {
    update(options, |state| state.sct_enabled = enabled);
}

extern "C" fn set_tls_renegotiation_enabled(options: Id, enabled: bool) {
    update(options, |state| state.renegotiation_enabled = enabled);
}

extern "C" fn set_peer_authentication_required(options: Id, required: bool) {
    update(options, |state| state.peer_authentication_required = Some(required));
}

extern "C" fn set_peer_authentication_optional(options: Id, optional: bool) {
    update(options, |state| state.peer_authentication_optional = optional);
}

extern "C" fn set_eddsa_enabled(options: Id, enabled: bool) {
    update(options, |state| state.eddsa_enabled = enabled);
}

fn set_option_block(
    options: Id,
    block: usize,
    queue: usize,
    slot: impl FnOnce(&mut SecProtocolOptionsState) -> &mut Option<Arc<QueuedBlock>>,
) {
    let replacement = make_queued_block(block, queue);
    let previous = {
        let mut table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get_mut(&options)
            .and_then(|state| std::mem::replace(slot(state), replacement))
    };
    drop(previous);
}

extern "C" fn set_key_update_block(options: Id, block: usize, queue: usize) {
    set_option_block(options, block, queue, |state| &mut state.key_update_block);
}

extern "C" fn set_challenge_block(options: Id, block: usize, queue: usize) {
    set_option_block(options, block, queue, |state| &mut state.challenge_block);
}

extern "C" fn set_verify_block(options: Id, block: usize, queue: usize) {
    set_option_block(options, block, queue, |state| &mut state.verify_block);
}

extern "C" fn set_pre_shared_key_selection_block(options: Id, block: usize, queue: usize) {
    set_option_block(options, block, queue, |state| &mut state.psk_selection_block);
}

extern "C" fn options_are_equal(first: Id, second: Id) -> bool {
    if first == second {
        return first != 0;
    }
    if first == 0 || second == 0 {
        return false;
    }
    let table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (Some(left), Some(right)) = (table.get(&first), table.get(&second)) else {
        return false;
    };
    left.min_tls_version == right.min_tls_version
        && left.max_tls_version == right.max_tls_version
        && left.ciphersuites == right.ciphersuites
        && left.application_protocols == right.application_protocols
        && left.server_name == right.server_name
        && sec_identities_equal(left.local_identity, right.local_identity)
        && left.peer_authentication_required == right.peer_authentication_required
        && left.peer_authentication_optional == right.peer_authentication_optional
        && left.tickets_enabled == right.tickets_enabled
        && left.resumption_enabled == right.resumption_enabled
}

extern "C" fn access_pre_shared_keys(options: Id, handler: usize) -> bool {
    if options == 0 || handler == 0 {
        return false;
    }
    let keys = {
        let table = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&options) else {
            return false;
        };
        if state.pre_shared_keys.is_empty() {
            return false;
        }
        state.pre_shared_keys.clone()
    };
    let invoke: extern "C" fn(usize, Id, Id) =
        unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
    for (psk_bytes, identity_bytes) in keys {
        let psk_data = data::make(&psk_bytes);
        let identity_data = data::make(&identity_bytes);
        invoke(handler, psk_data, identity_data);
        counted::release(psk_data);
        counted::release(identity_data);
    }
    true
}

extern "C" fn access_handle(_options: Id) -> *mut libc::c_void {
    std::ptr::null_mut()
}

fn read_dispatch_or_ns_data(object: Id) -> Vec<u8> {
    if object == 0 {
        return Vec::new();
    }
    if data::is_data(object) {
        return data::bytes(object);
    }
    if runtime::responds(object, "bytes") && runtime::responds(object, "length") {
        let length = runtime::send(object, "length", &[]);
        let pointer = runtime::send(object, "bytes", &[]) as *const u8;
        if !pointer.is_null() && length > 0 {
            return unsafe { std::slice::from_raw_parts(pointer, length) }.to_vec();
        }
    }
    Vec::new()
}
