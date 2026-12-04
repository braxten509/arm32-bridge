//! Android 32-bit bridge layer: app entry, JNI links, system calls, and helpers.
//!
//! Used by converted 32-bit Android games when their 64-bit stand-in loads the bridge.
//! Calls into the shared engine (`src/engine/`) and translator (`src/translator/`).
//! Main parts, in order: JNI naming, system-call handlers, and Android-only runtime modules.

pub mod jni_names;
pub mod system_calls;

#[cfg(target_os = "android")]
pub mod app;
#[cfg(target_os = "android")]
pub mod natives;
#[cfg(target_os = "android")]
pub mod performance_hint;
#[cfg(target_os = "android")]
pub mod sound_preload;
