//! Braille: the pins of a display, and the alphabets print is turned into.
//!
//! Used by `super::register`.
//! No braille display or alphabet is on this phone: like an iPhone without them, there are no tables, and
//! a translator gives an empty result. Uses `shared::described` for the classes.
//!
//! Main parts, in order: the tables of classes, `register`, the tables' answers, and the pins.

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Fill, Nothing};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const PINS: &str = "pins";

const CLASSES: &[Described] = &[
    Described {
        name: "AXBrailleMap",
        properties: &[(PINS, Strong)],
        ..BARE
    },
    Described {
        name: "AXBrailleTable",
        properties: &[
            ("identifier", Copied),
            ("localizedName", Copied),
            ("providerIdentifier", Copied),
            ("localizedProviderName", Copied),
            ("language", Copied),
            ("locales", Copied),
            ("isEightDot", Flag(false)),
        ],
        of_class: &[("defaultTableForLocale:", Nothing)],
        of_object: &[("initWithIdentifier:", Nothing)],
        ..BARE
    },
    Described {
        name: "AXBrailleTranslationResult",
        properties: &[("resultString", Copied), ("locationMap", Copied)],
        ..BARE
    },
    Described {
        name: "AXBrailleTranslator",
        properties: &[("brailleTable", Strong)],
        of_object: &[("initWithBrailleTable:", Fill(&["brailleTable"]))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    class_methods(
        runtime::class_named("AXBrailleTable"),
        &[
            ("supportedLocales", nothing_there as usize),
            ("languageAgnosticTables", nothing_there as usize),
            ("tablesForLocale:", nothing_there as usize),
        ],
    );
    methods(
        runtime::class_named("AXBrailleTranslator"),
        &[
            ("translatePrintText:", empty_result as usize),
            ("backTranslateBraille:", empty_result as usize),
        ],
    );
    let map = runtime::class_named("AXBrailleMap");
    class_methods(map, &[("supportsSecureCoding", yes as usize)]);
    methods(
        map,
        &[
            ("dimensions", dimensions as usize),
            ("setHeight:atPoint:", set_height as usize),
            ("heightAtPoint:", height as usize),
            ("presentImage:", present_picture as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", init_with_coder as usize),
        ],
    );
}

extern "C" fn yes(_: Class, _: Sel) -> bool {
    true
}

// ----- Tables -----

extern "C" fn nothing_there(_: Class, _: Sel) -> Id {
    counted::autorelease(extras::set_from(&[]))
}

extern "C" fn empty_result(_: Id, _: Sel, _text: Id) -> Id {
    let class = runtime::class_named("AXBrailleTranslationResult");
    counted::autorelease(runtime::alloc_instance(class))
}

// ----- Pins -----

/// The heights set so far: a dictionary from "column,row" to a number.
fn pins(map: Id) -> Id {
    match property_get(map, PINS) {
        Some(kept) if kept != 0 => kept as Id,
        _ => {
            let made = runtime::send(runtime::class_named("NSMutableDictionary"), "dictionary", &[]);
            property_set_object(map, PINS, made);
            made
        }
    }
}

fn name_of(point: Point) -> Id {
    string::hand_out(&format!("{},{}", point.x.floor(), point.y.floor()))
}

/// Only a display that is there has a size.
extern "C" fn dimensions(_: Id, _: Sel) -> Size {
    Size {
        width: 0.0,
        height: 0.0,
    }
}

extern "C" fn set_height(this: Id, _: Sel, height: f32, point: Point) {
    let number = counted::autorelease(collections::number_float(f64::from(height)));
    runtime::send(pins(this), "setObject:forKey:", &[number, name_of(point)]);
}

extern "C" fn height(this: Id, _: Sel, point: Point) -> f32 {
    match runtime::send(pins(this), "objectForKey:", &[name_of(point)]) {
        0 => 0.0,
        number => collections::number_as_f64(number) as f32,
    }
}

/// A picture is shown as large as the display, which has no pins here.
extern "C" fn present_picture(_: Id, _: Sel, _picture: Id) {}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    runtime::send(coder, "encodeObject:forKey:", &[pins(this), string::hand_out(PINS)]);
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let kinds = ["NSMutableDictionary", "NSString", "NSNumber"].map(runtime::class_named);
    let arguments = [extras::set_from(&kinds), string::hand_out(PINS)];
    let kept = runtime::send(coder, "decodeObjectOfClasses:forKey:", &arguments);
    counted::release(arguments[0]);
    property_set_object(this, PINS, kept);
    this
}
