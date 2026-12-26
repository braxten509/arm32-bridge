//! Apple audio sessions (`AudioSession`, `AVAudioSession`) and video playback (`AVPlayer`, `MPMoviePlayerController`).
//!
//! Used by `crate::apple::register`, `crate::loader::android` (audio focus interruptions and video
//! completion), `crate::fw::{pictures, uikit}`, and framework modules creating Apple callback
//! blocks. Videos play in the phone app's native player over the game.
//!
//! Main parts, in order: job submodules (`audio_session`, `movie_player`, `player_view_controller`, `queue_player`,
//! `video_output`, `video_player`), companion tests (`media_tests`), public re-exports, and `register`.

mod audio_route;
mod audio_session;
mod media_extras;
mod movie_player;
mod music_library;
mod player_view_controller;
mod queue_player;
mod video_output;
mod video_player;

#[cfg(test)]
mod media_library_tests;
#[cfg(test)]
mod media_tests;

use crate::loader::symbols::Registry;

pub use audio_route::audio_route_changed;
pub use audio_session::audio_interruption;
pub use video_output::newest_video_frame;
pub use video_player::{
    layer_shows_video, make_callback, set_video_screen, shows_video, video_clock, video_ended, video_prepared,
    video_seek_finished, video_showing, view_removed, CmTime, VideoScreen,
};

/// Registers the movie player, audio session, `AVPlayer`, and MediaPlayer library classes and symbols.
pub fn register(registry: &mut Registry) {
    movie_player::register(registry);
    audio_session::register(registry);
    audio_route::register(registry);
    video_player::register(registry);
    queue_player::register();
    player_view_controller::register();
    video_output::register();
    media_extras::register();
    music_library::register();
}
