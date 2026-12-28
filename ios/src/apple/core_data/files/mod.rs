//! Foundation file management (`NSFileManager`), file handles (`NSFileHandle`), and `NSLocale`.
//!
//! Used by `crate::apple::register` at startup so games can inspect or edit files, stream open
//! descriptors, and query locale identifiers, currencies, and display names.
//!
//! Uses `crate::loader::symbols::Registry` and delegates class registration to job submodules.
//!
//! Main parts, in order: submodule declarations (`file_handle`, `file_manager`, `locale`),
//! companion unit tests (`files_tests`), and `register`.

mod canonical_codes;
mod directory_enumerator;
mod file_errors;
pub(crate) mod file_facts;
mod file_handle;
mod file_manager;
mod file_manager_extras;
pub(crate) mod locale;
mod locale_identifiers;
mod locale_properties;
mod replacing;
mod standard_folders;
mod stream_events;
mod streams;

#[cfg(feature = "own_tests")]
mod files_tests;
#[cfg(feature = "own_tests")]
mod streams_tests;

pub(crate) use file_errors::save_atomically;
pub(super) use file_errors::save_with_options;
pub(in crate::apple::core_data) use file_errors::{encoding_error, save};
pub(crate) use file_errors::{file_error, give, Doing};

use crate::loader::symbols::Registry;

/// Registers `NSFileManager`, `NSFileHandle`, `NSLocale`, `NSStream`, and file attribute constants.
pub fn register(registry: &mut Registry) {
    directory_enumerator::register();
    file_manager::register(registry);
    file_handle::register();
    locale::register();
    streams::register();
}
