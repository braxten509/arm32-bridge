//! Shared 32-bit program runner used by both Android and 32-bit iPhone games.
//!
//! Used by the crate root (`src/lib.rs`), the translator (`src/translator/`),
//! the Android bridge (`src/android/`), and the 32-bit iPhone host (`src/iphone_32bit/`).
//!
//! Main parts, in order: Apple's error numbers, ELF loader, logging, guest memory map, the lasting list
//! of missing functions, and execution runtime. Without the `translator` feature only the error
//! numbers, the logging and the list remain, for the 64-bit iPhone engine.

pub mod apple_error_numbers;
#[cfg(feature = "translator")]
pub mod elf;
#[cfg(feature = "translator")]
pub mod elf_modern;
#[cfg(feature = "translator")]
mod elf_relocations;
pub mod log;
#[cfg(feature = "translator")]
pub mod memory;
pub mod missing_list;
#[cfg(feature = "translator")]
pub mod runtime;
#[cfg(feature = "translator")]
pub mod virtual_memory;
#[cfg(feature = "translator")]
pub mod write_watch;
