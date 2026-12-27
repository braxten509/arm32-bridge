//! Apple video playback, asset readers, CoreVideo buffers, photos, and web views.
//!
//! Used by `fw::register` and `loader::android` for video playback callbacks and audio-session
//! interruptions. Uses `apple::shared`, `apple_objects`, `apple_system`, and `loader::symbols`.
//!
//! Main parts, in order: pixel buffers and video frames (`core_video`), audio/video session and
//! movie playback (`media`), PhotoKit image requests (`photo_manager`), photo library (`photos`),
//! asset readers (`video_assets`), VideoToolbox decoding (`video_toolbox`), and web views (`web`).

pub mod core_media;
pub mod core_video;
pub mod javascript;
#[allow(clippy::module_inception)]
pub mod media;
pub mod photo_kit;
pub mod photo_manager;
pub mod photos;
pub mod video_assets;
pub mod video_toolbox;
pub mod web;
