//! Apple platform services: Game Center, StoreKit, contacts, app lifecycle, paths, and stubs.
//!
//! Used by `fw::register`, `loader::android`, and Apple frameworks needing app state, device
//! paths, or system settings. Uses `apple::shared`, `apple_objects`, `apple_system`, and `loader`.
//!
//! Main parts, in order: `accessibility`, `app`, `background_scheduler`, `contacts`, `contact_access`, `credentials`, `extras`, `file_kinds`, `game_center`, `game_controller`,
//! `gameplay_kit`, `haptics`, `item_providers`, `map_math`, `network`, `newer`, `paths`, `services`, `small_classes`, `store_kit`, `system`,
//! `unavailable`, and `user_activity`.

pub mod accessibility;
pub mod app;
pub(crate) mod background_scheduler;
pub(crate) mod background_tasks;
pub(crate) mod connectivity;
mod contact_access;
pub mod contacts;
mod credentials;
pub mod everyday;
pub mod extras;
pub mod file_kinds;
pub mod game_center;
pub mod game_controller;
pub mod gameplay_kit;
pub mod haptics;
pub mod item_providers;
pub mod map_math;
pub mod network;
pub mod newer;
pub mod older_calls;
pub mod paths;
pub(crate) mod reachability;
pub mod refused_functions;
#[allow(clippy::module_inception)]
pub mod services;
pub mod small_classes;
pub mod store_kit;
pub mod system;
pub mod unavailable;
pub mod user_activity;
