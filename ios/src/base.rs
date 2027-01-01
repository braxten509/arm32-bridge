//! The base part of the iPhone layer: the loader, Apple's objects and system calls, and Foundation.
//!
//! Everything else is built on top of this part, and it calls upwards only through `doors::base`. So a
//! change in a higher part (`ios/src/lib.rs`) never builds this one again. Built by `ios/parts/base/`.
//!
//! Main parts, in order: `loader`, `own_tests`, `doors`, `apple_objects`, `apple_system` and the lowest of
//! Apple's libraries.

// Stand-ins are registered by address, so functions are turned into numbers on purpose.
#![allow(unknown_lints, function_casts_as_integer)]

#[cfg(feature = "own_tests")]
#[macro_use]
extern crate gamebridge_own_test;

/// Loads Apple's programs and keeps the list of stand-ins they are linked against.
pub mod loader {
    pub mod address_names;
    pub mod binding;
    pub mod byte_reader;
    pub mod chained_fixups;
    pub mod crash;
    pub mod cxx;
    pub mod cxx_newer;
    pub mod cxx_newer_fallbacks;
    pub mod export_trie;
    pub mod images;
    pub mod keep_registers;
    pub mod library_search;
    pub mod linked_sdk;
    pub mod load;
    pub mod macho;
    pub mod macho_checks;
    pub mod mapping;
    pub mod missing_answers;
    pub mod opcode_fixups;
    pub mod output;
    pub mod program_loader_image;
    pub mod report;
    pub mod run;
    pub mod start_up;
    pub mod swift_addresses;
    pub mod swift_libraries;
    pub mod symbols;
    pub mod system_symbols;
    pub mod thread_storage_reads;
    pub mod thread_variables;
    pub mod trap;
    pub mod varargs;
    pub mod waiting;

    pub use load::*;
    pub use swift_libraries::{is_our_swift, layer_over};
}

pub mod own_tests;

pub mod doors;

pub mod apple_objects;
pub mod apple_system;

/// The lowest of Apple's libraries.
pub mod apple {
    pub mod shared;

    /// Foundation and CoreFoundation, but for text with looks and pictures.
    pub mod core_data {
        pub mod adaptive_image_glyph;
        pub mod adaptive_image_heic;
        pub mod bzip2;
        pub mod changes;
        pub mod coalesced;
        pub mod collections;
        pub mod core_foundation;
        pub mod crypto;
        pub mod data;
        pub mod dates;
        pub mod engine_settings;
        pub mod exception;
        pub mod file_wrapper;
        pub mod files;
        pub mod foundation;
        pub mod grammar;
        pub mod html_text;
        pub mod invocation;
        pub mod json;
        pub mod json_reader;
        pub mod keychain;
        pub mod keychain_changes;
        pub mod keychain_file;
        pub mod keychain_keys;
        pub mod keychain_sealed;
        pub mod language_data;
        pub mod locks;
        pub mod newer;
        pub mod numbers;
        pub mod operations;
        pub mod packed_integers;
        pub mod paragraphs;
        pub mod plist;
        pub mod predicate;
        pub mod progress;
        pub mod regex;
        pub mod run_loop;
        pub mod saved_objects;
        pub mod scanner;
        pub mod security;
        pub mod security_key;
        pub mod sqlite;
        pub mod sqlite_words;
        pub mod string;
        pub mod system_version;
        pub mod text_encodings;
        pub mod text_rules;
        pub mod told_version;
        pub mod unicode;
        pub mod unicode_calendar;
        pub mod unicode_calls;
        pub mod unicode_collation;
        pub mod unicode_collation_elements;
        pub mod unicode_converter_stream;
        pub mod unicode_converters;
        pub mod unicode_dates;
        pub mod unicode_domain_checks;
        pub mod unicode_domain_names;
        pub mod unicode_locale_helpers;
        pub mod unicode_numbers;
        pub mod unicode_plurals;
        pub mod unicode_resources;
        pub mod unicode_search;
        pub mod unicode_time_zones;
        pub mod workers;
        pub mod xml;
        pub mod xml_library;
        pub mod xml_parser;

        pub use grammar::register as register_grammar;
    }

    /// The services every part needs.
    pub mod services {
        pub mod background_tasks;
        pub mod connectivity;
        pub mod extras;
        pub mod file_kinds;
        pub mod haptics;
        pub mod paths;
        pub mod phone_services;
        pub mod small_classes;
        pub mod system;
        pub mod transaction_hooks;
        pub mod zone_folder;

        pub mod everyday {
            pub mod relative_date_formatter;
        }

        pub mod network {
            pub mod support;
        }
    }

    pub mod graphics {
        pub mod geometry;
        pub mod vsync;
    }

    pub mod media {
        pub mod core_video {
            pub mod time;
            pub use time::*;
        }

        pub mod javascript {
            pub mod block_signature;
        }
    }
}
