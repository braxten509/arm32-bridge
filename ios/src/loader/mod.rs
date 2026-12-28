//! Apple program loader, symbol registry, missing-function trap, Android screen link, and runner.
//!
//! Used by `ios/src/lib.rs`, `ios/src/main.rs`, `ios/src/apple_objects/`, `ios/src/apple_system/`,
//! `ios/src/apple/`, and `ios/src/iphone_32bit/`. Re-exports `load::*` at `crate::loader::*` so
//! existing callers of the loader keep working without path churn.
//!
//! Main parts, in order: the cross-platform Mach-O reader and logger (`macho`,
//! `macho_checks`, `byte_reader`, `opcode_fixups`, `chained_fixups`, `export_trie`,
//! `report`, `crash`).
//!
//! Then the ARM64 loader (`load`, `linked_sdk`, `images`, `library_search`, `swift_libraries`,
//! `swift_addresses`, `mapping`, `binding`, `system_symbols`, `start_up`, `program_loader_image`,
//! `thread_storage_reads`, `thread_variables`, `keep_registers`, `address_names`).
//!
//! Last the runtime glue (`symbols`, `trap`, `run`, `translator_link`, `output`, `varargs`, `cxx`,
//! `cxx_newer`), and
//! Android bridge helpers (`android`, `android_controllers`, `android_photos`, `android_pointing`,
//! `android_print`, `android_video`, `java_text`).

mod byte_reader;
mod chained_fixups;
pub mod crash;
pub mod export_trie;
pub mod macho;
mod macho_checks;
mod missing_answers;
mod opcode_fixups;
pub mod pretend_video;
pub mod report;

#[cfg(target_arch = "aarch64")]
mod address_names;
#[cfg(target_arch = "aarch64")]
mod binding;
#[cfg(target_arch = "aarch64")]
pub mod cxx;
#[cfg(target_arch = "aarch64")]
mod cxx_newer;
#[cfg(target_arch = "aarch64")]
mod cxx_newer_fallbacks;
#[cfg(target_arch = "aarch64")]
pub mod images;
#[cfg(target_arch = "aarch64")]
mod keep_registers;
#[cfg(target_arch = "aarch64")]
mod library_search;
#[cfg(target_arch = "aarch64")]
pub mod linked_sdk;
#[cfg(target_arch = "aarch64")]
pub mod load;
#[cfg(target_arch = "aarch64")]
mod mapping;
#[cfg(target_arch = "aarch64")]
pub mod output;
#[cfg(target_arch = "aarch64")]
pub(crate) mod program_loader_image;
#[cfg(target_arch = "aarch64")]
pub mod run;
#[cfg(target_arch = "aarch64")]
pub mod start_up;
#[cfg(target_arch = "aarch64")]
mod swift_addresses;
#[cfg(target_arch = "aarch64")]
mod swift_libraries;
#[cfg(target_arch = "aarch64")]
pub(crate) use swift_libraries::{is_our_swift, layer_over};
#[cfg(target_arch = "aarch64")]
pub mod symbols;
#[cfg(target_arch = "aarch64")]
pub mod system_symbols;
#[cfg(target_arch = "aarch64")]
mod thread_storage_reads;
#[cfg(target_arch = "aarch64")]
pub mod thread_variables;
#[cfg(target_arch = "aarch64")]
pub(crate) mod translator_link;
#[cfg(target_arch = "aarch64")]
pub mod trap;
#[cfg(target_arch = "aarch64")]
pub mod varargs;

#[cfg(all(target_arch = "aarch64", target_os = "android"))]
pub mod android;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_controllers;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
pub mod android_http;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
pub(crate) mod android_photos;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_pointing;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_print;
#[cfg(all(target_arch = "aarch64", target_os = "android"))]
mod android_video;
#[cfg(any(feature = "own_tests", all(target_arch = "aarch64", target_os = "android")))]
pub mod java_text;

#[cfg(target_arch = "aarch64")]
pub use load::*;
