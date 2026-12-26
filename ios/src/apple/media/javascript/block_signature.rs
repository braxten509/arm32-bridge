//! Reading the type signature an Objective-C block carries in its descriptor.
//!
//! Used by `super::block_bridge` to know how each JavaScript argument is converted and passed,
//! and what a block returns, and by `apple_objects::runtime::missing_answers` to give a block an error. Clang writes class names into these signatures, as in
//! `v24@?0@"NSString"8@"JSValue"16`, which decide what object a block receives.
//!
//! Uses `crate::apple_system::mach`.
//!
//! Main parts, in order: block flag constants, signature types, `read_block_signature`, the
//! encoding parser, and its token reader.

use std::ffi::CStr;

use crate::apple_system::mach::{BlockHeader, BLOCK_HAS_COPY_DISPOSE};

const BLOCK_HAS_SIGNATURE: i32 = 1 << 30;
/// Descriptor word holding the signature, without and with copy and dispose helpers.
const SIGNATURE_WORD: usize = 2;
const SIGNATURE_WORD_AFTER_HELPERS: usize = 4;

/// The class a block parameter is declared as.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum ObjectClass {
    Any,
    JavaScriptValue,
    String,
    Number,
    Date,
    Array,
    Dictionary,
    Block,
    Named(String),
}

/// How one parameter or return value is passed.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum ValueKind {
    Void,
    Object(ObjectClass),
    /// A signed integer of this many bits.
    Signed(u32),
    /// An unsigned integer of this many bits.
    Unsigned(u32),
    Bool,
    Float,
    Double,
    Point,
    Size,
    Rect,
    Range,
}

pub(crate) struct BlockSignature {
    pub(crate) return_kind: ValueKind,
    pub(crate) parameters: Vec<ValueKind>,
}

/// The signature of the block at `block`, if its compiler wrote one.
pub(crate) unsafe fn read_block_signature(block: usize) -> Option<BlockSignature> {
    let header = &*(block as *const BlockHeader);
    if header.flags & BLOCK_HAS_SIGNATURE == 0 || header.descriptor.is_null() {
        return None;
    }
    let descriptor_words = header.descriptor as *const usize;
    let signature_index = if header.flags & BLOCK_HAS_COPY_DISPOSE != 0 {
        SIGNATURE_WORD_AFTER_HELPERS
    } else {
        SIGNATURE_WORD
    };
    let signature_pointer = *descriptor_words.add(signature_index) as *const std::ffi::c_char;
    if signature_pointer.is_null() {
        return None;
    }
    parse_block_encoding(CStr::from_ptr(signature_pointer).to_bytes())
}

fn parse_block_encoding(encoding: &[u8]) -> Option<BlockSignature> {
    let mut cursor = 0;
    let return_kind = next_kind(encoding, &mut cursor)?;
    // The first parameter is the block itself.
    let _ = next_kind(encoding, &mut cursor);
    let parameters = std::iter::from_fn(|| next_kind(encoding, &mut cursor)).collect();
    Some(BlockSignature {
        return_kind,
        parameters,
    })
}

fn next_kind(bytes: &[u8], cursor: &mut usize) -> Option<ValueKind> {
    // Skip frame offsets and type qualifiers.
    while bytes
        .get(*cursor)
        .is_some_and(|&byte| byte.is_ascii_digit() || b"rnNoORV+".contains(&byte))
    {
        *cursor += 1;
    }
    let byte = *bytes.get(*cursor)?;
    *cursor += 1;
    Some(match byte {
        b'v' => ValueKind::Void,
        b'@' => ValueKind::Object(object_class(bytes, cursor)),
        b'#' => ValueKind::Object(ObjectClass::Any),
        b'B' => ValueKind::Bool,
        b'f' => ValueKind::Float,
        b'd' => ValueKind::Double,
        b'c' => ValueKind::Signed(8),
        b's' => ValueKind::Signed(16),
        b'i' => ValueKind::Signed(32),
        b'l' | b'q' => ValueKind::Signed(64),
        b'C' => ValueKind::Unsigned(8),
        b'S' => ValueKind::Unsigned(16),
        b'I' => ValueKind::Unsigned(32),
        b'L' | b'Q' => ValueKind::Unsigned(64),
        b'{' => structure_kind(&bytes[*cursor..], skip_group(bytes, cursor, b'{', b'}')),
        b'(' => {
            skip_group(bytes, cursor, b'(', b')');
            ValueKind::Unsigned(64)
        }
        b'[' => {
            skip_group(bytes, cursor, b'[', b']');
            ValueKind::Unsigned(64)
        }
        b'^' => {
            let _ = next_kind(bytes, cursor);
            ValueKind::Unsigned(64)
        }
        _ => ValueKind::Unsigned(64),
    })
}

/// Reads what may follow `@`: `?` with an optional block signature, or a quoted class name.
fn object_class(bytes: &[u8], cursor: &mut usize) -> ObjectClass {
    match bytes.get(*cursor) {
        Some(b'?') => {
            *cursor += 1;
            if bytes.get(*cursor) == Some(&b'<') {
                *cursor += 1;
                skip_group(bytes, cursor, b'<', b'>');
            }
            ObjectClass::Block
        }
        Some(b'"') => {
            let start = *cursor + 1;
            let end = bytes[start..]
                .iter()
                .position(|&byte| byte == b'"')
                .map_or(bytes.len(), |offset| start + offset);
            *cursor = (end + 1).min(bytes.len());
            named_class(&String::from_utf8_lossy(&bytes[start..end]))
        }
        _ => ObjectClass::Any,
    }
}

fn named_class(quoted: &str) -> ObjectClass {
    // `NSArray<NSCopying>` names the class before the protocols; `<NSCopying>` names none.
    match quoted.split('<').next().unwrap_or_default() {
        "" => ObjectClass::Any,
        "JSValue" => ObjectClass::JavaScriptValue,
        "NSString" => ObjectClass::String,
        "NSNumber" => ObjectClass::Number,
        "NSDate" => ObjectClass::Date,
        "NSArray" => ObjectClass::Array,
        "NSDictionary" => ObjectClass::Dictionary,
        other => ObjectClass::Named(other.to_string()),
    }
}

/// Moves past a bracketed group whose opening byte was just read; returns the group's length.
fn skip_group(bytes: &[u8], cursor: &mut usize, open: u8, close: u8) -> usize {
    let start = *cursor;
    let mut depth = 1usize;
    while *cursor < bytes.len() && depth > 0 {
        if bytes[*cursor] == open {
            depth += 1;
        } else if bytes[*cursor] == close {
            depth -= 1;
        }
        *cursor += 1;
    }
    *cursor - start
}

fn structure_kind(rest: &[u8], length: usize) -> ValueKind {
    let body = &rest[..length];
    let name = body
        .split(|&byte| byte == b'=' || byte == b'}')
        .next()
        .unwrap_or_default();
    match name {
        b"CGPoint" => ValueKind::Point,
        b"CGSize" => ValueKind::Size,
        b"CGRect" => ValueKind::Rect,
        b"_NSRange" => ValueKind::Range,
        _ => ValueKind::Unsigned(64),
    }
}
