//! `NSString`, `NSMutableString`, and `__NSCFConstantString` storage, hashing, and dispatch.
//!
//! Used by `crate::apple::register` and nearly every Apple framework module to create, read, format,
//! and hash strings. Compiled-in constant strings use `{ isa, flags, characters, length }`, while
//! our allocated strings store `{ isa, *mut Text }`.
//!
//! Uses `crate::apple::shared::object`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`, delegating method groups to `casing`, `creation`, `encoding`,
//! `formatting`, `operations`, `parsing` and `paths`, how texts compare to `compare`, and classes
//! with storage of their own to `other_storage`.
//!
//! Main parts, in order: submodule declarations and re-exports, layout and hash constants, `Text`
//! and `Range` types, `register`, public string inspection and hashing functions, and sibling
//! helpers.

pub(crate) mod casing;
pub(crate) mod compare;
mod creation;
mod encoding;
mod encoding_extras;
mod formatting;
mod operations;
pub(crate) mod operations_extras;
mod other_storage;
mod parsing;
mod paths;
pub(crate) mod plural_rules;
mod plurals;
pub(crate) mod validated_format;

#[cfg(feature = "own_tests")]
mod plural_tests;
#[cfg(feature = "own_tests")]
mod string_tests;

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::collections;
use crate::apple::shared::object::define_class;
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::loader::symbols::Registry;

pub use encoding::encode;
pub use formatting::format_object;
pub(crate) use operations::with_changes;
pub(crate) use operations_extras::character_bounds;
pub(crate) use other_storage::changed_by_own_method;
pub(crate) use plural_rules::category as plural_category;
pub use plurals::{argument_codes, make_localized};

const STRING_INSTANCE_SIZE: usize = 16;
const CONSTANT_STRING_INSTANCE_SIZE: usize = 32;
const PAYLOAD_OFFSET: usize = 8;
const CONSTANT_FLAGS_OFFSET: usize = 8;
const CONSTANT_CHARS_OFFSET: usize = 16;
const CONSTANT_LENGTH_OFFSET: usize = 24;
const CONSTANT_UTF16_FLAG: u64 = 0x10;

// Apple's `__CFStringHash` constants (CoreFoundation 6.1).
const LONG_HASH_THRESHOLD: usize = 96;
const HASH_EDGE_WINDOW: usize = 32;
const HASH_MIDDLE_HALF: usize = 16;
const HASH_STEP_MULTIPLIER: u64 = 257;
const HASH_GROUP_MULTIPLIER: u64 = 67_503_105;
const HASH_FIRST_MULTIPLIER: u64 = 16_974_593;
const HASH_SECOND_MULTIPLIER: u64 = 66_049;

static CLASSES: OnceLock<[Class; 3]> = OnceLock::new();
static CONSTANT_TEXT: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);

/// Backing UTF-16 storage and cached UTF-8 C string for an `NSString` instance.
pub struct Text {
    pub units: Vec<u16>,
    pub(super) utf8: Option<CString>,
}

impl Text {
    fn new(text: &str) -> Text {
        Text {
            units: text.encode_utf16().collect(),
            utf8: None,
        }
    }

    /// Decodes the UTF-16 code units lossily into a Rust `String`.
    pub fn string(&self) -> String {
        String::from_utf16_lossy(&self.units)
    }
}

/// Objective-C `NSRange` (`location` and `length` in UTF-16 units or collection indices).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Range {
    pub location: usize,
    pub length: usize,
}

/// Registers `NSString`, `NSMutableString`, `__NSCFConstantString`, and all string methods.
pub fn register(registry: &mut Registry) {
    let string = define_class("NSString", "NSObject", STRING_INSTANCE_SIZE);
    let mutable = define_class("NSMutableString", "NSString", STRING_INSTANCE_SIZE);
    let simple = define_class("NSSimpleCString", "NSString", CONSTANT_STRING_INSTANCE_SIZE);
    let legacy_constant = define_class("NSConstantString", "NSSimpleCString", CONSTANT_STRING_INSTANCE_SIZE);
    let constant = define_class("__NSCFConstantString", "NSString", CONSTANT_STRING_INSTANCE_SIZE);
    CLASSES.set([string, mutable, constant]).ok();
    registry.data("__CFConstantStringClassReference", constant);

    sweeper::sweep_class(string, clean_up);
    sweeper::sweep_class(mutable, clean_up);
    sweeper::sweep_class(simple, clean_up);
    sweeper::sweep_class(legacy_constant, clean_up);

    casing::register_methods(string);
    creation::register_methods(string, mutable);
    encoding::register_methods(string);
    formatting::register_methods(string, mutable);
    validated_format::register_methods(string);
    operations::register_methods(string);
    operations_extras::register_methods(string);
    parsing::register_methods(string);
    paths::register_methods(string);
}

/// Reports whether `object` is an instance of `NSString` or any subclass.
pub fn is_string(object: Id) -> bool {
    if object == 0 {
        return false;
    }
    let Some(ours) = CLASSES.get() else {
        return false;
    };
    let class = unsafe { *(object as *const Class) };
    if ours.contains(&class) {
        return true;
    }
    let runtime_state = lock();
    runtime_state.is_subclass(class, ours[0])
}

/// Reports whether `object` is an instance of one of our exact string classes (not a subclass).
#[inline]
pub(crate) fn is_plain_string(object: Id) -> bool {
    if object == 0 {
        return false;
    }
    let Some(ours) = CLASSES.get() else {
        return false;
    };
    let class = unsafe { *(object as *const Class) };
    ours.contains(&class)
}

/// Reports whether `object` is one of our exact immutable string classes (`NSString` or constant).
#[inline]
pub(crate) fn is_immutable_plain_string(object: Id) -> bool {
    if object == 0 {
        return false;
    }
    let Some(ours) = CLASSES.get() else {
        return false;
    };
    let class = unsafe { *(object as *const Class) };
    class == ours[0] || class == ours[2]
}

/// Reports whether `object` is an exact instance of `NSMutableString` (not a subclass).
#[inline]
pub(crate) fn is_plain_mutable_string(object: Id) -> bool {
    if object == 0 {
        return false;
    }
    let Some(ours) = CLASSES.get() else {
        return false;
    };
    unsafe { *(object as *const Class) == ours[1] }
}

/// Direct UTF-16 equality for two exact instances of our own string classes.
#[inline]
pub(crate) fn plain_strings_equal(first: Id, second: Id) -> bool {
    if first == second {
        return true;
    }
    unsafe { (*text(first)).units == (*text(second)).units }
}

/// Direct `__CFStringHash` for an exact instance of one of our own string classes.
#[inline]
pub(crate) fn cf_hash_plain(object: Id) -> u64 {
    cf_hash_units(unsafe { &(*text(object)).units })
}

/// Returns the mutable `Text` storage behind one of our string objects or a compiled-in constant.
/// Never for a class with storage of its own (`other_storage`).
fn text(object: Id) -> *mut Text {
    // The class pointer is the object's first word (no runtime lock needed).
    let class = if object == 0 {
        0
    } else {
        unsafe { *(object as *const usize) }
    };
    if class == constant_class() {
        let mut cache = CONSTANT_TEXT.lock().unwrap();
        let cache = cache.get_or_insert_with(HashMap::new);
        if let Some(&cached) = cache.get(&object) {
            return cached as *mut Text;
        }
        let decoded = unsafe {
            let flags = *((object + CONSTANT_FLAGS_OFFSET) as *const u64);
            let characters = *((object + CONSTANT_CHARS_OFFSET) as *const usize);
            let length = *((object + CONSTANT_LENGTH_OFFSET) as *const usize);
            let units = if flags & CONSTANT_UTF16_FLAG != 0 {
                std::slice::from_raw_parts(characters as *const u16, length).to_vec()
            } else {
                let bytes = std::slice::from_raw_parts(characters as *const u8, length);
                String::from_utf8_lossy(bytes).encode_utf16().collect()
            };
            Box::into_raw(Box::new(Text { units, utf8: None }))
        };
        cache.insert(object, decoded as usize);
        return decoded;
    }
    let slot = unsafe { *((object + PAYLOAD_OFFSET) as *const *mut Text) };
    if slot.is_null() {
        let empty = Box::into_raw(Box::new(Text::new("")));
        unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut Text) = empty };
        return empty;
    }
    slot
}

/// Reads an Objective-C string (or another object's description) as a Rust `String`.
pub fn get(object: Id) -> String {
    if object == 0 {
        return String::new();
    }
    if !is_string(object) {
        return describe(object);
    }
    string_of(object)
}

/// Formats an object for `%@` and logs: strings directly, other objects via `-description`.
pub fn describe(object: Id) -> String {
    if object == 0 {
        return "(null)".into();
    }
    if is_string(object) {
        return string_of(object);
    }
    if runtime::responds(object, "description") {
        let described = runtime::send(object, "description", &[]);
        if described != object && is_string(described) {
            return get(described);
        }
    }
    let runtime_state = lock();
    format!(
        "<{} {object:#x}>",
        runtime_state.class_name(runtime_state.class_of(object))
    )
}

/// Returns the class name of an object (or class object) for diagnostic logs.
pub fn describe_class_of(object: Id) -> String {
    if object == 0 {
        return "nil".into();
    }
    let runtime_state = lock();
    let class = runtime_state.class_of(object);
    let name = runtime_state.class_name(class);
    if runtime_state
        .classes
        .get(&class)
        .map(|record| record.meta)
        .unwrap_or(false)
    {
        format!("class {name}")
    } else {
        name
    }
}

/// Allocates a new immutable `NSString` containing `value`.
pub fn make(value: &str) -> Id {
    make_in(string_class(), value)
}

/// Allocates a new immutable `NSString` holding these UTF-16 units.
pub(crate) fn make_units(units: Vec<u16>) -> Id {
    let object = make_in(string_class(), "");
    unsafe { (*text(object)).units = units };
    object
}

/// Returns the UTF-16 unit length of a string without copying its contents.
pub(crate) fn units_len(object: Id) -> usize {
    if object == 0 {
        return 0;
    }
    if other_storage::keeps_our_text(object) {
        return unsafe { (*text(object)).units.len() };
    }
    runtime::send(object, "length", &[])
}

/// Borrows a string's UTF-16 units directly when it uses our storage, avoiding copies.
/// `read` must run no app code; `with_several` reads more than one string.
pub(crate) fn with_units<Result>(object: Id, read: impl FnOnce(&[u16]) -> Result) -> Result {
    if object == 0 {
        return read(&[]);
    }
    if other_storage::keeps_our_text(object) {
        return read(unsafe { &(*text(object)).units });
    }
    let owned = other_storage::units_by_message(object);
    read(&owned)
}

/// Reads several strings at once. Asking a class for its own text runs app code, which may
/// change another of them, so then every one is copied, in the order given, before `read`.
pub(crate) fn with_several<const COUNT: usize, Result>(
    objects: [Id; COUNT],
    read: impl FnOnce([&[u16]; COUNT]) -> Result,
) -> Result {
    let ours = |object: &Id| *object == 0 || other_storage::keeps_our_text(*object);
    if objects.iter().all(ours) {
        read(objects.map(|object| match object {
            0 => &[][..],
            // SAFETY: our own strings are read without running anything that could move them.
            _ => unsafe { &*text(object) }.units.as_slice(),
        }))
    } else {
        let copies = objects.map(units);
        read(std::array::from_fn(|index| copies[index].as_slice()))
    }
}

/// Reports whether two strings hold identical UTF-16 units without lossy decoding.
pub(crate) fn units_equal(first: Id, second: Id) -> bool {
    if first == second {
        return true;
    }
    with_several([first, second], |[left, right]| left == right)
}

/// Copies a UTF-16 subslice of `object`, preserving unpaired surrogates.
pub(crate) fn slice_units(object: Id, start: usize, end: usize) -> Vec<u16> {
    with_units(object, |slice| {
        let clamped_end = end.min(slice.len());
        let clamped_start = start.min(clamped_end);
        slice[clamped_start..clamped_end].to_vec()
    })
}

/// Edits a string's UTF-16 buffer in place when it uses our storage.
pub(crate) fn mutate_units_in_place(object: Id, edit: impl FnOnce(&mut Vec<u16>)) {
    if object == 0 {
        return;
    }
    if !other_storage::keeps_our_text(object) {
        let mut owned = other_storage::units_by_message(object);
        edit(&mut owned);
        set(object, owned);
        return;
    }
    unsafe {
        let storage = text(object);
        edit(&mut (*storage).units);
        (*storage).utf8 = None;
    }
}

/// Appends `other`'s UTF-16 units onto `object` in place, safely handling self-append.
pub(crate) fn append_units_in_place(object: Id, other: Id) {
    if object == 0 || other == 0 {
        return;
    }
    if object == other {
        mutate_units_in_place(object, |buffer| {
            let count = buffer.len();
            buffer.extend_from_within(0..count);
        });
        return;
    }
    if other_storage::keeps_our_text(object) && other_storage::keeps_our_text(other) {
        unsafe {
            let target = text(object);
            let source = text(other);
            (*target).units.extend_from_slice(&(*source).units);
            (*target).utf8 = None;
        }
        return;
    }
    let appended = units(other);
    mutate_units_in_place(object, |buffer| buffer.extend_from_slice(&appended));
}

/// Replaces `start..end` in `object` with `other`'s UTF-16 units in place.
pub(crate) fn replace_units_in_place(object: Id, start: usize, end: usize, other: Id) {
    if object == 0 {
        return;
    }
    if other == 0 {
        mutate_units_in_place(object, |buffer| {
            let clamped_end = end.min(buffer.len());
            let clamped_start = start.min(clamped_end);
            buffer.drain(clamped_start..clamped_end);
        });
        return;
    }
    if object == other {
        let copy = units(other);
        mutate_units_in_place(object, |buffer| {
            let clamped_end = end.min(buffer.len());
            let clamped_start = start.min(clamped_end);
            buffer.splice(clamped_start..clamped_end, copy);
        });
        return;
    }
    if other_storage::keeps_our_text(object) && other_storage::keeps_our_text(other) {
        unsafe {
            let target = text(object);
            let source = text(other);
            let clamped_end = end.min((*target).units.len());
            let clamped_start = start.min(clamped_end);
            (*target)
                .units
                .splice(clamped_start..clamped_end, (*source).units.iter().copied());
            (*target).utf8 = None;
        }
        return;
    }
    let replacement = units(other);
    mutate_units_in_place(object, |buffer| {
        let clamped_end = end.min(buffer.len());
        let clamped_start = start.min(clamped_end);
        buffer.splice(clamped_start..clamped_end, replacement);
    });
}

/// A new text for a game to use, which goes with its pool unless the game keeps it.
pub(crate) fn hand_out(value: &str) -> Id {
    counted::autorelease(make(value))
}

/// The same from UTF-16 units.
pub(crate) fn hand_out_units(units: Vec<u16>) -> Id {
    counted::autorelease(make_units(units))
}

/// An empty text of a class for a `+stringWith...` method to fill, which goes with the pool.
fn new_for(class: Class) -> Id {
    counted::autorelease(make_in(string_class_for(class), ""))
}

/// What a text that nobody uses any more holds.
fn clean_up(object: Id) {
    // SAFETY: the word is the text's own, and nobody else knows the object.
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut Text;
        if !(*slot).is_null() {
            drop(Box::from_raw(std::mem::replace(&mut *slot, std::ptr::null_mut())));
        }
    }
}

/// Raises `NSInvalidArgumentException`, as Apple does for nil text and places outside a text.
pub(super) fn raise_argument(reason: &str) {
    collections::raise_named("NSInvalidArgumentException", reason.to_string());
}

/// Returns a direct slice pointer to a plain `NSString`'s UTF-16 units when equality is ours.
///
/// Subclasses that override `-isEqual:` return `None` so dictionary lookups still dispatch through
/// their custom equality implementation.
pub fn plain_units(object: Id) -> Option<*const [u16]> {
    if object == 0 || CLASSES.get().is_none() {
        return None;
    }
    static IS_EQUAL: OnceLock<Sel> = OnceLock::new();
    let selector = *IS_EQUAL.get_or_init(|| runtime::sel("isEqual:"));
    let is_string_subclass = {
        let runtime_state = lock();
        runtime_state.is_subclass(runtime_state.class_of(object), string_class())
    };
    // Through imp_for, so a subclass's +initialize has run (it may add its own -isEqual:).
    let plain = is_string_subclass
        && runtime::imp_for(object, selector) == Some(operations::is_equal as usize)
        && other_storage::keeps_our_text(object);
    plain.then(|| unsafe { (*text(object)).units.as_slice() as *const [u16] })
}

/// Memoized `plain_units` for repeated dictionary key lookups across the same key classes.
pub fn plain_units_memo(object: Id, memo: &mut Vec<(usize, bool)>) -> Option<*const [u16]> {
    if object == 0 || CLASSES.get().is_none() {
        return None;
    }
    let class = unsafe { *(object as *const usize) };
    let plain = match memo.iter().find(|(cached_class, _)| *cached_class == class) {
        Some(&(_, plain)) => plain,
        None => {
            let plain = plain_units(object).is_some();
            memo.push((class, plain));
            plain
        }
    };
    plain.then(|| unsafe { (*text(object)).units.as_slice() as *const [u16] })
}

/// Computes Apple's `__CFStringHash` (CoreFoundation 6.1) for an `NSString`.
///
/// Starts from the length, hashes four UTF-16 units at a time with fixed multipliers, processes any
/// tail units, and folds the length-shifted hash back in.
///
/// Strings longer than 96 characters hash only their first 32, middle 32, and last 32 units so cost
/// stays bounded and dictionary enumeration order matches Apple's `CFBasicHash`.
pub fn cf_hash(object: Id) -> u64 {
    if object != 0 && other_storage::keeps_our_text(object) {
        // SAFETY: the text belongs to the object, which stays as long as this call.
        return cf_hash_units(unsafe { &(*text(object)).units });
    }
    cf_hash_units(&units(object))
}

/// The same hash over UTF-16 units already in hand (`CFStringHashCString` and friends).
pub(crate) fn cf_hash_units(units: &[u16]) -> u64 {
    let length = units.len();
    let mut hash = length as u64;
    if length > LONG_HASH_THRESHOLD {
        let middle = length / 2;
        for part in [
            &units[..HASH_EDGE_WINDOW],
            &units[middle - HASH_MIDDLE_HALF..middle + HASH_MIDDLE_HALF],
            &units[length - HASH_EDGE_WINDOW..],
        ] {
            hash = hash_fours(hash, part);
        }
    } else {
        hash = hash_fours(hash, &units[..length - length % 4]);
        for &unit in &units[length - length % 4..] {
            hash = hash.wrapping_mul(HASH_STEP_MULTIPLIER).wrapping_add(unit as u64);
        }
    }
    hash.wrapping_add(hash << (length & 31))
}

pub(super) fn string_class() -> Class {
    CLASSES.get().unwrap()[0]
}

pub(super) fn mutable_class() -> Class {
    CLASSES.get().unwrap()[1]
}

pub(super) fn constant_class() -> Class {
    CLASSES.get().unwrap()[2]
}

pub(super) fn string_class_for(class: Class) -> Class {
    if lock().is_subclass(class, mutable_class()) {
        mutable_class()
    } else {
        string_class()
    }
}

pub(super) fn make_in(class: Class, value: &str) -> Id {
    let object = runtime::alloc_instance(class);
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut Text) = Box::into_raw(Box::new(Text::new(value))) };
    object
}

fn string_of(object: Id) -> String {
    if other_storage::keeps_our_text(object) {
        unsafe { (*text(object)).string() }
    } else {
        String::from_utf16_lossy(&other_storage::units_by_message(object))
    }
}

pub(super) fn set(object: Id, value: Vec<u16>) {
    if !other_storage::keeps_our_text(object) {
        if !other_storage::replace_by_message(object, &value) {
            crate::log!("NSString: {object:#x} keeps its text its own way and can't be changed");
        }
        return;
    }
    unsafe {
        let storage = text(object);
        (*storage).units = value;
        (*storage).utf8 = None;
    }
}

/// Where one of our strings holds its UTF-16 units; `None` for a class with its own storage.
pub(crate) fn units_pointer(object: Id) -> Option<*const u16> {
    other_storage::keeps_our_text(object).then(|| unsafe { (*text(object)).units.as_ptr() })
}

/// A copy of any string's UTF-16 units.
pub(crate) fn units(object: Id) -> Vec<u16> {
    if object == 0 {
        return Vec::new();
    }
    if !other_storage::keeps_our_text(object) {
        return other_storage::units_by_message(object);
    }
    unsafe { (*text(object)).units.clone() }
}

/// Hashes groups of four UTF-16 code units, continuing from `hash`.
fn hash_fours(mut hash: u64, units: &[u16]) -> u64 {
    for group in units.chunks_exact(4) {
        hash = hash
            .wrapping_mul(HASH_GROUP_MULTIPLIER)
            .wrapping_add((group[0] as u64).wrapping_mul(HASH_FIRST_MULTIPLIER))
            .wrapping_add((group[1] as u64).wrapping_mul(HASH_SECOND_MULTIPLIER))
            .wrapping_add((group[2] as u64).wrapping_mul(HASH_STEP_MULTIPLIER))
            .wrapping_add(group[3] as u64);
    }
    hash
}
