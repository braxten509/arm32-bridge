//! Objective-C type-encoding parser and `NSGetSizeAndAlignment` for ARM64 and ARMv7 layouts.
//!
//! Used by `super::{call, message, signature, register}` and `crate::apple_objects::forward` to
//! compute argument/return sizes, alignments, and homogeneous floating-point aggregates. Uses
//! `crate::loader::symbols::{leak_cstr, Registry}` and `libc`.
//!
//! Main parts, in order: ABI layout constants, `Layout`/`Type`/`Signature` types, public parsing
//! functions, `register`, and private parser and `NSGetSizeAndAlignment` helpers.

use crate::loader::symbols::{leak_cstr, Registry};

const ARM64_POINTER_BYTES: usize = 8;
const ARMV7_POINTER_BYTES: usize = 4;
const ARM64_MAX_ALIGN: usize = 16;
const ARMV7_MAX_ALIGN: usize = 4;
const MAX_HFA_FLOATS: usize = 4;
const TYPE_QUALIFIERS: &[u8] = b"rnNoORVAj";

/// Whose ABI rules a signature's sizes and an invocation's argument bytes follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// 64-bit games and our own host code.
    Arm64,
    /// 32-bit games (values laid out as guest memory holds them).
    Armv7,
}

impl Layout {
    fn pointer_size(self) -> usize {
        match self {
            Layout::Arm64 => ARM64_POINTER_BYTES,
            Layout::Armv7 => ARMV7_POINTER_BYTES,
        }
    }

    /// Largest scalar alignment for this ABI (ARMv7 iOS aligns 8-byte scalars to 4 bytes).
    fn max_align(self) -> usize {
        match self {
            Layout::Arm64 => ARM64_MAX_ALIGN,
            Layout::Armv7 => ARMV7_MAX_ALIGN,
        }
    }
}

/// Parsed Objective-C type layout used for register assignment and struct copying.
#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    pub size: usize,
    pub align: usize,
    /// Plain scalar metadata: `(is_floating_point, is_signed)`.
    pub scalar: Option<(bool, bool)>,
    /// Homogeneous floating-point aggregate leaf info: `(count, element_size)`.
    pub floats: Option<(usize, usize)>,
    pub is_struct: bool,
    pub is_void: bool,
}

impl Type {
    pub(super) fn scalar(size: usize, float: bool, signed: bool) -> Type {
        Type {
            size,
            align: size,
            scalar: Some((float, signed)),
            floats: float.then_some((1, size)),
            is_struct: false,
            is_void: false,
        }
    }

    fn scalar_in(layout: Layout, size: usize, float: bool, signed: bool) -> Type {
        Type {
            align: size.min(layout.max_align()),
            ..Type::scalar(size, float, signed)
        }
    }

    fn pointer(layout: Layout) -> Type {
        Type::scalar(layout.pointer_size(), false, false)
    }

    fn void_type() -> Type {
        Type {
            size: 0,
            align: 1,
            scalar: None,
            floats: None,
            is_struct: false,
            is_void: true,
        }
    }
}

/// A method's parsed types: return type first, then `self`, `_cmd`, and explicit arguments.
pub struct Signature {
    pub text: String,
    pub parts: Vec<(String, Type)>,
    pub layout: Layout,
    pub(super) part_names: Vec<usize>,
}

/// Parses one Objective-C type encoding using ARM64 ABI sizing.
pub fn parse_type(encoding: &[u8], i: &mut usize) -> Type {
    parse_type_in(encoding, i, Layout::Arm64)
}

/// Parses one Objective-C type encoding using `layout`'s sizing rules.
pub fn parse_type_in(encoding: &[u8], i: &mut usize, layout: Layout) -> Type {
    skip_qualifiers(encoding, i);
    let Some(&code) = encoding.get(*i) else {
        return Type::void_type();
    };
    *i += 1;
    match code {
        b'c' => Type::scalar(1, false, true),
        b'C' | b'B' => Type::scalar(1, false, false),
        b's' => Type::scalar(2, false, true),
        b'S' => Type::scalar(2, false, false),
        b'i' | b'l' => Type::scalar(4, false, true),
        b'I' | b'L' => Type::scalar(4, false, false),
        b'q' => Type::scalar_in(layout, 8, false, true),
        b'Q' => Type::scalar_in(layout, 8, false, false),
        b'f' => Type::scalar(4, true, true),
        // `long double` is 64-bit `double` on Apple's ARM targets.
        b'd' | b'D' => Type::scalar_in(layout, 8, true, true),
        b'v' => Type::void_type(),
        b'@' => {
            // `@?` is a block; `@"NSString"` names a class.
            if encoding.get(*i) == Some(&b'?') {
                *i += 1;
            } else if encoding.get(*i) == Some(&b'"') {
                *i += 1;
                while *i < encoding.len() && encoding[*i] != b'"' {
                    *i += 1;
                }
                *i += 1;
            }
            Type::pointer(layout)
        }
        b'#' | b':' | b'*' | b'?' => Type::pointer(layout),
        b'^' => {
            parse_type_in(encoding, i, layout);
            Type::pointer(layout)
        }
        b'b' => {
            let bits = skip_digits(encoding, i);
            Type::scalar_in(layout, if bits > 32 { 8 } else { 4 }, false, false)
        }
        b'[' => {
            let count = skip_digits(encoding, i);
            let element = parse_type_in(encoding, i, layout);
            if encoding.get(*i) == Some(&b']') {
                *i += 1;
            }
            aggregate(vec![element; count.max(1)], false)
        }
        b'{' | b'(' => {
            let close = if code == b'{' { b'}' } else { b')' };
            while *i < encoding.len() && encoding[*i] != b'=' && encoding[*i] != close {
                *i += 1;
            }
            let mut members = Vec::new();
            if encoding.get(*i) == Some(&b'=') {
                *i += 1;
                while *i < encoding.len() && encoding[*i] != close {
                    if encoding[*i] == b'"' {
                        // Skip an inline field name such as `"x"d`.
                        *i += 1;
                        while *i < encoding.len() && encoding[*i] != b'"' {
                            *i += 1;
                        }
                        *i += 1;
                        continue;
                    }
                    members.push(parse_type_in(encoding, i, layout));
                }
            }
            *i += 1;
            aggregate(members, code == b'(')
        }
        _ => {
            crate::log!("type encoding '{}' not known; read as a pointer", code as char);
            Type::pointer(layout)
        }
    }
}

/// Parses a complete Objective-C method type encoding using ARM64 ABI sizing.
pub fn parse_signature(text: &str) -> Signature {
    parse_signature_in(text, Layout::Arm64)
}

/// Parses a complete Objective-C method type encoding using `layout`'s sizing rules.
pub fn parse_signature_in(text: &str, layout: Layout) -> Signature {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut parts = Vec::new();
    while i < bytes.len() {
        let start = i;
        let parsed_type = parse_type_in(bytes, &mut i, layout);
        let part = text[start..i].to_string();
        skip_digits(bytes, &mut i);
        parts.push((part, parsed_type));
    }
    let part_names = parts.iter().map(|(part, _)| leak_cstr(part)).collect();
    Signature {
        text: text.to_string(),
        parts,
        layout,
        part_names,
    }
}

/// Registers `NSGetSizeAndAlignment`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("NSGetSizeAndAlignment", get_size_and_alignment as usize);
}

/// Strips leading Objective-C type qualifiers (`const`, `in`, `out`, `oneway`, etc.).
pub(super) fn bare_type(part: &str) -> &str {
    part.trim_start_matches(|character| "rnNoORVAj".contains(character))
}

fn skip_qualifiers(encoding: &[u8], i: &mut usize) {
    while *i < encoding.len() && TYPE_QUALIFIERS.contains(&encoding[*i]) {
        *i += 1;
    }
}

fn skip_digits(encoding: &[u8], i: &mut usize) -> usize {
    let start = *i;
    while *i < encoding.len() && (encoding[*i].is_ascii_digit() || encoding[*i] == b'-') {
        *i += 1;
    }
    std::str::from_utf8(&encoding[start..*i])
        .ok()
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(0)
}

fn aggregate(members: Vec<Type>, is_union: bool) -> Type {
    let mut size = 0;
    let mut align = 1;
    let mut float_size = None;
    let mut float_count = 0;
    let mut all_float = !members.is_empty();
    for member in &members {
        align = align.max(member.align);
        if is_union {
            size = size.max(member.size);
        } else {
            size = (size + member.align - 1) / member.align * member.align + member.size;
        }
        match member.floats {
            Some((count, each)) if float_size.is_none() || float_size == Some(each) => {
                float_size = Some(each);
                float_count = if is_union {
                    float_count.max(count)
                } else {
                    float_count + count
                };
            }
            _ => all_float = false,
        }
    }
    let size = (size + align - 1) / align * align;
    let floats = match float_size {
        Some(each) if all_float && (1..=MAX_HFA_FLOATS).contains(&float_count) && float_count * each == size => {
            Some((float_count, each))
        }
        _ => None,
    };
    Type {
        size,
        align,
        scalar: None,
        floats,
        is_struct: true,
        is_void: false,
    }
}

/// `NSGetSizeAndAlignment(type, &size, &alignment)`: writes size/alignment and advances past offsets.
extern "C" fn get_size_and_alignment(
    types: *const libc::c_char,
    size: *mut usize,
    align: *mut usize,
) -> *const libc::c_char {
    if types.is_null() {
        return types;
    }
    let text = unsafe { std::ffi::CStr::from_ptr(types) }.to_bytes();
    let mut i = 0;
    let parsed_type = parse_type(text, &mut i);
    skip_digits(text, &mut i);
    unsafe {
        if !size.is_null() {
            *size = parsed_type.size;
        }
        if !align.is_null() {
            *align = parsed_type.align;
        }
        types.add(i.min(text.len()))
    }
}
