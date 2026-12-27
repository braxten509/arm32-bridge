//! Apple platform services: Game Center, StoreKit, contacts, app lifecycle, paths, and stubs.
//!
//! Used by `fw::register`, `loader::android`, and Apple frameworks needing app state, device
//! paths, or system settings. Uses `apple::shared`, `apple_objects`, `apple_system`, and `loader`.
//!
//! Main parts, in order: `accessibility`, `app`, `apple_archive`, `authentication_services`, `background_scheduler`, `branded_buttons`, `contacts`, `contacts_framework`, `contact_access`, `credentials`, `extras`, `file_kinds`, `game_center`, `game_controller`,
//! `gameplay_kit`, `haptics`, `item_providers`, `map_math`, `natural_language`, `network`, `newer`, `os_log_store`, `pass_kit`, `paths`, `photos_ui`, `services`, `small_classes`, `store_kit`, `system`,
//! `unavailable`, `user_activity`, `web_kit`, and `xpc`.

pub mod accessibility;
pub mod app;
pub(crate) mod apple_archive;
pub(crate) mod authentication_services;
pub(crate) mod background_scheduler;
pub(crate) mod background_tasks;
pub(crate) mod branded_buttons;
pub mod capture_and_vision_kit;
pub(crate) mod connectivity;
mod contact_access;
pub mod contacts;
pub(crate) mod contacts_framework;
mod credentials;
pub mod everyday;
pub mod extras;
pub mod file_kinds;
pub mod game_center;
pub mod game_controller;
pub mod gameplay_kit;
pub(crate) mod gss_authentication;
mod gss_tokens;
pub mod haptics;
pub mod item_providers;
pub mod map_kit;
pub mod map_math;
pub(crate) mod natural_language;
pub mod network;
pub mod newer;
pub mod older_calls;
pub(crate) mod os_log_store;
pub(crate) mod pass_kit;
pub mod paths;
pub(crate) mod photos_ui;
pub mod quick_look;
pub(crate) mod reachability;
pub mod refused_functions;
#[allow(clippy::module_inception)]
pub mod services;
pub mod small_classes;
pub mod store_kit;
pub mod system;
pub(crate) mod system_configuration;
pub mod unavailable;
pub mod user_activity;
pub(crate) mod web_kit;
pub(crate) mod xpc;
