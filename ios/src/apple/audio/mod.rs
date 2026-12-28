//! Apple audio playback, mixing, OpenAL, audio queues, audio files, and resampling.
//!
//! Used by `fw::register`, `loader::android`, and 32-bit iOS audio bridges. Uses `apple::shared`,
//! `apple_objects`, `apple_system`, and `loader::symbols`.
//!
//! Main parts, in order: audio converters and stream parsers (`audio_converter`, `audio_file_stream`), audio
//! file readers and writers (`audio_file`, `extended_audio_file`, `extended_audio_file_write`), streaming
//! queues (`audio_queue`), `AVAudioEngine` (`engine`), MIDI sequences (`music_sequence`), OpenAL (`openal`).
//!
//! Then PCM resampling (`resample`), the sound mixer (`sound`), the phone's microphone (`microphone`),
//! text spoken by the phone's voices (`speaking`) and speech heard by it (`speech`).

pub mod audio_converter;
pub mod audio_file;
pub mod audio_file_stream;
pub mod audio_format;
pub mod audio_queue;
pub mod audio_units;
pub mod avfaudio_extras;
pub mod core_midi;
pub mod engine;
pub mod extended_audio_file;
pub mod extended_audio_file_write;
pub mod later_calls;
pub mod listeners;
pub mod microphone;
pub mod midi;
pub mod music_sequence;
pub mod openal;
pub mod phase;
pub mod resample;
pub mod sequencer;
pub mod shazam_kit;
pub mod sound;
pub mod sound_analysis;
mod sound_classifications;
pub mod speaking;
pub mod speech;

#[cfg(feature = "own_tests")]
mod audio_toolbox_tests;
