//! Apple Network framework (`nw_*` / `libnetwork`) stand-in built over Linux sockets and GCD.
//!
//! Used by `crate::apple::register` to expose Apple's C Network framework API for 64-bit iPhone
//! games: path monitors, interfaces, endpoints, parameters, protocol options/metadata/stacks,
//! content contexts, TCP/UDP/Unix connections, listeners, and dispatch-data bridging.
//!
//! Uses `crate::apple::core_data::data`, `crate::apple::services::services`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::{io, mach}`, `gamebridge_offline`, and `crate::loader::symbols`.
//!
//! Main parts, in order: job submodules (`connection_io`, `connection_pumps`, `connection_worker`,
//! `connections`, `content_context`, `endpoints`, `interfaces`, `listener_worker`, `listeners`,
//! `parameters`, `path_monitor`, `protocol_options`, `protocols`, `socket_helpers`, `support`,
//! `websocket`, `websocket_frames`, `websocket_handshake`, `websocket_transport`) and `register`.

pub use gamebridge_base::apple::services::network::support;

mod browser;
mod connection_groups;
mod connection_io;
mod connection_pumps;
mod connection_worker;
mod connections;
mod content_context;
mod endpoints;
mod framer;
mod framer_io;
mod framer_pipeline;
mod framer_stack;
mod framer_transport;
mod interfaces;
mod listener_worker;
mod listeners;
mod parameters;
mod parameters_creation;
pub mod path_monitor;
mod privacy;
mod protocol_options;
mod protocols;
mod proxy_configs;
mod quic;
mod reports;
mod socket_helpers;
mod text_records;
mod tls_blocks;
mod tls_transport;
mod websocket;
mod websocket_frames;
mod websocket_handshake;
mod websocket_transport;

use crate::loader::symbols::Registry;
pub(crate) use proxy_configs::{proxy_of, Proxy};

/// Registers all Apple Network framework (`nw_*`, `NWCreate*`, `nwlog_*`) functions and globals.
pub fn register(registry: &mut Registry) {
    support::register(registry);
    interfaces::register(registry);
    endpoints::register(registry);
    protocols::register(registry);
    protocol_options::register(registry);
    websocket::register(registry);
    framer::register(registry);
    quic::register(registry);
    parameters::register(registry);
    parameters_creation::register(registry);
    content_context::register(registry);
    path_monitor::register(registry);
    connections::register(registry);
    listeners::register(registry);
    browser::register(registry);
    text_records::register(registry);
    connection_groups::register(registry);
    proxy_configs::register(registry);
    reports::register(registry);
    privacy::register(registry);
}
