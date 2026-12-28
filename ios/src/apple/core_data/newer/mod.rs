//! What later systems than iOS 6 added to Foundation's classes, by kind.
//!
//! Used by `apple::register`, near the end, so that anything a class already answers stays as it is.
//! Uses its own parts.
//!
//! Main parts, in order: the parts, and `register`.

mod coders;
mod differences;
mod duration_parts;
mod durations;
mod extension_item;
mod file_handles;
mod foundation_collections;
mod foundation_extras;
mod foundation_files_urls;
mod key_values;
mod orthography;
mod pipes;
mod settings;
mod streams;
pub(crate) mod transformers;
mod values;

pub fn register() {
    settings::register();
    values::register();
    file_handles::register();
    key_values::register();
    orthography::register();
    differences::register();
    durations::register();
    pipes::register();
    transformers::register();
    coders::register();
    streams::register();
    foundation_extras::register();
}
