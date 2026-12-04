//! Game Bridge's iPhone layer: loads 64-bit and 32-bit Apple programs and stands in for iOS.
//!
//! Used by `ios/src/main.rs` (PC runner), the Android phone app (via `loader::android` JNI
//! entries), and unit tests. Organizes the layer into `loader`, `apple_objects`, `apple_system`,
//! `apple` (shared and migrated frameworks), `fw`, and `guest32`.
//!
//! Main parts, in order: crate lint allowance for function-pointer table casts, canonical
//! feature modules, and temporary path aliases kept while `fw/` and `guest32/` migrate.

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
pub mod fw;
#[cfg(target_arch = "aarch64")]
pub mod guest32;

// Temporary aliases kept while `fw/` and `guest32/` migrate to the plain-English module names.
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
