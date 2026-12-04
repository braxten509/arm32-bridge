//! Apple framework stand-ins organized by feature.
//!
//! Used by the iOS library root and `fw/` compatibility re-exports while the remaining framework
//! modules finish moving into feature folders. Uses `apple_objects`, `apple_system`, and `loader`.
//!
//! Main parts, in order: shared helpers (`shared`), core data types (`core_data`), graphics
//! (`graphics`), audio (`audio`), media (`media`), and system/platform services (`services`).

pub mod audio;
pub mod core_data;
pub mod graphics;
pub mod media;
pub mod services;
pub mod shared;
