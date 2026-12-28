//! Game Bridge's iPhone layer: loads 64-bit and 32-bit Apple programs and stands in for iOS.
//!
//! Used by `ios/src/main.rs` (PC runner), the Android phone app (via `loader::android` JNI
//! entries), and unit tests. Organizes the layer into `loader`, `apple_objects`, `apple_system`,
//! `apple` (feature-grouped frameworks), and `iphone_32bit`.
//!
//! Main parts, in order: crate lint allowance for function-pointer table casts and the canonical
//! feature modules (`loader`, `own_tests`, `doors`, `open_doors`, `apple`, `apple_objects`, `apple_system`, `iphone_32bit`).

// Stand-ins are registered by address, so functions are turned into numbers on purpose.
#![allow(unknown_lints, function_casts_as_integer)]
// The 64-bit side has helpers only the 32-bit side calls, which the engine for 64-bit games leaves out.
#![cfg_attr(not(feature = "games_32_bit"), allow(dead_code, unused_imports))]

#[cfg(feature = "own_tests")]
#[macro_use]
extern crate gamebridge_own_test;

pub mod loader;
#[cfg(target_arch = "aarch64")]
mod open_doors;
#[cfg(target_arch = "aarch64")]
pub use open_doors::open_doors;

#[cfg(target_arch = "aarch64")]
pub mod apple;
pub use gamebridge_base::{log, own_tests};
#[cfg(target_arch = "aarch64")]
pub use gamebridge_services::{apple_objects, apple_system, doors};
#[cfg(all(target_arch = "aarch64", feature = "games_32_bit"))]
pub mod iphone_32bit;
