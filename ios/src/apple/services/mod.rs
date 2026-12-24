//! Apple platform services: Game Center, StoreKit, contacts, app lifecycle, paths, and stubs.
//!
//! Used by `fw::register`, `loader::android`, and Apple frameworks needing app state, device
//! paths, or system settings. Uses `apple::shared`, `apple_objects`, `apple_system`, and `loader`.
//!
//! Main parts, in order: app lifecycle (`app`), contacts (`contacts`), misc helpers (`extras`),
//! Game Center (`game_center`), Network framework (`network`), file paths (`paths`),
//! reachability/services (`services`), small helper classes (`small_classes`), StoreKit
//! (`store_kit`), system info (`system`), and unavailable-service stand-ins (`unavailable`).

pub mod app;
pub mod contacts;
pub mod extras;
pub mod game_center;
pub mod network;
pub mod paths;
#[allow(clippy::module_inception)]
pub mod services;
pub mod small_classes;
pub mod store_kit;
pub mod system;
pub mod unavailable;
pub mod uniform_types;
pub mod user_activity;
