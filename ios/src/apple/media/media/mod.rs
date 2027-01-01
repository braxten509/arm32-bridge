//! Apple audio sessions (`AudioSession`, `AVAudioSession`) and video playback (`AVPlayer`, `MPMoviePlayerController`).
//!
//! Used by `crate::apple::register`, `crate::loader::android` (audio focus interruptions and video
//! completion), `crate::fw::{pictures, uikit}`, and framework modules creating Apple callback
//! blocks. Videos play in the phone app's native player over the game.
//!
//! Main parts, in order: job submodules (`audio_session`, `movie_player`, `player_view_controller`, `queue_player`,
//! `video_output`, `video_player`), companion tests (`media_tests`), public re-exports, and `register`.

mod audio_application;
mod audio_mix_decode;
pub mod audio_mix_player;
pub mod audio_route;
pub mod audio_session;
mod composed_output;
mod composition_layer;
mod integrated_timeline;
mod interstitials;
mod legible_output;
mod legible_parse;
mod media_extras;
pub mod media_player;
mod metrics_events;
mod microphone_session;
mod movie_player;
mod music_library;
mod own_music;
mod player_outputs;
mod player_video_output;
mod player_view_controller;
mod queue_player;
pub mod sample_renderers;
mod sound_only;
mod speech_feed;
pub mod streaming;
mod tap_preparing;
pub mod video_output;
pub mod video_player;

#[cfg(feature = "own_tests")]
mod media_library_tests;
#[cfg(feature = "own_tests")]
mod media_tests;

use crate::loader::symbols::Registry;

pub(in crate::apple::media) use audio_mix_player::audio_selection_changed as audible_selection_changed;
pub use audio_mix_player::mix_audio_mix_players;
pub use audio_route::audio_route_changed;
pub use audio_session::audio_interruption;
pub(in crate::apple::media) use legible_output::selection_changed as legible_selection_changed;
pub use sample_renderers::mix_renderers as mix_sample_renderers;
pub use streaming::mix_streaming_audio;
pub(in crate::apple::media) use streaming::{
    asset_summary, duration as streaming_duration, load_failure, reload_summary, remote_url_of_asset, resolve_url,
    size as streaming_size,
};
pub use video_output::newest_video_frame;
pub(in crate::apple::media) use video_player::{audio_mix_set, refresh_screen_volume_for_item};
pub use video_player::{
    layer_shows_video, make_callback, rebind_video_screen, set_video_screen, shows_video, video_clock, video_ended,
    video_prepared, video_seek_finished, video_showing, view_removed, CmTime, VideoScreen,
};

/// The session's answers on a phone with a microphone, put in place of those without one.
pub(super) fn register_microphone() {
    microphone_session::register();
}

/// What speech recognition takes from sample buffers, once its classes are there.
pub fn register_speech_feed() {
    speech_feed::register();
}

/// The phone's own music behind MediaPlayer's classes, once all of them are there.
pub fn register_own_music() {
    own_music::register();
}

/// Registers the movie player, audio session, `AVPlayer`, and MediaPlayer library classes and symbols.
pub fn register(registry: &mut Registry) {
    movie_player::register(registry);
    audio_session::register(registry);
    audio_application::register();
    audio_route::register(registry);
    video_player::register(registry);
    queue_player::register();
    player_view_controller::register();
    video_output::register();
    player_outputs::register();
    integrated_timeline::register();
    player_video_output::register();
    sample_renderers::register();
    streaming::register();
    metrics_events::register();
    interstitials::register();
    media_extras::register();
    music_library::register();
}
