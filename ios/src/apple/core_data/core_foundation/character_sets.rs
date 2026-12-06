//! CoreFoundation `CFCharacterSet` bridge over `NSCharacterSet` and `NSMutableCharacterSet`.
//!
//! Used by `super::register` at startup to expose all 21 `CFCharacterSet*` functions directly
//! over Foundation's toll-free bridged character-set classes.
//!
//! Uses `super::CFRange`, `crate::apple::core_data::{data, string}`,
//! `crate::apple::shared::type_ids`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: predefined-set constants, `register`, range-method dispatch helper, and
//! all 21 `CFCharacterSet*` C entry points.

use std::sync::OnceLock;

use super::CFRange;
use crate::apple::core_data::{data, string};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const PREDEFINED_CONTROL: isize = 1;
const PREDEFINED_WHITESPACE: isize = 2;
const PREDEFINED_WHITESPACE_AND_NEWLINE: isize = 3;
const PREDEFINED_DECIMAL_DIGIT: isize = 4;
const PREDEFINED_LETTER: isize = 5;
const PREDEFINED_LOWERCASE_LETTER: isize = 6;
const PREDEFINED_UPPERCASE_LETTER: isize = 7;
const PREDEFINED_NON_BASE: isize = 8;
const PREDEFINED_DECOMPOSABLE: isize = 9;
const PREDEFINED_ALPHA_NUMERIC: isize = 10;
const PREDEFINED_PUNCTUATION: isize = 11;
const PREDEFINED_ILLEGAL: isize = 12;
const PREDEFINED_CAPITALIZED_LETTER: isize = 13;
const PREDEFINED_SYMBOL: isize = 14;
const PREDEFINED_NEWLINE: isize = 15;

static CHARACTER_SET_TYPE_ID: OnceLock<usize> = OnceLock::new();

/// Registers all 21 `CFCharacterSet*` C functions and the runtime type ID.
pub(super) fn register(registry: &mut Registry) {
    let character_set_class = runtime::class_named("NSCharacterSet");
    if character_set_class != 0 {
        CHARACTER_SET_TYPE_ID.set(type_ids::register(character_set_class)).ok();
    }

    registry.function(
        "CFCharacterSetAddCharactersInRange",
        cf_character_set_add_characters_in_range as usize,
    );
    registry.function(
        "CFCharacterSetAddCharactersInString",
        cf_character_set_add_characters_in_string as usize,
    );
    registry.function(
        "CFCharacterSetCreateBitmapRepresentation",
        cf_character_set_create_bitmap as usize,
    );
    registry.function("CFCharacterSetCreateCopy", cf_character_set_create_copy as usize);
    registry.function(
        "CFCharacterSetCreateInvertedSet",
        cf_character_set_create_inverted_set as usize,
    );
    registry.function("CFCharacterSetCreateMutable", cf_character_set_create_mutable as usize);
    registry.function(
        "CFCharacterSetCreateMutableCopy",
        cf_character_set_create_mutable_copy as usize,
    );
    registry.function(
        "CFCharacterSetCreateWithBitmapRepresentation",
        cf_character_set_create_with_bitmap as usize,
    );
    registry.function(
        "CFCharacterSetCreateWithCharactersInRange",
        cf_character_set_create_with_range as usize,
    );
    registry.function(
        "CFCharacterSetCreateWithCharactersInString",
        cf_character_set_create_with_string as usize,
    );
    registry.function("CFCharacterSetGetPredefined", cf_character_set_get_predefined as usize);
    registry.function("CFCharacterSetGetTypeID", cf_character_set_get_type_id as usize);
    registry.function(
        "CFCharacterSetHasMemberInPlane",
        cf_character_set_has_member_in_plane as usize,
    );
    registry.function("CFCharacterSetIntersect", cf_character_set_intersect as usize);
    registry.function("CFCharacterSetInvert", cf_character_set_invert as usize);
    registry.function(
        "CFCharacterSetIsCharacterMember",
        cf_character_set_is_character_member as usize,
    );
    registry.function(
        "CFCharacterSetIsLongCharacterMember",
        cf_character_set_is_long_character_member as usize,
    );
    registry.function(
        "CFCharacterSetIsSupersetOfSet",
        cf_character_set_is_superset_of_set as usize,
    );
    registry.function(
        "CFCharacterSetRemoveCharactersInRange",
        cf_character_set_remove_characters_in_range as usize,
    );
    registry.function(
        "CFCharacterSetRemoveCharactersInString",
        cf_character_set_remove_characters_in_string as usize,
    );
    registry.function("CFCharacterSetUnion", cf_character_set_union as usize);
}

fn send_range_method(target: Id, name: &str, range: CFRange) -> Id {
    if target == 0 {
        return 0;
    }
    let foundation_range = string::Range {
        location: range.location.max(0) as usize,
        length: range.length.max(0) as usize,
    };
    let selector = runtime::sel(name);
    let Some(imp) = runtime::imp_for(target, selector) else {
        return 0;
    };
    let method: extern "C" fn(Id, runtime::Sel, string::Range) -> Id = unsafe { std::mem::transmute(imp) };
    method(target, selector, foundation_range)
}

extern "C" fn cf_character_set_get_type_id() -> usize {
    *CHARACTER_SET_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_character_set_get_predefined(identifier: isize) -> Id {
    let selector = match identifier {
        PREDEFINED_CONTROL => "controlCharacterSet",
        PREDEFINED_WHITESPACE => "whitespaceCharacterSet",
        PREDEFINED_WHITESPACE_AND_NEWLINE => "whitespaceAndNewlineCharacterSet",
        PREDEFINED_DECIMAL_DIGIT => "decimalDigitCharacterSet",
        PREDEFINED_LETTER => "letterCharacterSet",
        PREDEFINED_LOWERCASE_LETTER => "lowercaseLetterCharacterSet",
        PREDEFINED_UPPERCASE_LETTER => "uppercaseLetterCharacterSet",
        PREDEFINED_NON_BASE => "nonBaseCharacterSet",
        PREDEFINED_DECOMPOSABLE => "decomposableCharacterSet",
        PREDEFINED_ALPHA_NUMERIC => "alphanumericCharacterSet",
        PREDEFINED_PUNCTUATION => "punctuationCharacterSet",
        PREDEFINED_ILLEGAL => "illegalCharacterSet",
        PREDEFINED_CAPITALIZED_LETTER => "capitalizedLetterCharacterSet",
        PREDEFINED_SYMBOL => "symbolCharacterSet",
        PREDEFINED_NEWLINE => "newlineCharacterSet",
        _ => return 0,
    };
    runtime::send(runtime::class_named("NSCharacterSet"), selector, &[])
}

extern "C" fn cf_character_set_create_with_range(_allocator: usize, range: CFRange) -> Id {
    send_range_method(runtime::class_named("NSCharacterSet"), "characterSetWithRange:", range)
}

extern "C" fn cf_character_set_create_with_string(_allocator: usize, text: Id) -> Id {
    runtime::send(
        runtime::class_named("NSCharacterSet"),
        "characterSetWithCharactersInString:",
        &[text],
    )
}

extern "C" fn cf_character_set_create_with_bitmap(_allocator: usize, bitmap: Id) -> Id {
    runtime::send(
        runtime::class_named("NSCharacterSet"),
        "characterSetWithBitmapRepresentation:",
        &[bitmap],
    )
}

extern "C" fn cf_character_set_create_inverted_set(_allocator: usize, set: Id) -> Id {
    if set == 0 {
        0
    } else {
        runtime::send(set, "invertedSet", &[])
    }
}

extern "C" fn cf_character_set_create_copy(_allocator: usize, set: Id) -> Id {
    if set == 0 {
        0
    } else {
        runtime::send(set, "copyWithZone:", &[0])
    }
}

extern "C" fn cf_character_set_create_mutable(_allocator: usize) -> Id {
    let instance = runtime::send(runtime::class_named("NSMutableCharacterSet"), "alloc", &[]);
    runtime::send(instance, "init", &[])
}

extern "C" fn cf_character_set_create_mutable_copy(_allocator: usize, set: Id) -> Id {
    if set == 0 {
        cf_character_set_create_mutable(0)
    } else {
        runtime::send(set, "mutableCopyWithZone:", &[0])
    }
}

extern "C" fn cf_character_set_create_bitmap(_allocator: usize, set: Id) -> Id {
    if set == 0 {
        return data::make(&[]);
    }
    let bitmap = runtime::send(set, "bitmapRepresentation", &[]);
    data::make(&data::bytes(bitmap))
}

extern "C" fn cf_character_set_is_character_member(set: Id, character: u16) -> bool {
    set != 0 && runtime::send(set, "characterIsMember:", &[character as usize]) as u8 != 0
}

extern "C" fn cf_character_set_is_long_character_member(set: Id, character: u32) -> bool {
    set != 0 && runtime::send(set, "longCharacterIsMember:", &[character as usize]) as u8 != 0
}

extern "C" fn cf_character_set_is_superset_of_set(set: Id, other: Id) -> bool {
    set != 0 && other != 0 && runtime::send(set, "isSupersetOfSet:", &[other]) as u8 != 0
}

extern "C" fn cf_character_set_has_member_in_plane(set: Id, plane: isize) -> bool {
    if set == 0 || !(0..=16).contains(&plane) {
        return false;
    }
    runtime::send(set, "hasMemberInPlane:", &[plane as usize]) as u8 != 0
}

extern "C" fn cf_character_set_add_characters_in_range(set: Id, range: CFRange) {
    send_range_method(set, "addCharactersInRange:", range);
}

extern "C" fn cf_character_set_remove_characters_in_range(set: Id, range: CFRange) {
    send_range_method(set, "removeCharactersInRange:", range);
}

extern "C" fn cf_character_set_add_characters_in_string(set: Id, text: Id) {
    if set != 0 && text != 0 {
        runtime::send(set, "addCharactersInString:", &[text]);
    }
}

extern "C" fn cf_character_set_remove_characters_in_string(set: Id, text: Id) {
    if set != 0 && text != 0 {
        runtime::send(set, "removeCharactersInString:", &[text]);
    }
}

extern "C" fn cf_character_set_union(set: Id, other: Id) {
    if set != 0 && other != 0 {
        runtime::send(set, "formUnionWithCharacterSet:", &[other]);
    }
}

extern "C" fn cf_character_set_intersect(set: Id, other: Id) {
    if set != 0 && other != 0 {
        runtime::send(set, "formIntersectionWithCharacterSet:", &[other]);
    }
}

extern "C" fn cf_character_set_invert(set: Id) {
    if set != 0 {
        runtime::send(set, "invert", &[]);
    }
}
