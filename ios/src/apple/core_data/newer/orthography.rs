//! `NSOrthography`: which languages a text is written in, by their writings.
//!
//! Used by `super::register`; results of a text check carry one. Uses `core_data::{unicode, collections, string}` and
//! `shared::{object, properties}`.
//!
//! Main parts, in order: the keys, `register`, making one, what it says, and keeping one in an archive.

use crate::apple::core_data::{collections, string, unicode};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const SCRIPT: &str = "dominantScript";
const MAP: &str = "languageMap";
/// What Apple says of a language or writing it does not know.
const UNKNOWN_LANGUAGE: &str = "und";
const UNKNOWN_SCRIPT: &str = "Zyyy";

pub(super) fn register() {
    let class = define_class("NSOrthography", "NSObject", 8);
    class_methods(
        class,
        &[
            ("orthographyWithDominantScript:languageMap:", with_script as usize),
            ("defaultOrthographyForLanguage:", for_language as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithDominantScript:languageMap:", init_with_script as usize),
            (SCRIPT, dominant_script as usize),
            (MAP, language_map as usize),
            ("dominantLanguage", dominant_language as usize),
            ("allScripts", all_scripts as usize),
            ("allLanguages", all_languages as usize),
            ("languagesForScript:", languages_for as usize),
            ("dominantLanguageForScript:", dominant_language_for as usize),
            ("copyWithZone:", copy as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
        ],
    );
}

fn told(this: Id, name: &'static str) -> Id {
    property_get(this, name).unwrap_or(0) as Id
}

// ----- Making one -----

extern "C" fn with_script(class: Class, selector: Sel, script: Id, map: Id) -> Id {
    let made = init_with_script(runtime::alloc_instance(class), selector, script, map);
    runtime::send(made, "autorelease", &[])
}

extern "C" fn init_with_script(this: Id, _: Sel, script: Id, map: Id) -> Id {
    let copied = |object: Id| match object {
        0 => 0,
        object => runtime::send(runtime::send(object, "copy", &[]), "autorelease", &[]),
    };
    property_set_object(this, SCRIPT, copied(script));
    property_set_object(this, MAP, copied(map));
    this
}

/// The writing a language normally uses: "ja" is "Jpan", "sr-Latn" is "Latn".
extern "C" fn for_language(class: Class, selector: Sel, language: Id) -> Id {
    let name = string::get(language);
    let whole = unicode::likely_locale(&name).unwrap_or_default();
    let is_script = |part: &&str| part.len() == 4 && part.bytes().all(|letter| letter.is_ascii_alphabetic());
    let script = whole.split(['_', '-']).find(is_script).unwrap_or(UNKNOWN_SCRIPT);
    let script = string::hand_out(script);
    let languages = collections::array_autoreleased(&[string::hand_out(&name)]);
    with_script(
        class,
        selector,
        script,
        collections::dictionary_from(&[(script, languages)]),
    )
}

// ----- What it says -----

extern "C" fn dominant_script(this: Id, _: Sel) -> Id {
    told(this, SCRIPT)
}

extern "C" fn language_map(this: Id, _: Sel) -> Id {
    told(this, MAP)
}

extern "C" fn dominant_language(this: Id, selector: Sel) -> Id {
    match dominant_language_for(this, selector, told(this, SCRIPT)) {
        0 => string::hand_out(UNKNOWN_LANGUAGE),
        language => language,
    }
}

extern "C" fn all_scripts(this: Id, _: Sel) -> Id {
    runtime::send(told(this, MAP), "allKeys", &[])
}

extern "C" fn all_languages(this: Id, _: Sel) -> Id {
    let lists = collections::array_items(runtime::send(told(this, MAP), "allValues", &[]));
    let languages: Vec<Id> = lists.into_iter().flat_map(collections::array_items).collect();
    collections::array_from(&languages)
}

extern "C" fn languages_for(this: Id, _: Sel, script: Id) -> Id {
    match script {
        0 => 0,
        script => runtime::send(told(this, MAP), "objectForKey:", &[script]),
    }
}

extern "C" fn dominant_language_for(this: Id, selector: Sel, script: Id) -> Id {
    let languages = languages_for(this, selector, script);
    collections::array_items(languages).first().copied().unwrap_or(0)
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 || !runtime::is_kind_of(other, runtime::class_named("NSOrthography")) {
        return false;
    }
    let same = |name| {
        let (one, two) = (told(this, name), told(other, name));
        one == two || (one != 0 && runtime::send(one, "isEqual:", &[two]) & 0xFF != 0)
    };
    this == other || (same(SCRIPT) && same(MAP))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    match told(this, SCRIPT) {
        0 => 0,
        script => runtime::send(script, "hash", &[]),
    }
}

/// It never changes, so a copy is the object itself.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    runtime::send(this, "retain", &[])
}

// ----- Archives -----

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    for name in [SCRIPT, MAP] {
        runtime::send(
            coder,
            "encodeObject:forKey:",
            &[told(this, name), string::hand_out(name)],
        );
    }
}

extern "C" fn init_with_coder(this: Id, selector: Sel, coder: Id) -> Id {
    let read = |name: &str| runtime::send(coder, "decodeObjectForKey:", &[string::hand_out(name)]);
    init_with_script(this, selector, read(SCRIPT), read(MAP))
}
