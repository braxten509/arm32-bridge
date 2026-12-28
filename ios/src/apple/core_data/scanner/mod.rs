//! `NSCharacterSet`, `NSMutableCharacterSet`, `NSScanner`, and character-set `NSString` methods.
//!
//! Used by `crate::apple::register` to register character sets and text scanners, and by
//! `core_data::string` (via `set` and `trim`) to trim strings against character sets.
//!
//! Uses `super::{collections, data, numbers, string}`, `crate::apple::shared::{counted, object}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations, public re-exports, and `register`.

mod character_set;
mod sets;
mod string_methods;
mod text_scanner;

#[cfg(feature = "own_tests")]
mod scanner_tests;

use crate::loader::symbols::Registry;

pub use character_set::set;
pub use sets::{trim, Builtin, Set};
pub use text_scanner::Scanner;

/// Registers `NSCharacterSet`, `NSMutableCharacterSet`, `NSScanner`, and `NSString` set helpers.
pub fn register(_registry: &mut Registry) {
    character_set::register();
    string_methods::register();
    text_scanner::register();
}
