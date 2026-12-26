//! `NSTextTab`: one place where a tab ends.
//!
//! Used by `super::style` and `crate::apple::core_data::rich_text`.
//! Uses `crate::apple::core_data::{collections, string}` and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, making one from Rust, and the class's own messages.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const ALIGNMENT: &str = "tab.alignment";
const LOCATION: &str = "tab.location";
const OPTIONS: &str = "tab.options";
/// The letters `description` ends in: left, middle, right, both edges, by language.
const LETTERS: [&str; 5] = ["L", "C", "R", "J", "N"];

pub(super) fn register() {
    let class = define_class("NSTextTab", "NSObject", 8);
    class_methods(
        class,
        &[
            ("columnTerminatorsForLocale:", column_terminators as usize),
            ("supportsSecureCoding", supports_secure_coding as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithTextAlignment:location:options:", init as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("encodeWithCoder:", encode_with_coder as usize),
            ("alignment", alignment as usize),
            ("location", location as usize),
            ("options", options as usize),
            ("copyWithZone:", copy as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", description as usize),
        ],
    );
}

/// A new tab `place` points from the edge.
pub(in crate::apple::core_data) fn make(kind: isize, place: f64, choices: Id) -> Id {
    let tab = runtime::send(runtime::class_named("NSTextTab"), "alloc", &[]);
    init(tab, 0, kind, place, choices)
}

pub(in crate::apple::core_data) extern "C" fn alignment(this: Id, _: Sel) -> isize {
    property_get(this, ALIGNMENT).unwrap_or(0) as isize
}

pub(in crate::apple::core_data) extern "C" fn location(this: Id, _: Sel) -> f64 {
    property_get(this, LOCATION).map_or(0.0, f64::from_bits)
}

extern "C" fn init(this: Id, _: Sel, kind: isize, place: f64, choices: Id) -> Id {
    property_set(this, ALIGNMENT, kind as u64);
    property_set(this, LOCATION, place.to_bits());
    if choices != 0 {
        let copy = runtime::send(choices, "copy", &[]);
        property_set_object(this, OPTIONS, copy);
        counted::release_extra_copy(copy);
    }
    this
}

pub(in crate::apple::core_data) extern "C" fn options(this: Id, _: Sel) -> Id {
    match property_get(this, OPTIONS).unwrap_or(0) as Id {
        0 => counted::autorelease(collections::dictionary_from(&[])),
        kept => kept,
    }
}

/// What ends a number's whole part in this language.
extern "C" fn column_terminators(_: Class, _: Sel, locale: Id) -> Id {
    let point = match locale {
        0 => 0,
        _ => runtime::send(
            locale,
            "objectForKey:",
            &[string::hand_out("kCFLocaleDecimalSeparatorKey")],
        ),
    };
    let point = if point == 0 { string::hand_out(".") } else { point };
    let class = runtime::class_named("NSCharacterSet");
    runtime::send(class, "characterSetWithCharactersInString:", &[point])
}

extern "C" fn supports_secure_coding(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn encode_with_coder(this: Id, _: Sel, coder: Id) {
    let place = collections::number_float(location(this, 0));
    runtime::send(coder, "encodeObject:forKey:", &[place, string::hand_out("NSLocation")]);
    counted::release(place);
    let kind = alignment(this, 0) as usize;
    runtime::send(coder, "encodeInteger:forKey:", &[kind, string::hand_out("NSAlignment")]);
    let choices = property_get(this, OPTIONS).unwrap_or(0) as Id;
    runtime::send(coder, "encodeObject:forKey:", &[choices, string::hand_out("NSOptions")]);
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let object = |key: &str| {
        let classes = ["NSNumber", "NSDictionary", "NSString", "NSCharacterSet"];
        collections::saved_object(coder, key, &classes)
    };
    let kind = runtime::send(coder, "decodeIntegerForKey:", &[string::hand_out("NSAlignment")]);
    let place = object("NSLocation");
    let place = if place == 0 {
        0.0
    } else {
        collections::number_as_f64(place)
    };
    init(this, 0, kind as isize, place, object("NSOptions"))
}

/// Tabs never change, so a copy is the same one.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other
        || (runtime::is_kind_of(other, runtime::class_named("NSTextTab"))
            && alignment(this, 0) == alignment(other, 0)
            && location(this, 0) == location(other, 0)
            && runtime::send(options(this, 0), "isEqual:", &[options(other, 0)]) & 0xFF != 0)
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    location(this, 0).to_bits() as usize ^ alignment(this, 0) as usize
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let letter = LETTERS.get(alignment(this, 0) as usize).unwrap_or(&"L");
    let choices = match property_get(this, OPTIONS).unwrap_or(0) as Id {
        0 => String::new(),
        choices if collections::dictionary_pairs(choices).is_empty() => String::new(),
        choices => string::describe(choices),
    };
    string::hand_out(&format!("{}{letter}{choices}", location(this, 0)))
}
