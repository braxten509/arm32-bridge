//! URL percent-escaping and unescaping for `NSString` and `CFURL`.
//!
//! Used by `super::register` to install percent-encoding methods on `NSString` and register the
//! legacy `CFURLCreateStringBy*PercentEscapes*` C functions. Uses `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, `crate::apple::core_data::string`, and `crate::loader::symbols`.
//!
//! Main parts, in order: legal-URL constant, `register`, Objective-C and CoreFoundation handlers,
//! and private byte-level percent escaping helpers.

use crate::apple::core_data::string;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::Registry;

/// Characters Apple's old escaping leaves alone besides letters and digits.
const LEGAL_URL: &str = "!$&'()*+,/:;=?@";
const HEX_RADIX: u32 = 16;

/// Registers `NSString` percent-escape methods and CoreFoundation URL escape functions.
pub(super) fn register(registry: &mut Registry) {
    let ns_string = runtime::class_named("NSString");
    methods(
        ns_string,
        &[
            (
                "stringByAddingPercentEscapesUsingEncoding:",
                adding_percent_escapes as usize,
            ),
            (
                "stringByReplacingPercentEscapesUsingEncoding:",
                replacing_percent_escapes as usize,
            ),
            ("stringByRemovingPercentEncoding", removing_percent_encoding as usize),
        ],
    );
    registry.function(
        "CFURLCreateStringByAddingPercentEscapes",
        cf_adding_percent_escapes as usize,
    );
    registry.function(
        "CFURLCreateStringByReplacingPercentEscapesUsingEncoding",
        cf_replacing_percent_escapes as usize,
    );
}

fn escape(text: &str, keep: &str) -> String {
    let mut output = String::new();
    for byte in text.bytes() {
        let character = byte as char;
        if character.is_ascii_alphanumeric() || "-._~".contains(character) || keep.contains(character) {
            output.push(character);
        } else {
            output += &format!("%{byte:02X}");
        }
    }
    output
}

/// Undoes percent escapes; `None` when a `%` starts no escape.
pub(super) fn plain_bytes(text: &str) -> Option<Vec<u8>> {
    let digit = |byte: Option<&u8>| (*byte? as char).to_digit(HEX_RADIX);
    let bytes = text.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let (high, low) = (digit(bytes.get(i + 1))?, digit(bytes.get(i + 2))?);
            output.push((high * HEX_RADIX + low) as u8);
            i += 3;
        } else {
            output.push(bytes[i]);
            i += 1;
        }
    }
    Some(output)
}

/// Undoes percent escapes; `None` for a broken one, or when the bytes aren't UTF-8.
fn unescape(text: &str) -> Option<String> {
    String::from_utf8(plain_bytes(text)?).ok()
}

/// The unescaped text as an `NSString`, or nil for a broken escape.
fn unescaped(text: Id) -> Id {
    unescape(&string::get(text)).map_or(0, |plain| string::make(&plain))
}

extern "C" fn adding_percent_escapes(this: Id, _selector: Sel, _encoding: usize) -> Id {
    string::make(&escape(&string::get(this), LEGAL_URL))
}

extern "C" fn replacing_percent_escapes(this: Id, _selector: Sel, _encoding: usize) -> Id {
    unescaped(this)
}

extern "C" fn removing_percent_encoding(this: Id, _selector: Sel) -> Id {
    unescaped(this)
}

/// Implements `CFURLCreateStringByAddingPercentEscapes(allocator, text, leave, add, encoding)`.
extern "C" fn cf_adding_percent_escapes(_allocator: usize, text: Id, leave: Id, add: Id, _encoding: u32) -> Id {
    let leave = if leave == 0 { String::new() } else { string::get(leave) };
    let add = if add == 0 { String::new() } else { string::get(add) };
    let keep: String = LEGAL_URL
        .chars()
        .chain(leave.chars())
        .filter(|character| !add.contains(*character))
        .collect();
    string::make(&escape(&string::get(text), &keep))
}

/// Implements `CFURLCreateStringByReplacingPercentEscapesUsingEncoding(allocator, text, leave, encoding)`.
extern "C" fn cf_replacing_percent_escapes(_allocator: usize, text: Id, _leave: Id, _encoding: u32) -> Id {
    unescaped(text)
}
