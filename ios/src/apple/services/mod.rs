//! Apple platform services: Game Center, StoreKit, contacts, app lifecycle, paths, and stubs.
//!
//! Used by `fw::register`, `loader::android`, and Apple frameworks needing app state, device
//! paths, or system settings. Uses `apple::shared`, `apple_objects`, `apple_system`, and `loader`.
//!
//! Main parts, in order: `app`, `contacts`, `credentials`, `extras`, `game_center`, `game_controller`,
//! `gameplay_kit`, `haptics`, `network`, `newer`, `paths`, `services`, `small_classes`, `store_kit`, `system`,
//! `unavailable`, `uniform_types`, and `user_activity`.

pub mod app;
pub mod contacts;
mod credentials;
pub mod everyday;
pub mod extras;
pub mod game_center;
pub mod game_controller;
pub mod gameplay_kit;
pub mod haptics;
pub mod network;
pub mod newer;
pub mod paths;
#[allow(clippy::module_inception)]
pub mod services;
pub mod small_classes;
pub mod store_kit;
pub mod system;
pub mod unavailable;
pub mod uniform_types;
pub mod user_activity;
