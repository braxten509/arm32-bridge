//! Network framework protocol definitions, stacks, metadata predicates, and TLS option handles.
//!
//! Used by `super::register` and sibling modules (`protocol_options`, `parameters`,
//! `content_context`, `connections`, `listeners`) to define IP/TCP/UDP/TLS protocol identifiers,
//! manage per-parameters `nw_protocol_stack_t` instances, and expose `nw_tls_*` options/metadata.
//!
//! Uses `super::support`, `crate::apple::shared::counted`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach::BlockHeader`, and `crate::loader::symbols`.
//!
//! Main parts, in order: protocol-kind enums and option/metadata/stack state types, global tables,
//! `register`, internal constructors and snapshot helpers, and exported C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::support::define_network_class;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

/// `nw_ip_version_t` values matching `<Network/ip_options.h>`.
pub(super) const IP_VERSION_ANY: u32 = 0;
pub(super) const IP_VERSION_4: u32 = 4;
pub(super) const IP_VERSION_6: u32 = 6;

/// Distinguishes the built-in and custom Network framework protocols.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ProtocolKind {
    Ip,
    Tcp,
    Udp,
    Tls,
    WebSocket,
    Framer(Id),
    Quic,
}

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

#[derive(Clone)]
pub(super) enum ProtocolOptionsState {
    Ip(IpOptionsState),
    Tcp(TcpOptionsState),
    Udp(UdpOptionsState),
    Tls { sec_options: Id },
    WebSocket(super::websocket::WebSocketOptionsState),
    Framer { definition: Id },
    Quic(super::quic::QuicOptionsState),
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

#[derive(Clone)]
pub(super) enum ProtocolMetadataState {
    Ip(IpMetadataState),
    Tcp(TcpMetadataState),
    Udp,
    WebSocket(super::websocket::WebSocketMetadataState),
    Framer(super::framer::FramerMessageState),
    /// Kept for QUIC metadata accessors even though QUIC transport is unavailable offline.
    #[allow(dead_code)]
    Quic(super::quic::QuicMetadataState),
}

#[derive(Clone)]
pub(super) struct ProtocolStackSnapshot {
    pub(super) transport_kind: Option<ProtocolKind>,
    pub(super) has_tls: bool,
    pub(super) ip_options: IpOptionsState,
    pub(super) tcp_options: TcpOptionsState,
    pub(super) udp_options: UdpOptionsState,
    pub(super) websocket_options: Option<super::websocket_frames::WebSocketOptionsSnapshot>,
}

struct ProtocolStackState {
    internet_protocol: Id,
    transport_protocol: Id,
    application_protocols: Vec<Id>,
}

static DEFINITION_CLASS: OnceLock<Class> = OnceLock::new();
static OPTIONS_CLASS: OnceLock<Class> = OnceLock::new();
static METADATA_CLASS: OnceLock<Class> = OnceLock::new();
static STACK_CLASS: OnceLock<Class> = OnceLock::new();
static SEC_OPTIONS_CLASS: OnceLock<Class> = OnceLock::new();

pub(super) fn definitions() -> &'static Mutex<HashMap<Id, ProtocolKind>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ProtocolKind>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn options_table() -> &'static Mutex<HashMap<Id, ProtocolOptionsState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ProtocolOptionsState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn metadata_table() -> &'static Mutex<HashMap<Id, ProtocolMetadataState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ProtocolMetadataState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn stacks() -> &'static Mutex<HashMap<Id, ProtocolStackState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ProtocolStackState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers protocol definition, stack, metadata predicate, and TLS option/metadata functions.
pub(super) fn register(registry: &mut Registry) {
    DEFINITION_CLASS
        .set(define_network_class("OS_nw_protocol_definition"))
        .ok();
    OPTIONS_CLASS.set(define_network_class("OS_nw_protocol_options")).ok();
    METADATA_CLASS.set(define_network_class("OS_nw_protocol_metadata")).ok();
    STACK_CLASS.set(define_network_class("OS_nw_protocol_stack")).ok();
    SEC_OPTIONS_CLASS
        .set(define_network_class("OS_sec_protocol_options"))
        .ok();

    registry.function("nw_protocol_copy_ip_definition", copy_ip_definition as usize);
    registry.function("nw_protocol_copy_tcp_definition", copy_tcp_definition as usize);
    registry.function("nw_protocol_copy_udp_definition", copy_udp_definition as usize);
    registry.function("nw_protocol_copy_tls_definition", copy_tls_definition as usize);
    registry.function("nw_protocol_definition_is_equal", definition_is_equal as usize);
    registry.function("nw_protocol_options_copy_definition", options_copy_definition as usize);
    registry.function("nw_protocol_metadata_is_ip", metadata_is_ip as usize);
    registry.function("nw_protocol_metadata_is_tcp", metadata_is_tcp as usize);
    registry.function("nw_protocol_metadata_is_udp", metadata_is_udp as usize);
    registry.function("nw_protocol_metadata_is_tls", metadata_is_tls as usize);

    registry.function(
        "nw_protocol_stack_prepend_application_protocol",
        stack_prepend_application_protocol as usize,
    );
    registry.function(
        "nw_protocol_stack_clear_application_protocols",
        stack_clear_application_protocols as usize,
    );
    registry.function(
        "nw_protocol_stack_iterate_application_protocols",
        stack_iterate_application_protocols as usize,
    );
    registry.function(
        "nw_protocol_stack_copy_transport_protocol",
        stack_copy_transport_protocol as usize,
    );
    registry.function(
        "nw_protocol_stack_set_transport_protocol",
        stack_set_transport_protocol as usize,
    );
    registry.function(
        "nw_protocol_stack_copy_internet_protocol",
        stack_copy_internet_protocol as usize,
    );
}

/// Allocates a `+1` retained `nw_protocol_definition_t` for `kind`.
pub(super) fn create_definition(kind: ProtocolKind) -> Id {
    let Some(&class) = DEFINITION_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    definitions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, kind);
    counted::track(object_id, clean_up_definition);
    object_id
}

/// Returns the `ProtocolKind` for a definition object, if known.
pub(super) fn definition_kind(definition: Id) -> Option<ProtocolKind> {
    definitions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&definition)
        .copied()
}

/// Allocates a `+1` retained `nw_protocol_options_t` wrapping `state`.
pub(super) fn allocate_options(state: ProtocolOptionsState) -> Id {
    let Some(&class) = OPTIONS_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    options_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_options);
    object_id
}

/// Allocates a `+1` retained `nw_protocol_metadata_t` wrapping `state`.
pub(super) fn allocate_metadata(state: ProtocolMetadataState) -> Id {
    let Some(&class) = METADATA_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_metadata);
    object_id
}

/// Returns the `ProtocolKind` for a metadata object, if known.
pub(super) fn metadata_kind(metadata: Id) -> Option<ProtocolKind> {
    metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&metadata)
        .map(|state| match state {
            ProtocolMetadataState::Ip(_) => ProtocolKind::Ip,
            ProtocolMetadataState::Tcp(_) => ProtocolKind::Tcp,
            ProtocolMetadataState::Udp => ProtocolKind::Udp,
            ProtocolMetadataState::WebSocket(_) => ProtocolKind::WebSocket,
            ProtocolMetadataState::Framer(framer) => ProtocolKind::Framer(framer.definition_id),
            ProtocolMetadataState::Quic(_) => ProtocolKind::Quic,
        })
}

/// Allocates a `+1` retained `nw_protocol_stack_t` initialized with default IP options.
pub(super) fn create_default_stack() -> Id {
    let internet_protocol = allocate_options(ProtocolOptionsState::Ip(IpOptionsState::default()));
    allocate_stack(ProtocolStackState {
        internet_protocol,
        transport_protocol: 0,
        application_protocols: Vec::new(),
    })
}

/// Deep-copies `stack` into a fresh `+1` retained `nw_protocol_stack_t`.
pub(super) fn clone_stack(stack: Id) -> Id {
    let cloned_parts = {
        let table = stacks().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get(&stack).map(|state| {
            (
                state.internet_protocol,
                state.transport_protocol,
                state.application_protocols.clone(),
            )
        })
    };
    let Some((internet, transport, applications)) = cloned_parts else {
        return create_default_stack();
    };
    let new_internet = clone_options(internet);
    let new_transport = if transport != 0 { clone_options(transport) } else { 0 };
    let new_applications = applications.into_iter().map(clone_options).collect();
    allocate_stack(ProtocolStackState {
        internet_protocol: new_internet,
        transport_protocol: new_transport,
        application_protocols: new_applications,
    })
}

/// Captures the effective transport, TLS presence, and IP/TCP/UDP option values for a stack.
pub(super) fn stack_snapshot(stack: Id) -> ProtocolStackSnapshot {
    let (internet, transport, applications) = {
        let table = stacks().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get(&stack) {
            Some(state) => (
                state.internet_protocol,
                state.transport_protocol,
                state.application_protocols.clone(),
            ),
            None => (0, 0, Vec::new()),
        }
    };
    let options = options_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let ip_options = match options.get(&internet) {
        Some(ProtocolOptionsState::Ip(state)) => *state,
        _ => IpOptionsState::default(),
    };
    let mut transport_kind = None;
    let mut tcp_options = TcpOptionsState::default();
    let mut udp_options = UdpOptionsState::default();
    match options.get(&transport) {
        Some(ProtocolOptionsState::Tcp(state)) => {
            transport_kind = Some(ProtocolKind::Tcp);
            tcp_options = *state;
        }
        Some(ProtocolOptionsState::Udp(state)) => {
            transport_kind = Some(ProtocolKind::Udp);
            udp_options = *state;
        }
        Some(ProtocolOptionsState::Tls { .. }) => {
            transport_kind = Some(ProtocolKind::Tls);
        }
        Some(ProtocolOptionsState::Quic(_)) => {
            transport_kind = Some(ProtocolKind::Quic);
        }
        _ => {}
    }
    let has_tls = transport_kind == Some(ProtocolKind::Tls)
        || applications
            .iter()
            .any(|protocol| matches!(options.get(protocol), Some(ProtocolOptionsState::Tls { .. })));
    let websocket_options = applications.iter().find_map(|protocol| match options.get(protocol) {
        Some(ProtocolOptionsState::WebSocket(state)) => Some(super::websocket::snapshot_ws_options(state)),
        _ => None,
    });
    ProtocolStackSnapshot {
        transport_kind,
        has_tls,
        ip_options,
        tcp_options,
        udp_options,
        websocket_options,
    }
}

fn allocate_stack(state: ProtocolStackState) -> Id {
    let Some(&class) = STACK_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    stacks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_stack);
    object_id
}

fn clone_options(options: Id) -> Id {
    let copied = options_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&options)
        .cloned();
    match copied {
        Some(ProtocolOptionsState::Ip(state)) => allocate_options(ProtocolOptionsState::Ip(state)),
        Some(ProtocolOptionsState::Tcp(state)) => allocate_options(ProtocolOptionsState::Tcp(state)),
        Some(ProtocolOptionsState::Udp(state)) => allocate_options(ProtocolOptionsState::Udp(state)),
        Some(ProtocolOptionsState::Tls { sec_options }) => {
            if sec_options != 0 {
                counted::retain(sec_options);
            }
            allocate_options(ProtocolOptionsState::Tls { sec_options })
        }
        Some(ProtocolOptionsState::WebSocket(state)) => allocate_options(ProtocolOptionsState::WebSocket(
            super::websocket::clone_ws_options(&state),
        )),
        Some(ProtocolOptionsState::Framer { definition }) => {
            if definition != 0 {
                counted::retain(definition);
            }
            allocate_options(ProtocolOptionsState::Framer { definition })
        }
        Some(ProtocolOptionsState::Quic(state)) => {
            allocate_options(ProtocolOptionsState::Quic(super::quic::clone_quic_options(&state)))
        }
        None => 0,
    }
}

pub(super) fn allocate_sec_options() -> Id {
    let Some(&class) = SEC_OPTIONS_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id != 0 {
        counted::track(object_id, clean_up_plain_object);
    }
    object_id
}

fn clean_up_plain_object(object_id: Id) {
    runtime::object_finished(object_id);
}

fn clean_up_definition(object_id: Id) {
    let removed = definitions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if matches!(removed, Some(ProtocolKind::Framer(_))) {
        super::framer::clean_up_framer_definition(object_id);
    }
    runtime::object_finished(object_id);
}

fn clean_up_options(object_id: Id) {
    let removed = options_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    match removed {
        Some(ProtocolOptionsState::Tls { sec_options }) => {
            if sec_options != 0 {
                counted::release(sec_options);
            }
        }
        Some(ProtocolOptionsState::WebSocket(state)) => super::websocket::clean_up_ws_options(state),
        Some(ProtocolOptionsState::Framer { definition }) => {
            if definition != 0 {
                counted::release(definition);
            }
        }
        Some(ProtocolOptionsState::Quic(state)) => super::quic::clean_up_quic_options(state),
        _ => {}
    }
    runtime::object_finished(object_id);
}

fn clean_up_metadata(object_id: Id) {
    let removed = metadata_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    match removed {
        Some(ProtocolMetadataState::WebSocket(state)) => super::websocket::clean_up_ws_metadata(state),
        Some(ProtocolMetadataState::Framer(state)) => super::framer::clean_up_framer_message(state),
        Some(ProtocolMetadataState::Quic(state)) => super::quic::clean_up_quic_metadata(state),
        _ => {}
    }
    runtime::object_finished(object_id);
}

fn clean_up_stack(object_id: Id) {
    let removed = stacks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.internet_protocol != 0 {
            counted::release(state.internet_protocol);
        }
        if state.transport_protocol != 0 {
            counted::release(state.transport_protocol);
        }
        for protocol in state.application_protocols {
            if protocol != 0 {
                counted::release(protocol);
            }
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn copy_ip_definition() -> Id {
    create_definition(ProtocolKind::Ip)
}

extern "C" fn copy_tcp_definition() -> Id {
    create_definition(ProtocolKind::Tcp)
}

extern "C" fn copy_udp_definition() -> Id {
    create_definition(ProtocolKind::Udp)
}

extern "C" fn copy_tls_definition() -> Id {
    create_definition(ProtocolKind::Tls)
}

extern "C" fn definition_is_equal(first: Id, second: Id) -> bool {
    if first == 0 || second == 0 {
        return false;
    }
    if first == second {
        return true;
    }
    let table = definitions().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    matches!((table.get(&first), table.get(&second)), (Some(left), Some(right)) if left == right)
}

extern "C" fn options_copy_definition(options: Id) -> Id {
    let kind = options_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&options)
        .map(|state| match state {
            ProtocolOptionsState::Ip(_) => ProtocolKind::Ip,
            ProtocolOptionsState::Tcp(_) => ProtocolKind::Tcp,
            ProtocolOptionsState::Udp(_) => ProtocolKind::Udp,
            ProtocolOptionsState::Tls { .. } => ProtocolKind::Tls,
            ProtocolOptionsState::WebSocket(_) => ProtocolKind::WebSocket,
            ProtocolOptionsState::Framer { definition } => ProtocolKind::Framer(*definition),
            ProtocolOptionsState::Quic(_) => ProtocolKind::Quic,
        });
    match kind {
        Some(ProtocolKind::Framer(definition)) if definition != 0 => counted::retain(definition),
        Some(other) => create_definition(other),
        None => 0,
    }
}

extern "C" fn metadata_is_ip(metadata: Id) -> bool {
    metadata_kind(metadata) == Some(ProtocolKind::Ip)
}

extern "C" fn metadata_is_tcp(metadata: Id) -> bool {
    metadata_kind(metadata) == Some(ProtocolKind::Tcp)
}

extern "C" fn metadata_is_udp(metadata: Id) -> bool {
    metadata_kind(metadata) == Some(ProtocolKind::Udp)
}

extern "C" fn metadata_is_tls(metadata: Id) -> bool {
    metadata_kind(metadata) == Some(ProtocolKind::Tls)
}

pub(super) extern "C" fn stack_prepend_application_protocol(stack: Id, protocol: Id) {
    if stack == 0 || protocol == 0 {
        return;
    }
    counted::retain(protocol);
    let mut table = stacks().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = table.get_mut(&stack) {
        state.application_protocols.insert(0, protocol);
    } else {
        drop(table);
        counted::release(protocol);
    }
}

extern "C" fn stack_clear_application_protocols(stack: Id) {
    let removed = {
        let mut table = stacks().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get_mut(&stack)
            .map(|state| std::mem::take(&mut state.application_protocols))
            .unwrap_or_default()
    };
    for protocol in removed {
        if protocol != 0 {
            counted::release(protocol);
        }
    }
}

extern "C" fn stack_iterate_application_protocols(stack: Id, iterate_block: usize) {
    if stack == 0 || iterate_block == 0 {
        return;
    }
    let snapshot: Vec<Id> = {
        let table = stacks().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&stack) else {
            return;
        };
        for &protocol in &state.application_protocols {
            counted::retain(protocol);
        }
        state.application_protocols.clone()
    };
    let invoke: extern "C" fn(usize, Id) =
        unsafe { std::mem::transmute((*(iterate_block as *const BlockHeader)).invoke) };
    for protocol in snapshot {
        invoke(iterate_block, protocol);
        counted::release(protocol);
    }
}

extern "C" fn stack_copy_transport_protocol(stack: Id) -> Id {
    let protocol = stacks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&stack)
        .map_or(0, |state| state.transport_protocol);
    if protocol != 0 {
        counted::retain(protocol);
    }
    protocol
}

pub(super) extern "C" fn stack_set_transport_protocol(stack: Id, protocol: Id) {
    if stack == 0 {
        return;
    }
    if protocol != 0 {
        counted::retain(protocol);
    }
    let previous = {
        let mut table = stacks().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&stack) {
            Some(state) => std::mem::replace(&mut state.transport_protocol, protocol),
            None => protocol,
        }
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn stack_copy_internet_protocol(stack: Id) -> Id {
    let protocol = stacks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&stack)
        .map_or(0, |state| state.internet_protocol);
    if protocol != 0 {
        counted::retain(protocol);
    }
    protocol
}
