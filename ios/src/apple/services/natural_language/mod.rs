//! Natural Language framework (`NL*`) and Foundation's `NSLinguisticTagger`.
//!
//! Used by `crate::apple::register` and Swift's `NaturalLanguage` overlay. Uses
//! `crate::apple::core_data::{collections, plist, string}`, `crate::apple::shared::{counted,
//! object, properties, type_ids}`, `crate::apple_objects::runtime`, and `unicode_script`.
//!
//! Main parts, in order: submodules, shared `TextRange` and block helpers, and `register`.

mod contextual;
mod embeddings;
mod engine;
mod language_rules;
mod linguistic_tagger;
mod models;
mod recognizer;
mod tagger;
mod tokenizer;

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;

pub(super) const NOT_FOUND: usize = usize::MAX;

/// Binary-compatible `NSRange` for Objective-C method and block ABI calls.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TextRange {
    pub(super) location: usize,
    pub(super) length: usize,
}

impl TextRange {
    /// Creates an empty range with `location == NSNotFound`.
    pub(super) const fn not_found() -> Self {
        Self {
            location: NOT_FOUND,
            length: 0,
        }
    }

    /// Returns the exclusive UTF-16 end offset, saturating on overflow.
    pub(super) const fn end(self) -> usize {
        self.location.saturating_add(self.length)
    }
}

/// Registers every Natural Language class and `NSLinguisticTagger`.
pub fn register() {
    tokenizer::register();
    tagger::register();
    linguistic_tagger::register();
    recognizer::register();
    models::register();
    embeddings::register();
    contextual::register();
}

/// Resolves an `NSURL` to its file path string, if non-nil.
pub(super) fn url_path(url: Id) -> Option<String> {
    if url == 0 {
        return None;
    }
    let path = crate::apple_objects::runtime::send(url, "path", &[]);
    if path == 0 {
        None
    } else {
        Some(string::get(path))
    }
}

/// Writes an `NLNaturalLanguageErrorDomain` `NSError` into `error_out` when non-null.
pub(super) fn write_error(error_out: *mut Id, code: isize, message: &str) {
    write_domain_error(error_out, "NLNaturalLanguageErrorDomain", code, message);
}

/// Writes an `NSError` in `domain` into `error_out` when non-null.
pub(super) fn write_domain_error(error_out: *mut Id, domain: &str, code: isize, message: &str) {
    if error_out.is_null() {
        return;
    }
    let info = counted::autorelease(crate::apple::core_data::collections::dictionary_from(&[(
        autoreleased_string("NSLocalizedDescription"),
        autoreleased_string(message),
    )]));
    let error = crate::apple_objects::runtime::send(
        crate::apple_objects::runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[autoreleased_string(domain), code as usize, info],
    );
    unsafe { *error_out = error };
}

/// Returns an autoreleased `NSString` for `words`.
pub(super) fn autoreleased_string(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

/// Returns the invoke function pointer from an Objective-C block, or `0` when null.
pub(super) unsafe fn block_invoke_pointer(block: usize) -> usize {
    if block == 0 {
        return 0;
    }
    (*(block as *const BlockHeader)).invoke
}
