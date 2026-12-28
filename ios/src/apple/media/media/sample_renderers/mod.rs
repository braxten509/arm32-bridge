//! Sample-buffer rendering: `AVSampleBufferDisplayLayer`, audio/video renderers, and synchronizer.
//!
//! Used by `super::register` and `crate::apple::audio::sound::mix`. Uses `crate::apple::media::core_video`,
//! `crate::apple::media::video_toolbox`, `crate::apple::graphics`, and `crate::apple::audio`.
//!
//! Main parts, in order: job submodules (`audio`, `synchronizer`, `video`), audio mixer export,
//! and `register`.

pub mod audio;
mod synchronizer;
mod video;

pub use audio::mix_renderers;

/// Registers `AVSampleBufferDisplayLayer`, `AVSampleBufferVideoRenderer`,
/// `AVSampleBufferAudioRenderer`, `AVSampleBufferRenderSynchronizer`, and `AVVideoPerformanceMetrics`.
pub(super) fn register() {
    video::register();
    audio::register();
    synchronizer::register();
}
