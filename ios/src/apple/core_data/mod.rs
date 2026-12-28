//! Foundation text with looks and pictures, Accelerate and Core ML, on top of the base part's Foundation.
//!
//! Used by every higher Apple framework (`screens`, `graphics`, `audio`, `media`, `services`). The rest of
//! this folder is in the base part (`ios/src/base.rs`), whose modules are named here again.
//!
//! Main parts, in order: the base part's modules, then text with looks, Accelerate and Core ML.

pub use gamebridge_base::apple::core_data::*;

pub mod accelerate;
#[cfg(feature = "own_tests")]
mod accelerate_tests;
pub mod attributed;
mod attributed_archives;
mod attributed_backing;
mod attributed_documents;
mod attributed_runs;
mod attributed_saving;
pub mod core_ml;
mod rich_text;
mod text_attachment;
mod text_storage;

/// The strings of CoreFoundation that carry looks.
pub mod core_foundation {
    pub use gamebridge_base::apple::core_data::core_foundation::*;

    pub mod attributed_strings;
}
