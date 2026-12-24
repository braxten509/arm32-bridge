//! Apple program loader, symbol registry, missing-function trap, Android screen link, and runner.
//!
//! Used by `ios/src/lib.rs`, `ios/src/main.rs`, `ios/src/apple_objects/`, `ios/src/apple_system/`,
//! `ios/src/apple/`, and `ios/src/iphone_32bit/`. Re-exports `load::*` at `crate::loader::*` so
//! existing callers of the loader keep working without path churn.
//!
//! Main parts, in order: cross-platform Mach-O parser and logger (`macho`, `report`, `crash`),
//! ARM64 loader and runtime glue (`load`, `linked_sdk`, `symbols`, `trap`, `run`, `output`,
//! `varargs`, `cxx`, `cxx_newer`),
//! and Android bridge helpers (`android`, `java_text`).

pub mod crash;
pub mod macho;
pub mod report;

#[cfg(target_arch = "aarch64")]
pub mod cxx;
#[cfg(target_arch = "aarch64")]
mod cxx_newer;
#[cfg(target_arch = "aarch64")]
mod cxx_newer_fallbacks;
#[cfg(target_arch = "aarch64")]
pub mod linked_sdk;
#[cfg(target_arch = "aarch64")]
pub mod load;
#[cfg(target_arch = "aarch64")]
pub mod output;
#[cfg(target_arch = "aarch64")]
pub mod run;
#[cfg(target_arch = "aarch64")]
pub mod symbols;
#[cfg(target_arch = "aarch64")]
pub mod trap;
#[cfg(target_arch = "aarch64")]
pub mod varargs;

#[cfg(all(target_arch = "aarch64", target_os = "android"))]
pub mod android;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
pub mod android_http;
#[cfg(any(test, all(target_arch = "aarch64", target_os = "android")))]
pub mod java_text;

#[cfg(target_arch = "aarch64")]
pub use load::*;
