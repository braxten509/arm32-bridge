//! Apple video playback, asset readers, CoreVideo buffers, photos, and web views.
//!
//! Used by `fw::register` and `loader::android` for video playback callbacks and audio-session
//! interruptions. Uses `apple::shared`, `apple_objects`, `apple_system`, and `loader::symbols`.
//!
//! Main parts, in order: pixel buffers and video frames (`core_video`), audio/video session and
//! movie playback (`media`), PhotoKit image requests (`photo_manager`), photo library (`photos`, and
//! `photo_library` over Android's own), recording from the microphone (`recording`), screen recording (`screen_recording`), asset readers (`video_assets`), VideoToolbox decoding (`video_toolbox`), and web views (`web`).

pub use gamebridge_graphics::apple::media::*;

pub mod javascript;
#[allow(clippy::module_inception)]
pub mod media;
pub mod photo_kit;
pub mod photo_library;
pub mod photo_manager;
pub mod photos;
pub mod recording;
pub mod screen_recording;
pub mod video_assets;
pub mod web;
