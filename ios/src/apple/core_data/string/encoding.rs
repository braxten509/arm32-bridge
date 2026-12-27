//! `NSString` character encoding, byte conversion, and text file reading and writing.
//!
//! Used by `super::register` to wire encoding and file I/O selectors onto `NSString`, and exported
//! via `super::encode` for callers converting UTF-16 code units into Apple string encodings.
//!
//! Uses `super` storage helpers, `crate::apple::core_data::{core_foundation, data, text_encodings}`,
//! `crate::apple::core_data::files`, `crate::apple::shared::{counted, object}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `NSStringEncoding` constants, public `encode`, sibling `decode` and
//! `register_methods`, byte-encoding helpers, and Objective-C byte/file methods.

use std::ffi::CString;
use std::sync::Mutex;

use super::{casing, compare, get, new_for, other_storage, set, text, units};
use crate::apple::core_data::files::{encoding_error, file_error, give, save, Doing};
use crate::apple::core_data::{core_foundation, data, text_encodings, text_rules};
use crate::apple::services::paths;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{Class, Id, Sel};

pub(super) const NS_ASCII: usize = 1;
pub(super) const NS_NEXTSTEP: usize = 2;
pub(super) const NS_UTF8: usize = 4;
pub(super) const NS_ISO_LATIN1: usize = 5;
pub(super) const NS_UTF16: usize = 10;
pub(super) const NS_UTF16_LE: usize = 0x9400_0100;
pub(super) const NS_UTF16_BE: usize = 0x9000_0100;
pub(super) const NS_UTF32_LE: usize = 0x9C00_0100;
pub(super) const NS_UTF32_BE: usize = 0x9800_0100;
pub(super) const NS_UTF32: usize = 0x8C00_0100;
pub(super) const NS_WINDOWS_LATIN1: usize = 12;
/// `NSMacOSRomanStringEncoding`: iOS's `+defaultCStringEncoding`.
pub(super) const NS_MAC_ROMAN: usize = 30;
const UTF16_BOM: u16 = 0xFEFF;

/// The Core Foundation number of an encoding that `text_encodings` knows, or nothing.
fn listed(encoding: usize) -> Option<u32> {
    let number = core_foundation::cf_encoding(encoding as u64);
    text_encodings::is_known(number).then_some(number)
}

/// Encodes UTF-16 code units into bytes using an Apple `NSStringEncoding` constant.
pub fn encode(units: &[u16], encoding: usize) -> Vec<u8> {
    let wide = |to_bytes: fn(u32) -> [u8; 4]| {
        let text = String::from_utf16_lossy(units);
        text.chars().flat_map(|letter| to_bytes(letter as u32)).collect()
    };
    match encoding {
        NS_UTF16 | NS_UTF16_LE => units.iter().flat_map(|unit| unit.to_le_bytes()).collect(),
        NS_UTF16_BE => units.iter().flat_map(|unit| unit.to_be_bytes()).collect(),
        NS_UTF32 | NS_UTF32_LE => wide(u32::to_le_bytes),
        NS_UTF32_BE => wide(u32::to_be_bytes),
        // A letter of two units leaves one mark in ASCII and two elsewhere.
        NS_ASCII => String::from_utf16_lossy(units)
            .chars()
            .map(|letter| match letter {
                '\u{2028}' => b'\n',
                _ if letter.is_ascii() => letter as u8,
                _ => b'?',
            })
            .collect(),
        NS_ISO_LATIN1 => units
            .iter()
            .map(|&unit| {
                if can_encode(&[unit], encoding) {
                    unit as u8
                } else {
                    b'?'
                }
            })
            .collect(),
        NS_UTF8 => String::from_utf16_lossy(units).into_bytes(),
        _ => listed(encoding)
            .and_then(|number| text_encodings::write(units, number, true))
            .unwrap_or_else(|| String::from_utf16_lossy(units).into_bytes()),
    }
}

/// The text of `bytes`, or nothing when they are not text in this encoding.
pub(crate) fn decode(bytes: &[u8], encoding: usize) -> Option<Vec<u16>> {
    let pairs = |bytes: &[u8], read: fn([u8; 2]) -> u16| -> Option<Vec<u16>> {
        // An odd byte at the end is left out, but a single one is no text.
        (bytes.len() != 1).then(|| bytes.chunks_exact(2).map(|pair| read([pair[0], pair[1]])).collect())
    };
    let wide = |bytes: &[u8], read: fn([u8; 4]) -> u32| -> Option<Vec<u16>> {
        let letters = bytes.chunks_exact(4);
        if !letters.remainder().is_empty() {
            return None;
        }
        let text: Option<String> = letters
            .map(|quad| char::from_u32(read([quad[0], quad[1], quad[2], quad[3]])))
            .collect();
        Some(text?.encode_utf16().collect())
    };
    match encoding {
        NS_UTF8 => Some(std::str::from_utf8(bytes).ok()?.encode_utf16().collect()),
        // Apple takes bytes past the end of ASCII too.
        NS_ISO_LATIN1 | NS_ASCII => Some(bytes.iter().map(|&byte| byte as u16).collect()),
        // Without a mark for the order of bytes, the high one comes first.
        NS_UTF16 => match bytes {
            [0xFF, 0xFE, rest @ ..] => pairs(rest, u16::from_le_bytes),
            [0xFE, 0xFF, rest @ ..] => pairs(rest, u16::from_be_bytes),
            _ => pairs(bytes, u16::from_be_bytes),
        },
        NS_UTF16_LE => pairs(bytes, u16::from_le_bytes),
        NS_UTF16_BE => pairs(bytes, u16::from_be_bytes),
        NS_UTF32 => match bytes {
            [0xFF, 0xFE, 0, 0, rest @ ..] => wide(rest, u32::from_le_bytes),
            [0, 0, 0xFE, 0xFF, rest @ ..] => wide(rest, u32::from_be_bytes),
            _ => wide(bytes, u32::from_be_bytes),
        },
        NS_UTF32_LE => wide(bytes, u32::from_le_bytes),
        NS_UTF32_BE => wide(bytes, u32::from_be_bytes),
        _ => match listed(encoding) {
            Some(number) => text_encodings::read(bytes, number),
            None => {
                crate::log!("string encoding {encoding:#x} not known, read as UTF-8");
                Some(String::from_utf8_lossy(bytes).encode_utf16().collect())
            }
        },
    }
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
            ("_fastCStringContents:", plain_text as usize),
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

/// Whether every character has a place in the encoding.
pub(super) fn can_encode(all: &[u16], encoding: usize) -> bool {
    match encoding {
        NS_ASCII => text_rules::is_ascii(all),
        NS_ISO_LATIN1 => all.iter().all(|&unit| unit <= 0xFF),
        NS_UTF8 | NS_UTF16 | NS_UTF16_LE | NS_UTF16_BE | NS_UTF32 | NS_UTF32_LE | NS_UTF32_BE => true,
        _ => listed(encoding).is_none_or(|number| text_encodings::write(all, number, false).is_some()),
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
    let object = new_for(class);
    init_with_cstring(object, selector, bytes, encoding)
}

/// Reads the text of a whole file, detecting UTF-16 or UTF-8 by BOM and falling back from UTF-8 to Latin-1.
pub(super) fn detected_text(bytes: &[u8]) -> Option<(Vec<u16>, usize)> {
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
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(body) {
        Ok(decoded) => Some((decoded.encode_utf16().collect(), NS_UTF8)),
        Err(_) => Some((body.iter().map(|&byte| byte as u16).collect(), NS_ISO_LATIN1)),
    }
}

/// Reads the file, or hands the reason to the game.
fn read_file(path: &str, error: *mut Id) -> Option<Vec<u8>> {
    match std::fs::read(paths::host_path_string(path)) {
        Ok(bytes) => Some(bytes),
        Err(problem) => {
            give(error, file_error(Doing::Reading, path, &problem));
            None
        }
    }
}

pub(super) extern "C" fn init_with_contents_used(this: Id, _: Sel, path: Id, used: *mut usize, error: *mut Id) -> Id {
    let path_text = get(path);
    let Some(bytes) = read_file(&path_text, error) else {
        return 0;
    };
    let Some((value, encoding)) = detected_text(&bytes) else {
        give(error, encoding_error(&path_text, NS_UTF16, true));
        return 0;
    };
    if !used.is_null() {
        unsafe { *used = encoding };
    }
    set(this, value);
    this
}

pub(super) extern "C" fn init_with_contents_encoding(
    this: Id,
    _: Sel,
    path: Id,
    encoding: usize,
    error: *mut Id,
) -> Id {
    let path_text = get(path);
    let Some(bytes) = read_file(&path_text, error) else {
        return 0;
    };
    // Apple reads a file said to be ASCII as Latin-1 when it holds other bytes.
    let read_as = if encoding == NS_ASCII { NS_ISO_LATIN1 } else { encoding };
    let Some(value) = decode(&bytes, read_as) else {
        give(error, encoding_error(&path_text, encoding, true));
        return 0;
    };
    set(this, value);
    this
}

extern "C" fn with_contents_used(class: Class, selector: Sel, path: Id, used: *mut usize, error: *mut Id) -> Id {
    init_with_contents_used(new_for(class), selector, path, used, error)
}

extern "C" fn with_contents_encoding(class: Class, selector: Sel, path: Id, encoding: usize, error: *mut Id) -> Id {
    init_with_contents_encoding(new_for(class), selector, path, encoding, error)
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
    atomically: u8,
    encoding: usize,
    error: *mut Id,
) -> bool {
    let (path_text, all) = (get(path), units(this));
    if !can_encode(&all, encoding) {
        give(error, encoding_error(&path_text, encoding, false));
        return false;
    }
    save(&path_text, &encode(&all, encoding), atomically != 0, error)
}

extern "C" fn write_to_file(this: Id, selector: Sel, path: Id, atomically: u8) -> bool {
    write_to_file_encoding(this, selector, path, atomically, NS_UTF8, std::ptr::null_mut())
}

extern "C" fn utf8_string(this: Id, selector: Sel) -> usize {
    if !other_storage::keeps_our_text(this) {
        return cstring_using(this, selector, NS_UTF8);
    }
    // Two threads may ask one string for its bytes for the first time at once.
    static MAKING: Mutex<()> = Mutex::new(());
    let _making = MAKING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    unsafe {
        let storage = text(this);
        if (*storage).utf8.is_none() {
            let value = (*storage).string().replace('\0', "");
            (*storage).utf8 = Some(CString::new(value).unwrap());
        }
        (*storage).utf8.as_ref().unwrap().as_ptr() as usize
    }
}

/// The bytes of a string of plain ASCII, or null: how Swift reads one without copying it.
extern "C" fn plain_text(this: Id, selector: Sel, _with_end: bool) -> usize {
    let plain = other_storage::keeps_our_text(this) && units(this).iter().all(|unit| (1..0x80).contains(unit));
    if plain {
        utf8_string(this, selector)
    } else {
        0
    }
}

/// Gives null when a character has no place in the encoding.
pub(super) extern "C" fn cstring_using(this: Id, _: Sel, encoding: usize) -> usize {
    let all = units(this);
    if !can_encode(&all, encoding) {
        return 0;
    }
    let mut bytes = encode(&all, encoding);
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    Box::leak(bytes.into_boxed_slice()).as_ptr() as usize
}

pub(super) extern "C" fn get_cstring(this: Id, _: Sel, buffer: *mut u8, size: usize, encoding: usize) -> bool {
    let all = units(this);
    let bytes = encode(&all, encoding);
    if bytes.len() + 1 > size || !can_encode(&all, encoding) {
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

/// Gives nil when a character has no place in the encoding.
extern "C" fn data_using_encoding(this: Id, selector: Sel, encoding: usize) -> Id {
    data_using_encoding_lossy(this, selector, encoding, 0)
}

/// Loses what the encoding has no place for only when asked: accents first, then the character.
extern "C" fn data_using_encoding_lossy(this: Id, _: Sel, encoding: usize, lossy: u8) -> Id {
    let mut all = units(this);
    if !can_encode(&all, encoding) {
        if lossy == 0 {
            return 0;
        }
        let drops_accents = [NS_ASCII, NS_NEXTSTEP, NS_ISO_LATIN1, NS_WINDOWS_LATIN1, NS_MAC_ROMAN].contains(&encoding);
        all = all
            .iter()
            .map(|&unit| {
                if !drops_accents || can_encode(&[unit], encoding) || (0xD800..=0xDFFF).contains(&unit) {
                    return unit;
                }
                let plain = casing::folded(&[unit], compare::DIACRITIC_INSENSITIVE);
                if plain.len() == 1 && can_encode(&plain, encoding) {
                    plain[0]
                } else {
                    unit
                }
            })
            .collect();
    }
    let mut bytes = encode(&all, encoding);
    // Apple marks the byte order when the caller does not name one.
    match encoding {
        NS_UTF16 => drop(bytes.splice(0..0, UTF16_BOM.to_le_bytes())),
        NS_UTF32 => drop(bytes.splice(0..0, (UTF16_BOM as u32).to_le_bytes())),
        _ => {}
    }
    counted::autorelease(data::make(&bytes))
}

extern "C" fn length_of_bytes(this: Id, _: Sel, encoding: usize) -> usize {
    let all = units(this);
    if !can_encode(&all, encoding) {
        return 0;
    }
    encode(&all, encoding).len()
}
