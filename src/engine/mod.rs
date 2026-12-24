//! Shared 32-bit program runner used by both Android and 32-bit iPhone games.
//!
//! Used by the crate root (`src/lib.rs`), the translator (`src/translator/`),
//! the Android bridge (`src/android/`), and the 32-bit iPhone host (`src/iphone_32bit/`).
//! Main parts, in order: ELF loader, logging, guest memory map, the lasting list of missing functions,
//! and execution runtime.

pub mod elf;
pub mod elf_modern;
mod elf_relocations;
pub mod log;
pub mod memory;
pub mod missing_list;
pub mod runtime;
pub mod virtual_memory;
pub mod write_watch;
