//! Core `NSString` and `NSMutableString` constructors, unit accessors, copying, and mutation.
//!
//! Used by `super::register` to wire basic initialization, length/character getters, hashing,
//! copying, and `NSMutableString` mutation selectors.
//!
//! Uses `super` storage helpers, `crate::apple::shared::object::{class_methods, methods}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register_methods`, initializers and factories, character/length getters,
//! copying/hashing/description, and mutable setters.

use super::encoding::{decode, NS_MAC_ROMAN};
use super::operations::replace_occurrences_in_units;
use super::{
    cf_hash, constant_class, make_in, mutable_class, other_storage, raise_argument, set, string_class,
    string_class_for, text, units, Range,
};
use crate::apple::core_data::data;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{lock, Class, Id, Sel};

pub(super) fn register_methods(string: Class, mutable: Class) {
    methods(
        string,
        &[
            ("init", init_empty as usize),
            ("initWithUTF8String:", init_with_utf8 as usize),
            ("initWithString:", init_with_string as usize),
            ("initWithCharacters:length:", init_with_characters as usize),
            (
                "initWithCharactersNoCopy:length:freeWhenDone:",
                init_with_characters_no_copy as usize,
            ),
            ("initWithCString:", init_with_legacy_cstring as usize),
            ("initWithCString:length:", init_with_legacy_cstring_length as usize),
            (
                "initWithCStringNoCopy:length:freeWhenDone:",
                init_with_legacy_cstring_no_copy as usize,
            ),
            ("length", length as usize),
            ("characterAtIndex:", character_at as usize),
            ("getCharacters:range:", get_characters_range as usize),
            ("getCharacters:", get_characters as usize),
            ("hash", hash as usize),
            ("copyWithZone:", copy_with_zone as usize),
            ("mutableCopyWithZone:", mutable_copy_with_zone as usize),
            ("description", description as usize),
        ],
    );
    class_methods(
        string,
        &[
            ("string", empty_string as usize),
            ("stringWithUTF8String:", string_with_utf8 as usize),
            ("stringWithString:", string_with_string as usize),
            ("stringWithCharacters:length:", string_with_characters as usize),
            ("stringWithCString:", string_with_legacy_cstring as usize),
            ("stringWithCString:length:", string_with_legacy_cstring_length as usize),
        ],
    );
    class_methods(mutable, &[("stringWithCapacity:", string_with_capacity as usize)]);
    methods(
        mutable,
        &[
            ("initWithCapacity:", init_with_capacity as usize),
            ("appendString:", append_string as usize),
            ("setString:", set_string as usize),
            ("insertString:atIndex:", insert_string as usize),
            ("deleteCharactersInRange:", delete_characters as usize),
            ("replaceCharactersInRange:withString:", replace_characters as usize),
            (
                "replaceOccurrencesOfString:withString:options:range:",
                replace_occurrences as usize,
            ),
        ],
    );
}

/// Reads a UTF-8 C string; text that isn't UTF-8 gives `None`, as Apple gives nil.
unsafe fn read_cstring(pointer: usize) -> Option<Vec<u16>> {
    let bytes = std::ffi::CStr::from_ptr(pointer as *const libc::c_char).to_bytes();
    Some(std::str::from_utf8(bytes).ok()?.encode_utf16().collect())
}

/// Raises for nil text handed to `method` (written with its `-` or `+` and class).
fn refuse_nil(method: &str) {
    raise_argument(&format!("{method}: nil argument"));
}

extern "C" fn init_with_utf8(this: Id, _: Sel, bytes: usize) -> Id {
    if bytes == 0 {
        raise_argument("*** -[NSPlaceholderString initWithUTF8String:]: NULL cString");
        return 0;
    }
    let Some(value) = (unsafe { read_cstring(bytes) }) else {
        return 0;
    };
    set(this, value);
    this
}

extern "C" fn string_with_utf8(class: Class, selector: Sel, bytes: usize) -> Id {
    if bytes == 0 {
        raise_argument("*** +[NSString stringWithUTF8String:]: NULL cString");
        return 0;
    }
    let class = if class == mutable_class() {
        class
    } else {
        string_class_for(class)
    };
    init_with_utf8(make_in(class, ""), selector, bytes)
}

extern "C" fn string_with_string(class: Class, selector: Sel, other: Id) -> Id {
    init_with_string(make_in(string_class_for(class), ""), selector, other)
}

extern "C" fn init_with_string(this: Id, _: Sel, other: Id) -> Id {
    if other == 0 {
        refuse_nil("*** -[NSPlaceholderString initWithString:]");
        return 0;
    }
    set(this, units(other));
    this
}

extern "C" fn empty_string(class: Class, _: Sel) -> Id {
    make_in(string_class_for(class), "")
}

extern "C" fn init_empty(this: Id, _: Sel) -> Id {
    if other_storage::keeps_our_text(this) {
        text(this);
    }
    this
}

extern "C" fn init_with_capacity(this: Id, selector: Sel, _capacity: usize) -> Id {
    init_empty(this, selector)
}

extern "C" fn string_with_capacity(class: Class, selector: Sel, _capacity: usize) -> Id {
    empty_string(class, selector)
}

extern "C" fn init_with_characters(this: Id, _: Sel, characters: *const u16, length: usize) -> Id {
    let value = if characters.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(characters, length) }.to_vec()
    };
    set(this, value);
    this
}

extern "C" fn string_with_characters(class: Class, selector: Sel, characters: *const u16, length: usize) -> Id {
    let object = make_in(string_class_for(class), "");
    init_with_characters(object, selector, characters, length)
}

extern "C" fn init_with_characters_no_copy(
    this: Id,
    selector: Sel,
    characters: *mut u16,
    length: usize,
    free_when_done: u8,
) -> Id {
    let result = init_with_characters(this, selector, characters, length);
    if result != 0 && free_when_done != 0 && !characters.is_null() {
        data::game_free()(characters as *mut u8);
    }
    result
}

extern "C" fn init_with_legacy_cstring(this: Id, _: Sel, bytes: usize) -> Id {
    if bytes == 0 {
        return 0;
    }
    let raw = unsafe { std::ffi::CStr::from_ptr(bytes as *const libc::c_char) }.to_bytes();
    let decoded = decode(raw, NS_MAC_ROMAN).unwrap_or_default();
    set(this, decoded);
    this
}

extern "C" fn init_with_legacy_cstring_length(this: Id, _: Sel, bytes: *const u8, length: usize) -> Id {
    let slice = if bytes.is_null() {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(bytes, length) }
    };
    let decoded = decode(slice, NS_MAC_ROMAN).unwrap_or_default();
    set(this, decoded);
    this
}

extern "C" fn init_with_legacy_cstring_no_copy(
    this: Id,
    selector: Sel,
    bytes: *mut u8,
    length: usize,
    free_when_done: u8,
) -> Id {
    let result = init_with_legacy_cstring_length(this, selector, bytes, length);
    if result != 0 && free_when_done != 0 && !bytes.is_null() {
        data::game_free()(bytes);
    }
    result
}

extern "C" fn string_with_legacy_cstring(class: Class, selector: Sel, bytes: usize) -> Id {
    if bytes == 0 {
        return 0;
    }
    let object = make_in(string_class_for(class), "");
    init_with_legacy_cstring(object, selector, bytes)
}

extern "C" fn string_with_legacy_cstring_length(class: Class, selector: Sel, bytes: *const u8, length: usize) -> Id {
    let object = make_in(string_class_for(class), "");
    init_with_legacy_cstring_length(object, selector, bytes, length)
}

pub(super) extern "C" fn length(this: Id, _: Sel) -> usize {
    unsafe { (*text(this)).units.len() }
}

/// Answers in a full register, as Apple's callers expect of a `unichar`.
pub(super) extern "C" fn character_at(this: Id, _: Sel, index: usize) -> u32 {
    let text = unsafe { &*text(this) };
    if let Some(&unit) = text.units.get(index) {
        return unit as u32;
    }
    raise_argument("-[__NSCFString characterAtIndex:]: Range or index out of bounds");
    0
}

extern "C" fn get_characters_range(this: Id, _: Sel, buffer: *mut u16, range: Range) {
    let value = units(this);
    let Range { location, length } = range;
    let end = location.saturating_add(length);
    if end > value.len() {
        raise_argument("-[__NSCFString getCharacters:range:]: Range or index out of bounds");
        return;
    }
    // An empty range may come with no buffer at all.
    if length > 0 {
        unsafe { std::ptr::copy_nonoverlapping(value[location..end].as_ptr(), buffer, length) };
    }
}

extern "C" fn get_characters(this: Id, _: Sel, buffer: *mut u16) {
    let value = units(this);
    unsafe { std::ptr::copy_nonoverlapping(value.as_ptr(), buffer, value.len()) };
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    cf_hash(this) as usize
}

extern "C" fn copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    let class = lock().class_of(this);
    if class == string_class() || class == constant_class() {
        return this;
    }
    let object = make_in(string_class(), "");
    set(object, units(this));
    object
}

extern "C" fn mutable_copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    let object = make_in(mutable_class(), "");
    set(object, units(this));
    object
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn append_string(this: Id, _: Sel, other: Id) {
    if other == 0 {
        return refuse_nil("-[__NSCFString appendString:]");
    }
    let mut value = units(this);
    value.extend(units(other));
    set(this, value);
}

extern "C" fn set_string(this: Id, _: Sel, other: Id) {
    if other == 0 {
        return refuse_nil("-[__NSCFString setString:]");
    }
    set(this, units(other));
}

/// Replaces a range of the text, or raises for `method` when the range isn't inside it.
fn splice(this: Id, method: &str, range: Range, with: &[u16]) {
    let mut value = units(this);
    let end = range.location.saturating_add(range.length);
    if end > value.len() {
        return raise_argument(&format!("-[__NSCFString {method}]: Range or index out of bounds"));
    }
    value.splice(range.location..end, with.iter().copied());
    set(this, value);
}

extern "C" fn insert_string(this: Id, _: Sel, other: Id, index: usize) {
    if other == 0 {
        return refuse_nil("-[__NSCFString insertString:atIndex:]");
    }
    let place = Range {
        location: index,
        length: 0,
    };
    splice(this, "insertString:atIndex:", place, &units(other));
}

extern "C" fn delete_characters(this: Id, _: Sel, range: Range) {
    splice(this, "deleteCharactersInRange:", range, &[]);
}

pub(super) extern "C" fn replace_characters(this: Id, _: Sel, range: Range, other: Id) {
    if other == 0 {
        return refuse_nil("-[__NSCFString replaceCharactersInRange:withString:]");
    }
    splice(this, "replaceCharactersInRange:withString:", range, &units(other));
}

extern "C" fn replace_occurrences(
    this: Id,
    _: Sel,
    target: Id,
    replacement: Id,
    options: usize,
    range: Range,
) -> usize {
    if target == 0 || replacement == 0 {
        refuse_nil("-[__NSCFString replaceOccurrencesOfString:withString:options:range:]");
        return 0;
    }
    let (updated, count) =
        replace_occurrences_in_units(&units(this), &units(target), &units(replacement), options, range);
    if count > 0 {
        set(this, updated);
    }
    count
}
