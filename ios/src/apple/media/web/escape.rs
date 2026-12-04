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
const LEGAL_URL: &str = "!$&'()*+,/:;=?@#[]";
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

fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let digit = |byte: u8| (byte as char).to_digit(HEX_RADIX);
            if let (Some(high), Some(low)) = (digit(bytes[i + 1]), digit(bytes[i + 2])) {
                output.push((high * HEX_RADIX + low) as u8);
                i += 3;
                continue;
            }
        }
        output.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

extern "C" fn adding_percent_escapes(this: Id, _selector: Sel, _encoding: usize) -> Id {
    string::make(&escape(&string::get(this), LEGAL_URL))
}

extern "C" fn replacing_percent_escapes(this: Id, _selector: Sel, _encoding: usize) -> Id {
    string::make(&unescape(&string::get(this)))
}

extern "C" fn removing_percent_encoding(this: Id, _selector: Sel) -> Id {
    string::make(&unescape(&string::get(this)))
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
    string::make(&unescape(&string::get(text)))
}
