//! Objective-C `NSCharacterSet` and `NSMutableCharacterSet` stand-in classes.
//!
//! Used by `super::register` to define both classes, by `super::{string_methods, text_scanner}`
//! to unwrap and build character-set objects, and by `core_data::string` via `set()`.
//!
//! Uses `super::sets::{Builtin, Set}`, `crate::apple::core_data::{data, string}`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: layout and bitmap constants, public `set()` unwrap helper, sibling
//! registration and factory helpers, built-in set factories, and Objective-C instance methods.

use std::sync::OnceLock;

use super::sets::{Builtin, Set};
use crate::apple::core_data::{data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

const CHARACTER_SET_INSTANCE_SIZE: usize = 16;
const PAYLOAD_OFFSET: usize = 8;
const BITMAP_PLANE_BYTES: usize = 8192;
const BITS_PER_BYTE: usize = 8;
const PLANE_SIZE: u32 = 0x1_0000;
const FIRST_TWO_PLANES_END: u32 = 0x2_0000;

static CLASSES: OnceLock<(Class, Class)> = OnceLock::new();

/// Returns a copy of the `Set` behind an `NSCharacterSet` object (empty for nil or other types).
pub fn set(object: Id) -> Set {
    if object == 0 {
        return Set::Ranges(Vec::new());
    }
    let (base, _) = *CLASSES.get().unwrap();
    let is_set = {
        let runtime_state = lock();
        runtime_state.is_subclass(runtime_state.class_of(object), base)
    };
    if is_set {
        set_of(object).clone()
    } else {
        Set::Ranges(Vec::new())
    }
}

pub(super) fn base_class() -> Class {
    CLASSES.get().unwrap().0
}

pub(super) fn make_set(class: Class, value: Set) -> Id {
    let object = runtime::alloc_instance(class);
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut Set) = Box::into_raw(Box::new(value)) };
    object
}

pub(super) fn register() {
    let base = define_class("NSCharacterSet", "NSObject", CHARACTER_SET_INSTANCE_SIZE);
    let mutable = define_class("NSMutableCharacterSet", "NSCharacterSet", CHARACTER_SET_INSTANCE_SIZE);
    CLASSES.set((base, mutable)).ok();
    class_methods(
        base,
        &[
            ("whitespaceCharacterSet", character_set_whitespace as usize),
            (
                "whitespaceAndNewlineCharacterSet",
                character_set_whitespace_newline as usize,
            ),
            ("newlineCharacterSet", character_set_newline as usize),
            ("decimalDigitCharacterSet", character_set_digits as usize),
            ("letterCharacterSet", character_set_letters as usize),
            ("lowercaseLetterCharacterSet", character_set_lowercase as usize),
            ("uppercaseLetterCharacterSet", character_set_uppercase as usize),
            ("capitalizedLetterCharacterSet", character_set_capitalized as usize),
            ("alphanumericCharacterSet", character_set_alphanumeric as usize),
            ("punctuationCharacterSet", character_set_punctuation as usize),
            ("symbolCharacterSet", character_set_symbols as usize),
            ("controlCharacterSet", character_set_control as usize),
            ("nonBaseCharacterSet", character_set_non_base as usize),
            ("decomposableCharacterSet", character_set_decomposable as usize),
            ("illegalCharacterSet", character_set_illegal as usize),
            ("URLQueryAllowedCharacterSet", character_set_url_query as usize),
            ("URLPathAllowedCharacterSet", character_set_url_path as usize),
            ("URLHostAllowedCharacterSet", character_set_url_host as usize),
            ("URLFragmentAllowedCharacterSet", character_set_url_fragment as usize),
            ("URLUserAllowedCharacterSet", character_set_url_user as usize),
            ("URLPasswordAllowedCharacterSet", character_set_url_password as usize),
            (
                "characterSetWithCharactersInString:",
                character_set_with_string as usize,
            ),
            ("characterSetWithRange:", character_set_with_range as usize),
            (
                "characterSetWithBitmapRepresentation:",
                character_set_with_bitmap as usize,
            ),
        ],
    );
    methods(
        base,
        &[
            ("init", character_set_init as usize),
            ("characterIsMember:", character_set_is_member as usize),
            ("longCharacterIsMember:", character_set_long_is_member as usize),
            ("invertedSet", character_set_inverted as usize),
            ("isSupersetOfSet:", character_set_is_superset as usize),
            ("hasMemberInPlane:", character_set_has_member_in_plane as usize),
            ("bitmapRepresentation", character_set_bitmap as usize),
            ("copyWithZone:", character_set_copy as usize),
            ("mutableCopyWithZone:", character_set_mutable_copy as usize),
        ],
    );
    methods(
        mutable,
        &[
            ("addCharactersInString:", mutable_set_add_string as usize),
            ("removeCharactersInString:", mutable_set_remove_string as usize),
            ("addCharactersInRange:", mutable_set_add_range as usize),
            ("removeCharactersInRange:", mutable_set_remove_range as usize),
            ("formUnionWithCharacterSet:", mutable_set_union as usize),
            ("formIntersectionWithCharacterSet:", mutable_set_intersection as usize),
            ("invert", mutable_set_invert as usize),
        ],
    );
}

fn set_of(object: Id) -> &'static mut Set {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut Set;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(Set::Ranges(Vec::new())));
        }
        &mut **slot
    }
}

fn class_for(class: Class) -> Class {
    let (base, mutable) = *CLASSES.get().unwrap();
    let runtime_state = lock();
    if runtime_state.is_subclass(class, mutable) {
        class
    } else {
        base
    }
}

macro_rules! builtin_set {
    ($name:ident, $kind:expr) => {
        extern "C" fn $name(class: Class, _: Sel) -> Id {
            make_set(class_for(class), Set::Builtin($kind))
        }
    };
}

builtin_set!(character_set_whitespace, Builtin::Whitespace);
builtin_set!(character_set_whitespace_newline, Builtin::WhitespaceAndNewline);
builtin_set!(character_set_newline, Builtin::Newline);
builtin_set!(character_set_digits, Builtin::DecimalDigit);
builtin_set!(character_set_letters, Builtin::Letter);
builtin_set!(character_set_lowercase, Builtin::Lowercase);
builtin_set!(character_set_uppercase, Builtin::Uppercase);
builtin_set!(character_set_capitalized, Builtin::Capitalized);
builtin_set!(character_set_alphanumeric, Builtin::Alphanumeric);
builtin_set!(character_set_punctuation, Builtin::Punctuation);
builtin_set!(character_set_symbols, Builtin::Symbol);
builtin_set!(character_set_control, Builtin::Control);
builtin_set!(character_set_non_base, Builtin::NonBase);
builtin_set!(character_set_decomposable, Builtin::Decomposable);
builtin_set!(character_set_illegal, Builtin::Illegal);
builtin_set!(character_set_url_query, Builtin::UrlQuery);
builtin_set!(character_set_url_path, Builtin::UrlPath);
builtin_set!(character_set_url_host, Builtin::UrlHost);
builtin_set!(character_set_url_fragment, Builtin::UrlFragment);
builtin_set!(character_set_url_user, Builtin::UrlUser);
builtin_set!(character_set_url_password, Builtin::UrlPassword);

extern "C" fn character_set_with_string(class: Class, _: Sel, text: Id) -> Id {
    make_set(class_for(class), Set::of_text(&string::get(text)))
}

fn range_set(range: string::Range) -> Set {
    if range.length == 0 {
        return Set::Ranges(Vec::new());
    }
    Set::Ranges(vec![(
        range.location as u32,
        (range.location + range.length - 1) as u32,
    )])
}

extern "C" fn character_set_with_range(class: Class, _: Sel, range: string::Range) -> Id {
    make_set(class_for(class), range_set(range))
}

extern "C" fn character_set_with_bitmap(class: Class, _: Sel, bitmap: Id) -> Id {
    let bytes = data::bytes(bitmap);
    let mut ranges = Vec::new();
    for (index, byte) in bytes.iter().enumerate().take(BITMAP_PLANE_BYTES) {
        for bit in 0..BITS_PER_BYTE {
            if byte & (1 << bit) != 0 {
                let code = (index * BITS_PER_BYTE + bit) as u32;
                ranges.push((code, code));
            }
        }
    }
    make_set(class_for(class), Set::Ranges(ranges))
}

extern "C" fn character_set_init(this: Id, _: Sel) -> Id {
    set_of(this);
    this
}

extern "C" fn character_set_is_member(this: Id, _: Sel, unit: u16) -> bool {
    set_of(this).contains_unit(unit)
}

extern "C" fn character_set_long_is_member(this: Id, _: Sel, code: u32) -> bool {
    set_of(this).contains(code)
}

extern "C" fn character_set_inverted(this: Id, _: Sel) -> Id {
    make_set(CLASSES.get().unwrap().0, Set::Not(Box::new(set_of(this).clone())))
}

extern "C" fn character_set_is_superset(this: Id, _: Sel, other: Id) -> bool {
    let (mine, theirs) = (set_of(this).clone(), set(other));
    (0..=0xFFFFu32)
        .chain(PLANE_SIZE..FIRST_TWO_PLANES_END)
        .all(|code| !theirs.contains(code) || mine.contains(code))
}

extern "C" fn character_set_has_member_in_plane(this: Id, _: Sel, plane: u8) -> bool {
    let start = plane as u32 * PLANE_SIZE;
    let current = set_of(this).clone();
    (start..start + PLANE_SIZE).any(|code| current.contains(code))
}

extern "C" fn character_set_bitmap(this: Id, _: Sel) -> Id {
    let current = set_of(this).clone();
    let mut bytes = vec![0u8; BITMAP_PLANE_BYTES];
    for code in 0..PLANE_SIZE {
        if current.contains(code) {
            bytes[(code / BITS_PER_BYTE as u32) as usize] |= 1 << (code % BITS_PER_BYTE as u32);
        }
    }
    counted::autorelease(data::make(&bytes))
}

extern "C" fn character_set_copy(this: Id, _: Sel, _zone: usize) -> Id {
    make_set(CLASSES.get().unwrap().0, set_of(this).clone())
}

extern "C" fn character_set_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    make_set(CLASSES.get().unwrap().1, set_of(this).clone())
}

fn change(this: Id, transform: impl FnOnce(Set) -> Set) {
    let current = std::mem::replace(set_of(this), Set::Ranges(Vec::new()));
    *set_of(this) = transform(current);
}

extern "C" fn mutable_set_add_string(this: Id, _: Sel, text: Id) {
    let extra = Set::of_text(&string::get(text));
    change(this, |current| Set::Union(vec![current, extra]));
}

extern "C" fn mutable_set_remove_string(this: Id, _: Sel, text: Id) {
    let gone = Set::of_text(&string::get(text));
    change(this, |current| {
        Set::Intersection(vec![current, Set::Not(Box::new(gone))])
    });
}

extern "C" fn mutable_set_add_range(this: Id, _: Sel, range: string::Range) {
    let extra = range_set(range);
    change(this, |current| Set::Union(vec![current, extra]));
}

extern "C" fn mutable_set_remove_range(this: Id, _: Sel, range: string::Range) {
    let gone = range_set(range);
    change(this, |current| {
        Set::Intersection(vec![current, Set::Not(Box::new(gone))])
    });
}

extern "C" fn mutable_set_union(this: Id, _: Sel, other: Id) {
    let other_set = set(other);
    change(this, |current| Set::Union(vec![current, other_set]));
}

extern "C" fn mutable_set_intersection(this: Id, _: Sel, other: Id) {
    let other_set = set(other);
    change(this, |current| Set::Intersection(vec![current, other_set]));
}

extern "C" fn mutable_set_invert(this: Id, _: Sel) {
    change(this, |current| Set::Not(Box::new(current)));
}
