//! What any object says of itself to assistive tools, beyond its label, hint and value.
//!
//! Used by `super::register`. Uses `core_data::{collections, string}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the kept values, `register`, attributed variants, and contained elements.

use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::get_id;
use crate::apple::shared::described::Kind::{Copied, Flag, Whole};
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `NSNotFound`.
const NOT_FOUND: isize = isize::MAX;

const KEPT: &[Described] = &[Described {
    name: "NSObject",
    properties: &[
        ("accessibilityElements", Copied),
        ("accessibilityContainerType", Whole(0)),
        ("accessibilityCustomActions", Copied),
        ("accessibilityCustomRotors", Copied),
        ("accessibilityDragSourceDescriptors", Copied),
        ("accessibilityDropPointDescriptors", Copied),
        ("accessibilityPath", Copied),
        ("accessibilityNavigationStyle", Whole(0)),
        ("accessibilityRespondsToUserInteraction", Flag(true)),
        ("accessibilityTextualContext", Copied),
        ("accessibilityHeaderElements", Copied),
        ("accessibilityDirectTouchOptions", Whole(0)),
        ("accessibilityExpandedStatus", Whole(0)),
    ],
    ..BARE
}];

/// A label, hint or value and its attributed form: the plain name, the attributed name.
const PAIRS: [(&str, &str); 3] = [
    ("accessibilityLabel", "accessibilityAttributedLabel"),
    ("accessibilityHint", "accessibilityAttributedHint"),
    ("accessibilityValue", "accessibilityAttributedValue"),
];

pub(super) fn register() {
    extend(KEPT);
    methods(
        runtime::class_named("NSObject"),
        &[
            ("setAccessibilityLabel:", set_plain::<0> as usize),
            ("setAccessibilityHint:", set_plain::<1> as usize),
            ("setAccessibilityValue:", set_plain::<2> as usize),
            ("accessibilityAttributedLabel", attributed::<0> as usize),
            ("setAccessibilityAttributedLabel:", set_attributed::<0> as usize),
            ("accessibilityAttributedHint", attributed::<1> as usize),
            ("setAccessibilityAttributedHint:", set_attributed::<1> as usize),
            ("accessibilityAttributedValue", attributed::<2> as usize),
            ("setAccessibilityAttributedValue:", set_attributed::<2> as usize),
            ("accessibilityUserInputLabels", input_labels as usize),
            ("setAccessibilityUserInputLabels:", set_input_labels as usize),
            (
                "accessibilityAttributedUserInputLabels",
                attributed_input_labels as usize,
            ),
            (
                "setAccessibilityAttributedUserInputLabels:",
                set_attributed_input_labels as usize,
            ),
            ("accessibilityElementCount", element_count as usize),
            ("accessibilityElementAtIndex:", element_at as usize),
            ("indexOfAccessibilityElement:", element_index as usize),
            ("accessibilityActivate", not_handled as usize),
        ],
    );
}

fn copy_into(object: Id, key: &'static str, value: Id) {
    let copy = runtime::send(value, "copy", &[]);
    property_set_object(object, key, copy);
    runtime::send(copy, "release", &[]);
}

fn attributed_from(text: Id) -> Id {
    let made = runtime::send(runtime::class_named("NSAttributedString"), "alloc", &[]);
    let made = runtime::send(made, "initWithString:", &[text]);
    runtime::send(made, "autorelease", &[])
}

// ----- Attributed variants -----

extern "C" fn set_plain<const WHICH: usize>(this: Id, _: Sel, value: Id) {
    let (plain, rich) = PAIRS[WHICH];
    copy_into(this, plain, value);
    property_set_object(this, rich, 0);
}

extern "C" fn set_attributed<const WHICH: usize>(this: Id, _: Sel, value: Id) {
    let (plain, rich) = PAIRS[WHICH];
    copy_into(this, plain, runtime::send(value, "string", &[]));
    copy_into(this, rich, value);
}

/// What was set with attributes, else the plain text the object answers with, without any.
extern "C" fn attributed<const WHICH: usize>(this: Id, _: Sel) -> Id {
    let (plain, rich) = PAIRS[WHICH];
    match get_id(this, rich) {
        0 => match runtime::send(this, plain, &[]) {
            0 => 0,
            text => attributed_from(text),
        },
        kept => kept,
    }
}

extern "C" fn input_labels(this: Id, _: Sel) -> Id {
    get_id(this, "accessibilityUserInputLabels")
}

extern "C" fn set_input_labels(this: Id, _: Sel, labels: Id) {
    copy_into(this, "accessibilityUserInputLabels", labels);
    property_set_object(this, "accessibilityAttributedUserInputLabels", 0);
}

extern "C" fn attributed_input_labels(this: Id, selector: Sel) -> Id {
    let kept = get_id(this, "accessibilityAttributedUserInputLabels");
    let plain = input_labels(this, selector);
    if kept != 0 || plain == 0 {
        return kept;
    }
    let rich: Vec<Id> = collections::array_items(plain)
        .into_iter()
        .map(attributed_from)
        .collect();
    runtime::send(collections::array_from(&rich), "autorelease", &[])
}

extern "C" fn set_attributed_input_labels(this: Id, selector: Sel, labels: Id) {
    let plain: Vec<Id> = if labels == 0 {
        Vec::new()
    } else {
        collections::array_items(labels)
            .into_iter()
            .map(|label| runtime::send(label, "string", &[]))
            .filter(|&text| text != 0 && !string::get(text).is_empty())
            .collect()
    };
    let list = collections::array_from(&plain);
    set_input_labels(this, selector, list);
    runtime::send(list, "release", &[]);
    copy_into(this, "accessibilityAttributedUserInputLabels", labels);
}

// ----- Contained elements -----

fn elements(this: Id) -> Vec<Id> {
    match runtime::send(this, "accessibilityElements", &[]) {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

extern "C" fn element_count(this: Id, _: Sel) -> isize {
    elements(this).len() as isize
}

extern "C" fn element_at(this: Id, _: Sel, index: isize) -> Id {
    elements(this).get(index as usize).copied().unwrap_or(0)
}

extern "C" fn element_index(this: Id, _: Sel, element: Id) -> isize {
    let found = elements(this).iter().position(|&known| known == element);
    found.map_or(NOT_FOUND, |place| place as isize)
}

/// The program's own elements take over where a double tap should do something.
extern "C" fn not_handled(_this: Id, _: Sel) -> bool {
    false
}
