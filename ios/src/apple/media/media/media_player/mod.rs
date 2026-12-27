//! Complete MediaPlayer classes, command events, queues, playlists, playable content, and symbols.
//!
//! Used by `crate::apple::register` after `services::newer::register` so all MediaPlayer classes
//! and method overrides take effect over earlier placeholder tables. Uses `library_items`,
//! `music_queues`, `playable_content`, `remote_commands`, `crate::apple::core_data::string`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: submodules, volume alert visibility state, `register`, and volume alert
//! C entry points.

mod library_items;
mod media_extras;
mod music_queues;
mod now_playing_session;
mod playable_content;
mod remote_commands;

use std::sync::atomic::{AtomicBool, Ordering};

use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

pub use remote_commands::{dispatch_remote_command, media_key};

static VOLUME_SETTINGS_ALERT_VISIBLE: AtomicBool = AtomicBool::new(false);

/// Registers all MediaPlayer classes, extensions, and remaining C symbols.
pub fn register(registry: &mut Registry) {
    remote_commands::register();
    now_playing_session::register();
    music_queues::register();
    library_items::register();
    media_extras::register();
    playable_content::register();

    registry.function("MPVolumeSettingsAlertShow", volume_settings_alert_show as usize);
    registry.function("MPVolumeSettingsAlertHide", volume_settings_alert_hide as usize);
    registry.function(
        "MPVolumeSettingsAlertIsVisible",
        volume_settings_alert_is_visible as usize,
    );

    for constant in [
        "MPNowPlayingInfoProperty1x1AnimatedArtwork",
        "MPNowPlayingInfoProperty3x4AnimatedArtwork",
        "MPNowPlayingInfoPropertyAppEntityIdentifiers",
    ] {
        if registry.get(constant).is_none() {
            registry.data(constant, leak(string::make(constant)));
        }
    }
}

extern "C" fn volume_settings_alert_show() {
    VOLUME_SETTINGS_ALERT_VISIBLE.store(true, Ordering::Relaxed);
}

extern "C" fn volume_settings_alert_hide() {
    VOLUME_SETTINGS_ALERT_VISIBLE.store(false, Ordering::Relaxed);
}

extern "C" fn volume_settings_alert_is_visible() -> bool {
    VOLUME_SETTINGS_ALERT_VISIBLE.load(Ordering::Relaxed)
}
