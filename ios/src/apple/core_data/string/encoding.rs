//! `NSString` character encoding, byte conversion, and text file reading and writing.
//!
//! Used by `super::register` to wire encoding and file I/O selectors onto `NSString`, and exported
//! via `super::encode` for callers converting UTF-16 code units into Apple string encodings.
//!
//! Uses `super` storage helpers, `crate::apple::core_data::{core_foundation, data}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, object}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `NSStringEncoding` constants, public `encode`, sibling `decode` and
//! `register_methods`, byte-encoding helpers, and Objective-C byte/file methods.

use std::ffi::CString;

use super::{get, make_in, other_storage, set, string_class_for, text, units};
use crate::apple::core_data::{core_foundation, data};
use crate::apple::services::{extras, paths};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{Class, Id, Sel};

pub(super) const NS_ASCII: usize = 1;
pub(super) const NS_UTF8: usize = 4;
pub(super) const NS_ISO_LATIN1: usize = 5;
pub(super) const NS_UTF16: usize = 10;
pub(super) const NS_UTF16_LE: usize = 0x9400_0100;
pub(super) const NS_UTF32_LE: usize = 0x9C00_0100;
pub(super) const NS_UTF32: usize = 0x8C00_0100;
pub(super) const NS_WINDOWS_LATIN1: usize = 12;
/// `NSMacOSRomanStringEncoding`: iOS's `+defaultCStringEncoding`.
pub(super) const NS_MAC_ROMAN: usize = 30;
const FILE_READ_ERROR_CODE: isize = 260;
const UTF16_BOM: u16 = 0xFEFF;
const HIGH_BYTE_START: usize = 0x80;

/// Encodes UTF-16 code units into bytes using an Apple `NSStringEncoding` constant.
pub fn encode(units: &[u16], encoding: usize) -> Vec<u8> {
    if let Some(high) = high_table(encoding) {
        return String::from_utf16_lossy(units)
            .chars()
            .map(|character| match character as u32 {
                ascii @ 0..=0x7F => ascii as u8,
                code => high
                    .iter()
                    .position(|&mapped| mapped != 0 && mapped as u32 == code)
                    .map_or(b'?', |i| HIGH_BYTE_START as u8 + i as u8),
            })
            .collect();
    }
    match encoding {
        NS_UTF16 | NS_UTF16_LE => units.iter().flat_map(|unit| unit.to_le_bytes()).collect(),
        NS_UTF32 | NS_UTF32_LE => String::from_utf16_lossy(units)
            .chars()
            .flat_map(|character| (character as u32).to_le_bytes())
            .collect(),
        NS_ISO_LATIN1 | NS_ASCII => units
            .iter()
            .map(|&unit| if unit < 256 { unit as u8 } else { b'?' })
            .collect(),
        _ => String::from_utf16_lossy(units).into_bytes(),
    }
}

pub(super) fn decode(bytes: &[u8], encoding: usize) -> Option<Vec<u16>> {
    if let Some(high) = high_table(encoding) {
        // cp1252's five unused bytes keep their own value, as Windows does.
        return Some(
            bytes
                .iter()
                .map(|&byte| {
                    if (byte as usize) < HIGH_BYTE_START || high[byte as usize - HIGH_BYTE_START] == 0 {
                        byte as u16
                    } else {
                        high[byte as usize - HIGH_BYTE_START]
                    }
                })
                .collect(),
        );
    }
    Some(match encoding {
        NS_ASCII | NS_UTF8 => std::str::from_utf8(bytes).ok()?.encode_utf16().collect(),
        NS_ISO_LATIN1 => bytes.iter().map(|&byte| byte as u16).collect(),
        NS_UTF16 | NS_UTF16_LE => {
            let mut decoded: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            if decoded.first() == Some(&UTF16_BOM) {
                decoded.remove(0);
            }
            decoded
        }
        NS_UTF32 | NS_UTF32_LE => {
            let decoded: String = bytes
                .chunks_exact(4)
                .filter_map(|quad| char::from_u32(u32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]])))
                .filter(|&character| character != '\u{FEFF}')
                .collect();
            decoded.encode_utf16().collect()
        }
        _ => {
            crate::log!("string encoding {encoding:#x} not known, read as UTF-8");
            String::from_utf8_lossy(bytes).encode_utf16().collect()
        }
    })
}

pub(super) fn register_methods(string: Class) {
    methods(
        string,
        &[
            ("initWithBytes:length:encoding:", init_with_bytes as usize),
            (
                "initWithBytesNoCopy:length:encoding:freeWhenDone:",
                init_with_bytes_no_copy as usize,
            ),
            ("initWithCString:encoding:", init_with_cstring as usize),
            ("UTF8String", utf8_string as usize),
            (
                "initWithContentsOfFile:usedEncoding:error:",
                init_with_contents_used as usize,
            ),
            (
                "initWithContentsOfFile:encoding:error:",
                init_with_contents_encoding as usize,
            ),
            ("initWithData:encoding:", init_with_data_encoding as usize),
            (
                "writeToFile:atomically:encoding:error:",
                write_to_file_encoding as usize,
            ),
            ("writeToFile:atomically:", write_to_file as usize),
            ("cStringUsingEncoding:", cstring_using as usize),
            ("getCString:maxLength:encoding:", get_cstring as usize),
            ("fileSystemRepresentation", file_system_representation as usize),
            ("dataUsingEncoding:", data_using_encoding as usize),
            (
                "dataUsingEncoding:allowLossyConversion:",
                data_using_encoding_lossy as usize,
            ),
            ("lengthOfBytesUsingEncoding:", length_of_bytes as usize),
        ],
    );
    class_methods(
        string,
        &[
            ("defaultCStringEncoding", default_cstring_encoding as usize),
            ("stringWithCString:encoding:", string_with_cstring as usize),
            (
                "stringWithContentsOfFile:usedEncoding:error:",
                with_contents_used as usize,
            ),
            (
                "stringWithContentsOfFile:encoding:error:",
                with_contents_encoding as usize,
            ),
            ("stringWithContentsOfFile:", with_contents as usize),
        ],
    );
    super::encoding_extras::register_methods(string);
}

pub(super) fn can_encode_high_table(all: &[u16], encoding: usize) -> Option<bool> {
    let high = high_table(encoding)?;
    Some(String::from_utf16_lossy(all).chars().all(|character| {
        let code = character as u32;
        code <= 0x7F || high.iter().any(|&mapped| mapped != 0 && mapped as u32 == code)
    }))
}

/// Returns the lookup table for bytes `0x80..=0xFF` of a supported single-byte encoding.
fn high_table(encoding: usize) -> Option<&'static [u16; 128]> {
    match encoding {
        NS_MAC_ROMAN => Some(&core_foundation::MAC_ROMAN_HIGH),
        NS_WINDOWS_LATIN1 => Some(&core_foundation::WINDOWS_LATIN1_HIGH),
        _ => None,
    }
}

extern "C" fn default_cstring_encoding(_class: Class, _: Sel) -> usize {
    NS_MAC_ROMAN
}

/// Copies the caller's buffer and frees it via the game's `free` if `free_when_done` is set.
///
/// Matches Apple's contract: when decoding fails and returns nil, the caller's buffer is not freed.
extern "C" fn init_with_bytes_no_copy(
    this: Id,
    selector: Sel,
    bytes: *mut u8,
    length: usize,
    encoding: usize,
    free_when_done: u8,
) -> Id {
    let result = init_with_bytes(this, selector, bytes, length, encoding);
    if result != 0 && free_when_done != 0 && !bytes.is_null() {
        data::game_free()(bytes);
    }
    result
}

extern "C" fn init_with_bytes(this: Id, _: Sel, bytes: *const u8, length: usize, encoding: usize) -> Id {
    let slice = if bytes.is_null() {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(bytes, length) }
    };
    match decode(slice, encoding) {
        Some(decoded) => {
            set(this, decoded);
            this
        }
        None => 0,
    }
}

extern "C" fn init_with_cstring(this: Id, _: Sel, bytes: usize, encoding: usize) -> Id {
    if bytes == 0 {
        return 0;
    }
    let raw = unsafe { std::ffi::CStr::from_ptr(bytes as *const libc::c_char) }.to_bytes();
    match decode(raw, encoding) {
        Some(decoded) => {
            set(this, decoded);
            this
        }
        None => 0,
    }
}

extern "C" fn string_with_cstring(class: Class, selector: Sel, bytes: usize, encoding: usize) -> Id {
    let object = make_in(string_class_for(class), "");
    init_with_cstring(object, selector, bytes, encoding)
}

/// Reads a text file, detecting UTF-16 or UTF-8 by BOM and falling back from UTF-8 to Latin-1.
fn read_text_file(path: &str) -> Option<(Vec<u16>, usize)> {
    let bytes = std::fs::read(paths::host_path_string(path)).ok()?;
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Some((decode(&bytes[2..], NS_UTF16_LE)?, NS_UTF16));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let decoded = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        return Some((decoded, NS_UTF16));
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    match std::str::from_utf8(body) {
        Ok(decoded) => Some((decoded.encode_utf16().collect(), NS_UTF8)),
        Err(_) => Some((body.iter().map(|&byte| byte as u16).collect(), NS_ISO_LATIN1)),
    }
}

pub(super) fn file_error(error: *mut Id, path: &str) {
    if !error.is_null() {
        unsafe {
            *error = extras::error(
                "NSCocoaErrorDomain",
                FILE_READ_ERROR_CODE,
                &format!("can't read {path}"),
            )
        };
    }
}

pub(super) extern "C" fn init_with_contents_used(this: Id, _: Sel, path: Id, used: *mut usize, error: *mut Id) -> Id {
    let path_text = get(path);
    match read_text_file(&path_text) {
        Some((value, encoding)) => {
            if !used.is_null() {
                unsafe { *used = encoding };
            }
            set(this, value);
            this
        }
        None => {
            file_error(error, &path_text);
            0
        }
    }
}

pub(super) extern "C" fn init_with_contents_encoding(
    this: Id,
    _: Sel,
    path: Id,
    encoding: usize,
    error: *mut Id,
) -> Id {
    let path_text = get(path);
    match std::fs::read(paths::host_path_string(&path_text))
        .ok()
        .and_then(|bytes| decode(&bytes, encoding))
    {
        Some(value) => {
            set(this, value);
            this
        }
        None => {
            file_error(error, &path_text);
            0
        }
    }
}

extern "C" fn with_contents_used(class: Class, selector: Sel, path: Id, used: *mut usize, error: *mut Id) -> Id {
    init_with_contents_used(make_in(string_class_for(class), ""), selector, path, used, error)
}

extern "C" fn with_contents_encoding(class: Class, selector: Sel, path: Id, encoding: usize, error: *mut Id) -> Id {
    init_with_contents_encoding(make_in(string_class_for(class), ""), selector, path, encoding, error)
}

extern "C" fn with_contents(class: Class, selector: Sel, path: Id) -> Id {
    with_contents_used(class, selector, path, std::ptr::null_mut(), std::ptr::null_mut())
}

extern "C" fn init_with_data_encoding(this: Id, _: Sel, raw_data: Id, encoding: usize) -> Id {
    match decode(&data::bytes(raw_data), encoding) {
        Some(value) => {
            set(this, value);
            this
        }
        None => 0,
    }
}

pub(super) extern "C" fn write_to_file_encoding(
    this: Id,
    _: Sel,
    path: Id,
    _atomically: u8,
    encoding: usize,
    _error: *mut Id,
) -> bool {
    let path_text = get(path);
    let temporary = format!("{path_text}.part");
    std::fs::write(&temporary, encode(&units(this), encoding))
        .and_then(|_| std::fs::rename(&temporary, &path_text))
        .is_ok()
}

extern "C" fn write_to_file(this: Id, selector: Sel, path: Id, atomically: u8) -> bool {
    write_to_file_encoding(this, selector, path, atomically, NS_UTF8, std::ptr::null_mut())
}

extern "C" fn utf8_string(this: Id, selector: Sel) -> usize {
    if !other_storage::keeps_our_text(this) {
        return cstring_using(this, selector, NS_UTF8);
    }
    unsafe {
        let storage = text(this);
        if (*storage).utf8.is_none() {
            let value = (*storage).string().replace('\0', "");
            (*storage).utf8 = Some(CString::new(value).unwrap());
        }
        (*storage).utf8.as_ref().unwrap().as_ptr() as usize
    }
}

pub(super) extern "C" fn cstring_using(this: Id, _: Sel, encoding: usize) -> usize {
    let mut bytes = encode(&units(this), encoding);
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    Box::leak(bytes.into_boxed_slice()).as_ptr() as usize
}

pub(super) extern "C" fn get_cstring(this: Id, _: Sel, buffer: *mut u8, size: usize, encoding: usize) -> bool {
    let bytes = encode(&units(this), encoding);
    if bytes.len() + 1 > size {
        return false;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
        *buffer.add(bytes.len()) = 0;
    }
    true
}

extern "C" fn file_system_representation(this: Id, selector: Sel) -> usize {
    utf8_string(this, selector)
}

extern "C" fn data_using_encoding(this: Id, _: Sel, encoding: usize) -> Id {
    let mut bytes = encode(&units(this), encoding);
    // Apple marks the byte order when the caller does not name one.
    if encoding == NS_UTF16 {
        bytes.splice(0..0, UTF16_BOM.to_le_bytes());
    }
    counted::autorelease(data::make(&bytes))
}

extern "C" fn data_using_encoding_lossy(this: Id, selector: Sel, encoding: usize, _lossy: u8) -> Id {
    data_using_encoding(this, selector, encoding)
}

extern "C" fn length_of_bytes(this: Id, _: Sel, encoding: usize) -> usize {
    encode(&units(this), encoding).len()
}
