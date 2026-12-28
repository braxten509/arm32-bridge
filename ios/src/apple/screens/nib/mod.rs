//! Apple compiled `.nib` (`NIBArchive`) loader, `UINibDecoder`, connections, and main nib startup.
//!
//! Used by `crate::apple::register` (via `register`), `crate::apple::services::app` (via
//! `load_main_nib`), and `crate::apple::screens::storyboard` through `UINib` Objective-C messages.
//! Uses `crate::apple::core_data`, `crate::apple::graphics`, `crate::apple::screens::controls`,
//! `crate::apple::shared`, `crate::apple_objects`, `crate::apple_system`, and `crate::loader`.
//!
//! Main parts, in order: submodule declarations and companion test modules, public re-exports,
//! `register`, and the shared `log_once` helper.

mod archive;
mod connections;
mod decoder;
mod loader;
mod outlet_collection;
mod placeholders;

#[cfg(feature = "own_tests")]
mod archive_tests;
#[cfg(feature = "own_tests")]
mod bridge_tests;
#[cfg(feature = "own_tests")]
mod decoder_tests;
#[cfg(feature = "own_tests")]
mod loading_tests;
#[cfg(feature = "own_tests")]
mod test_support;

use std::collections::HashSet;
use std::sync::Mutex;

use crate::apple_objects::runtime::{self, Class};
use crate::loader::symbols::Registry;

pub use archive::{parse, struct_fields, Archive, ArchiveClass, ArchiveObject, Value};
pub(in crate::apple::screens) use decoder::with_creator;
pub use loader::{load_main_nib, load_main_nib_from, main_nib_name};

/// Resolves a class swap, including game classes already mirrored into the runtime.
pub(crate) fn swapped_class<'name>(names: impl IntoIterator<Item = &'name str>) -> Option<(&'name str, Class)> {
    names
        .into_iter()
        .find_map(|name| runtime::existing_class(name, false).map(|class| (name, class)))
}

/// Registers `UINibDecoder`, connection and placeholder runtime classes, `UINib`, and bundle loading.
pub fn register(_registry: &mut Registry) {
    decoder::register();
    connections::register();
    outlet_collection::register();
    placeholders::register();
    loader::register();
}

/// Logs `text` at most once per process to avoid flooding repeated nib diagnostics.
pub(super) fn log_once(text: String) {
    static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    if SEEN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(text.clone())
    {
        crate::log!("{text}");
    }
}
