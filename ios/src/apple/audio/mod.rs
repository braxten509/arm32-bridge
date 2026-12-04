//! Apple audio playback, mixing, OpenAL, audio queues, audio files, and resampling.
//!
//! Used by `fw::register`, `loader::android`, and 32-bit iOS audio bridges. Uses `apple::shared`,
//! `apple_objects`, `apple_system`, and `loader::symbols`.
//!
//! Main parts, in order: audio file readers (`audio_file`, `extended_audio_file`), streaming
//! queues (`audio_queue`), OpenAL (`openal`), PCM resampling (`resample`), and sound mixer (`sound`).

pub mod audio_file;
pub mod audio_queue;
pub mod extended_audio_file;
pub mod openal;
pub mod resample;
pub mod sound;
