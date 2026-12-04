//! Foundation file management (`NSFileManager`), file handles (`NSFileHandle`), and `NSLocale`.
//!
//! Used by `crate::apple::register` at startup so games can inspect or edit files, stream open
//! descriptors, and query locale identifiers, currencies, and display names.
//!
//! Uses `crate::loader::symbols::Registry` and delegates class registration to job submodules.
//!
//! Main parts, in order: submodule declarations (`file_handle`, `file_manager`, `locale`),
//! companion unit tests (`files_tests`), and `register`.

mod file_handle;
mod file_manager;
mod locale;

#[cfg(test)]
mod files_tests;

use crate::loader::symbols::Registry;

/// Registers `NSFileManager`, `NSFileHandle`, `NSLocale`, and file attribute string constants.
pub fn register(registry: &mut Registry) {
    file_manager::register(registry);
    file_handle::register();
    locale::register();
}
