//! Apple Foundation and CoreFoundation data types, collections, files, run loop, and security.
//!
//! Used by `fw::register` and every higher Apple framework (`screens`, `graphics`, `audio`,
//! `media`, `services`). Uses `apple::shared`, `apple_objects`, `apple_system`, and `loader`.
//!
//! Main parts, in order: text (with `NSTextStorage` and attachments) and collections, dates/numbers/data formats,
//! run loop and async primitives, and predicates/CoreFoundation/files/security modules.

pub mod accelerate;
#[cfg(feature = "own_tests")]
mod accelerate_tests;
pub(crate) mod adaptive_image_glyph;
mod adaptive_image_heic;
pub mod attributed;
mod attributed_archives;
mod attributed_backing;
mod attributed_documents;
mod attributed_runs;
mod attributed_saving;
pub mod bzip2;
pub mod changes;
pub mod coalesced;
pub mod collections;
pub mod core_foundation;
pub mod core_ml;
pub mod crypto;
pub mod data;
pub mod dates;
pub mod exception;
mod file_wrapper;
pub mod files;
pub mod foundation;
mod grammar;
mod html_text;
pub mod invocation;
pub mod json;
mod json_reader;
pub mod keychain;
mod keychain_file;
pub(crate) mod keychain_keys;
pub(crate) mod language_data;
pub mod locks;
pub mod newer;
pub mod numbers;
pub mod operations;
pub(crate) mod packed_integers;
mod paragraphs;
pub mod plist;
pub mod predicate;
pub mod progress;
pub mod regex;
mod rich_text;
pub mod run_loop;
pub mod saved_objects;
pub mod scanner;
pub mod security;
pub mod security_key;
pub mod sqlite;
mod sqlite_words;
pub mod string;
pub mod system_version;
mod text_attachment;
pub(crate) mod text_encodings;
pub(super) mod text_rules;
mod text_storage;
pub mod unicode;
mod unicode_calls;
mod unicode_domain_checks;
mod unicode_domain_names;
pub mod workers;
pub(crate) mod xml;
pub mod xml_library;
pub mod xml_parser;

pub(super) use grammar::register as register_grammar;
