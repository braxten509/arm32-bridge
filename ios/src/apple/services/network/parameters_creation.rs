//! The usual ways an app sets up a connection (`nw_parameters_create_secure_tcp`, `…_secure_udp`, `…_quic`).
//!
//! Used by `super::register`. Uses `super::{parameters, protocol_options, protocols, quic}`,
//! `crate::apple::shared::counted`, `crate::apple_system::mach::BlockHeader`, and `Registry`.
//!
//! Main parts, in order: `register` with the two ready-made blocks an app may pass instead of its
//! own, the three functions, and how one protocol is set up.

use std::sync::OnceLock;

use super::parameters::{create_default_parameters, parameters_copy_default_protocol_stack};
use super::protocol_options::{tcp_create_options, tls_create_options, udp_create_options};
use super::protocols::{stack_prepend_application_protocol, stack_set_transport_protocol};
use super::quic::quic_create_options;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::{leak, Registry};

/// The flag of a block that is never freed.
const BLOCK_IS_GLOBAL: i32 = 1 << 28;

/// `NW_PARAMETERS_DISABLE_PROTOCOL`: this very block means that a protocol is left out.
static DISABLE: OnceLock<usize> = OnceLock::new();

/// Registers the creation functions and the two ready-made blocks.
pub(super) fn register(registry: &mut Registry) {
    let isa = registry.get("_NSConcreteGlobalBlock").map_or(0, |(address, _)| address);
    let disable = *DISABLE.get_or_init(|| ready_block(isa));
    registry.data("_nw_parameters_configure_protocol_disable", leak(disable));
    registry.data(
        "_nw_parameters_configure_protocol_default_configuration",
        leak(ready_block(isa)),
    );
    registry.function("nw_parameters_create_secure_tcp", create_secure_tcp as usize);
    registry.function("nw_parameters_create_secure_udp", create_secure_udp as usize);
    registry.function("nw_parameters_create_quic", create_quic as usize);
}

/// A block that changes nothing about the options it is given.
fn ready_block(isa: usize) -> usize {
    let descriptor = leak([0usize, std::mem::size_of::<BlockHeader>(), 0, 0]) as *const [usize; 4];
    leak(BlockHeader {
        isa,
        flags: BLOCK_IS_GLOBAL,
        reserved: 0,
        invoke: keep_as_is as usize,
        descriptor,
    })
}

extern "C" fn keep_as_is(_block: usize, _options: Id) {}

extern "C" fn create_secure_tcp(configure_tls: usize, configure_tcp: usize) -> Id {
    create_with(tcp_create_options(), configure_tcp, configure_tls)
}

extern "C" fn create_secure_udp(configure_dtls: usize, configure_udp: usize) -> Id {
    create_with(udp_create_options(), configure_udp, configure_dtls)
}

extern "C" fn create_quic(configure_quic: usize) -> Id {
    create_with(quic_create_options(), configure_quic, disabled())
}

fn disabled() -> usize {
    DISABLE.get().copied().unwrap_or(0)
}

/// New parameters over `transport`, encrypted unless `configure_security` is the block that leaves it out.
fn create_with(transport: Id, configure_transport: usize, configure_security: usize) -> Id {
    let parameters = create_default_parameters();
    let stack = parameters_copy_default_protocol_stack(parameters);
    configure(configure_transport, transport);
    stack_set_transport_protocol(stack, transport);
    counted::release(transport);
    if configure_security != disabled() {
        let security = tls_create_options();
        configure(configure_security, security);
        stack_prepend_application_protocol(stack, security);
        counted::release(security);
    }
    counted::release(stack);
    parameters
}

/// Lets the app's block change the options.
fn configure(block: usize, options: Id) {
    if block != 0 {
        // SAFETY: a live block of the kind `^(nw_protocol_options_t)`.
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
        invoke(block, options);
    }
}
