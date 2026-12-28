//! Apple platform services: Game Center, StoreKit, contacts, app lifecycle, paths, and stubs.
//!
//! Used by `fw::register`, `loader::android`, and Apple frameworks needing app state, device
//! paths, or system settings. Uses `apple::shared`, `apple_objects`, `apple_system`, and `loader`.
//!
//! Main parts, in order: `accessibility`, `app`, `app_extensions`, `app_widgets`, `apple_archive`, `augmented_reality`, `authentication_services`, `background_scheduler`, `branded_buttons`, `cloud_kit`, `contacts`, `contacts_framework`, `contact_access`, `core_location`, `credentials`, `extras`, `file_kinds`, `game_center`, `game_controller`,
//! `gameplay_kit`, `haptics`, `item_providers`, `links`, `local_authentication`, `map_math`, `natural_language`, `network`, `newer`, `os_log_store`, `pass_kit`, `paths`, `photos_ui`, `services`, `small_classes`, `store_kit`, `system`,
//! `unavailable`, `user_activity`, `web_kit`, and `xpc`.

pub use gamebridge_base::apple::services::{
    background_tasks, connectivity, extras, file_kinds, haptics, paths, phone_services, small_classes,
};

pub mod accessibility;
pub mod app;
pub mod app_extensions;
mod app_widgets;
pub mod apple_archive;
pub mod augmented_reality;
pub mod authentication_services;
pub mod background_scheduler;
pub(crate) mod branded_buttons;
pub mod capture_and_vision_kit;
pub(crate) mod cloud_kit;
mod contact_access;
pub mod contacts;
pub mod contacts_framework;
pub mod core_bluetooth;
pub mod core_location;
pub mod credentials;
pub mod event_kit;
pub mod everyday;
pub mod game_center;
pub mod game_controller;
pub mod gameplay_kit;
pub(crate) mod gss_authentication;
mod gss_tokens;
pub mod item_providers;
pub mod links;
pub mod local_authentication;
pub mod map_kit;
pub mod map_math;
pub mod multipeer;
pub mod natural_language;
pub mod network;
pub mod newer;
pub mod older_calls;
pub mod os_log_store;
pub mod pass_kit;
pub mod photos_ui;
pub mod quick_look;
pub mod reachability;
pub mod refused_functions;
#[allow(clippy::module_inception)]
pub mod services;
pub mod store_kit;
pub(crate) mod system_configuration;
pub mod unavailable;
pub mod user_activity;
pub mod web_kit;
pub mod xpc;

/// Saved objects and time zones of the base part, with what needs a higher part: colors, the pasteboard and motion.
pub mod system {
    pub use gamebridge_graphics::apple::services::system::*;

    mod motion;
    mod pasteboard;
    mod pasteboard_detection;
    mod pasteboard_providers;
    mod pasteboard_shared;

    #[cfg(feature = "own_tests")]
    pub(crate) use motion::MOTION_TEST_LOCK;
    pub use motion::{
        attitude_near, deliver_accelerometer, deliver_attitude, deliver_gyroscope, deliver_magnetometer,
        has_rotation_sensor, on_app_paused, set_hardware_availability,
    };
    pub(crate) use pasteboard_providers::apply_options;

    use crate::loader::symbols::Registry;

    /// Registers the base part's classes and then the ones of this part.
    pub fn register(registry: &mut Registry) {
        gamebridge_base::apple::services::system::register();
        saved_colors::register();
        pasteboard::register(registry);
        pasteboard_providers::register();
        pasteboard_detection::register();
        motion::register(registry);
    }
}
