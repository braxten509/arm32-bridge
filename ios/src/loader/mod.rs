//! The way into the program and the phone app's side of it, on top of the base part's loader.
//!
//! Used by `ios/src/main.rs` and the phone app. The rest of this folder (the Mach-O reader, the ARM64
//! loader, the list of stand-ins, the log) is in the base part (`ios/src/base.rs`).
//!
//! Main parts, in order: the base part's modules, `start` and `pretend_video`, the 32-bit translator's
//! link, and the Android bridge (`android`, `android_controllers`, `android_home`, `android_microphone`,
//! `android_photos`, `android_pointing`, `android_print`, `android_services`, `android_video`, `android_web`,
//! `android_widgets`, `java_text`).

pub use gamebridge_base::loader::*;

#[cfg(all(target_arch = "aarch64", target_os = "android"))]
pub mod android;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_camera;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_configuration;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_controllers;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_home;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
pub mod android_http;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_java;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_microphone;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
pub(crate) mod android_photos;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_pointing;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_print;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_services;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_video;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_web;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_widgets;
#[cfg(any(feature = "own_tests", all(target_arch = "aarch64", target_os = "android")))]
pub mod java_text;
pub mod pretend_video;
#[cfg(target_arch = "aarch64")]
pub mod start;
#[cfg(target_arch = "aarch64")]
pub(crate) mod translator_link;
