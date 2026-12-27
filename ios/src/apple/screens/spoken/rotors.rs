//! `UIAccessibilityCustomRotor`, its search classes, and drag and drop location descriptors.
//!
//! Used by `super::register`. Uses `graphics::geometry`, `core_data::string`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, `register`, the rotor's makers, and the descriptor's.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::asking::ask;
use crate::apple::shared::described::Answer::Fill;
use crate::apple::shared::described::Kind::{Copied, Pair, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// The names VoiceOver gives its own rotors, by `UIAccessibilityCustomSystemRotorType`.
const SYSTEM_ROTORS: [&str; 19] = [
    "",
    "Links",
    "Visited Links",
    "Headings",
    "Heading Level 1",
    "Heading Level 2",
    "Heading Level 3",
    "Heading Level 4",
    "Heading Level 5",
    "Heading Level 6",
    "Bold Text",
    "Italic Text",
    "Underlined Text",
    "Misspelled Words",
    "Images",
    "Text Fields",
    "Tables",
    "Lists",
    "Landmarks",
];

const CLASSES: &[Described] = &[
    Described {
        name: "UIAccessibilityCustomRotor",
        properties: &[
            ("name", Copied),
            ("attributedName", Copied),
            ("itemSearchBlock", Copied),
            ("systemRotorType", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "UIAccessibilityCustomRotorItemResult",
        properties: &[("targetElement", Weak), ("targetRange", Strong)],
        of_object: &[(
            "initWithTargetElement:targetRange:",
            Fill(&["targetElement", "targetRange"]),
        )],
        ..BARE
    },
    Described {
        name: "UIAccessibilityCustomRotorSearchPredicate",
        properties: &[("currentItem", Strong), ("searchDirection", Whole(0))],
        ..BARE
    },
    Described {
        name: "UIAccessibilityLocationDescriptor",
        properties: &[
            ("view", Weak),
            ("point", Pair("pointY")),
            ("name", Copied),
            ("attributedName", Copied),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named("UIAccessibilityCustomRotor"),
        &[
            ("initWithName:itemSearchBlock:", named_rotor as usize),
            ("initWithAttributedName:itemSearchBlock:", attributed_rotor as usize),
            ("initWithSystemType:itemSearchBlock:", system_rotor as usize),
        ],
    );
    methods(
        runtime::class_named("UIAccessibilityLocationDescriptor"),
        &[
            ("initWithName:view:", descriptor_of_view as usize),
            ("initWithName:point:inView:", descriptor_at as usize),
            ("initWithAttributedName:point:inView:", attributed_descriptor as usize),
        ],
    );
}

/// Keeps a name both plain and attributed, from whichever of the two it came as.
fn keep_name(this: Id, plain: Id, rich: Id) {
    let (plain, rich) = match rich {
        0 => {
            let made = runtime::send(runtime::class_named("NSAttributedString"), "alloc", &[]);
            let made = runtime::send(made, "initWithString:", &[plain]);
            (plain, runtime::send(made, "autorelease", &[]))
        }
        rich => (runtime::send(rich, "string", &[]), rich),
    };
    runtime::send(this, "setName:", &[plain]);
    runtime::send(this, "setAttributedName:", &[rich]);
}

// ----- The rotor -----

fn keep_search(this: Id, block: usize) {
    if block != 0 {
        let copy = runtime::send(block, "copy", &[]);
        property_set_object(this, "itemSearchBlock", copy);
        runtime::send(copy, "release", &[]);
    }
}

extern "C" fn named_rotor(this: Id, _: Sel, name: Id, block: usize) -> Id {
    keep_name(this, name, 0);
    keep_search(this, block);
    this
}

extern "C" fn attributed_rotor(this: Id, _: Sel, name: Id, block: usize) -> Id {
    keep_name(this, 0, name);
    keep_search(this, block);
    this
}

extern "C" fn system_rotor(this: Id, _: Sel, kind: isize, block: usize) -> Id {
    let name = SYSTEM_ROTORS.get(kind as usize).copied().unwrap_or("");
    keep_name(this, string::make(name), 0);
    property_set(this, "systemRotorType", kind as u64);
    keep_search(this, block);
    this
}

// ----- Location descriptors -----

fn place(this: Id, point: Point, view: Id) {
    property_set(this, "view", view as u64);
    property_set(this, "point", point.x.to_bits());
    property_set(this, "pointY", point.y.to_bits());
}

extern "C" fn descriptor_of_view(this: Id, _: Sel, name: Id, view: Id) -> Id {
    let bounds = ask::<Rect>(view, "bounds");
    let middle = Point {
        x: bounds.origin.x + bounds.size.width / 2.0,
        y: bounds.origin.y + bounds.size.height / 2.0,
    };
    keep_name(this, name, 0);
    place(this, middle, view);
    this
}

extern "C" fn descriptor_at(this: Id, _: Sel, name: Id, point: Point, view: Id) -> Id {
    keep_name(this, name, 0);
    place(this, point, view);
    this
}

extern "C" fn attributed_descriptor(this: Id, _: Sel, name: Id, point: Point, view: Id) -> Id {
    keep_name(this, 0, name);
    place(this, point, view);
    this
}
