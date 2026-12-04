//! Game Bridge's iPhone layer: loads 64-bit and 32-bit Apple programs and stands in for iOS.
//!
//! Used by `ios/src/main.rs` (PC runner), the Android phone app (via `loader::android` JNI
//! entries), and unit tests. Organizes the layer into `loader`, `apple_objects`, `apple_system`,
//! `apple` (feature-grouped frameworks), and `guest32`.
//!
//! Main parts, in order: crate lint allowance for function-pointer table casts, canonical
//! feature modules, and temporary path aliases kept while `guest32/` finishes migrating.

// Stand-ins are registered by address, so functions are turned into numbers on purpose.
#![allow(unknown_lints, function_casts_as_integer)]

pub mod loader;

#[cfg(target_arch = "aarch64")]
pub mod apple;
#[cfg(target_arch = "aarch64")]
pub mod apple_objects;
#[cfg(target_arch = "aarch64")]
pub mod apple_system;
#[cfg(target_arch = "aarch64")]
pub mod guest32;

// Temporary aliases kept while `guest32/` and remaining callers migrate off legacy paths.
#[cfg(target_arch = "aarch64")]
pub use apple_objects as objc;
#[cfg(target_arch = "aarch64")]
pub use apple_system as libsystem;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
pub use loader::android;
#[cfg(any(test, all(target_arch = "aarch64", target_os = "android")))]
pub use loader::java_text;
#[cfg(target_arch = "aarch64")]
pub use loader::{cxx, output, run, symbols, trap, varargs};
pub use loader::{macho, report};

/// Temporary `crate::fw` compatibility re-exports kept until `guest32/` migrates.
#[cfg(target_arch = "aarch64")]
pub mod fw {
    pub use crate::apple::audio::audio_file as audiofile;
    pub use crate::apple::audio::audio_queue as audioqueue;
    pub use crate::apple::audio::extended_audio_file as extaudiofile;
    pub use crate::apple::audio::{openal, resample, sound};
    pub use crate::apple::core_data::core_foundation as cfbridge;
    pub use crate::apple::core_data::run_loop as runloop;
    pub use crate::apple::core_data::security_key as seckey;
    pub use crate::apple::core_data::{
        attributed, changes, coalesced, collections, crypto, data, dates, exception, files, foundation, invocation,
        json, keychain, locks, numbers, operations, plist, predicate, progress, regex, scanner, sqlite, string,
        workers, xml,
    };
    pub use crate::apple::graphics::drawing as graphics;
    pub use crate::apple::graphics::opengl as gl;
    pub use crate::apple::graphics::{
        animation, bezier, eagl, frame_slots, geometry, layers, pictures, png, pvrtc, texture_cache, vsync,
    };
    pub use crate::apple::media::core_video as corevideo;
    pub use crate::apple::media::video_assets as avasset;
    pub use crate::apple::media::{media, photos, web};
    pub use crate::apple::register;
    pub use crate::apple::screens::views as uikit;
    pub use crate::apple::screens::{controls, gestures, nib, pickers, storyboard, tables, touch, typing};
    pub use crate::apple::services::contacts as addressbook;
    pub use crate::apple::services::extras as misc;
    pub use crate::apple::services::game_center as gamekit;
    pub use crate::apple::services::small_classes as smallclasses;
    pub use crate::apple::services::store_kit as storekit;
    pub use crate::apple::services::{app, paths, services, system, unavailable};
    pub use crate::apple::shared::{counted, object};
}
