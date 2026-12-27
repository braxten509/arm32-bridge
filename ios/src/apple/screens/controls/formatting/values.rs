//! What a formatting panel is made of and tells: configuration, components, styles, changes and descriptors.
//!
//! Used by `super::{panel, applying, coordinator}`. Uses `core_data::{collections, string}`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, `register`, making groups and configurations, and descriptors.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The components a panel shows unless a program chooses, row by row, by what their keys have in the middle.
pub(super) const USUAL_GROUPS: [&[&str]; 6] = [
    &["FormattingStyles"],
    &["FontAttributes", "FontPicker", "FontSize"],
    &["TextAlignment", "TextIndentation"],
    &["ListStyles", "LineHeight"],
    &["TextColor"],
    &["Highlight"],
];
const PREFIX: &str = "UITextFormattingViewController";

const CLASSES: &[Described] = &[
    Described {
        name: "UITextFormattingViewControllerConfiguration",
        properties: &[
            ("groups", Copied),
            ("fontPickerConfiguration", Strong),
            ("formattingStyles", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UITextFormattingViewControllerComponent",
        properties: &[("componentKey", Copied), ("preferredSize", Whole(1))],
        ..BARE
    },
    Described {
        name: "UITextFormattingViewControllerComponentGroup",
        properties: &[("components", Copied)],
        ..BARE
    },
    Described {
        name: "UITextFormattingViewControllerFormattingStyle",
        properties: &[("styleKey", Copied), ("title", Copied), ("attributes", Copied)],
        ..BARE
    },
    Described {
        name: "UITextFormattingViewControllerChangeValue",
        properties: &[
            ("changeType", Copied),
            ("font", Strong),
            ("color", Strong),
            ("textAlignment", Copied),
            ("textList", Copied),
            ("highlight", Copied),
            ("formattingStyleKey", Copied),
            ("numberValue", Strong),
        ],
        ..BARE
    },
    Described {
        name: "UITextFormattingViewControllerFormattingDescriptor",
        properties: &[
            ("formattingStyleKey", Copied),
            ("textAlignments", Copied),
            ("textLists", Copied),
            ("fonts", Copied),
            ("textColors", Copied),
            ("highlights", Copied),
            ("underlinePresent", Flag(false)),
            ("strikethroughPresent", Flag(false)),
            ("lineHeight", Strong),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    let named = |name: &str| runtime::class_named(&format!("{PREFIX}{name}"));
    methods(
        named("Configuration"),
        &[
            ("init", init_configuration as usize),
            ("initWithGroups:", init_with_groups as usize),
        ],
    );
    methods(
        named("Component"),
        &[("initWithComponentKey:preferredSize:", init_component as usize)],
    );
    class_methods(
        named("Component"),
        &[("componentWithKey:preferredSize:", component_with as usize)],
    );
    methods(named("ComponentGroup"), &[("initWithComponents:", init_group as usize)]);
    class_methods(
        named("ComponentGroup"),
        &[("groupWithComponents:", group_with as usize)],
    );
    methods(
        named("FormattingStyle"),
        &[("initWithStyleKey:title:attributes:", init_style as usize)],
    );
    methods(
        named("FormattingDescriptor"),
        &[
            ("initWithAttributes:", init_with_attributes as usize),
            ("initWithString:range:", init_with_string as usize),
        ],
    );
}

/// An owned object of one of the panel's classes.
pub(super) fn new(name: &str) -> Id {
    let class = runtime::class_named(&format!("{PREFIX}{name}"));
    runtime::send(runtime::send(class, "alloc", &[]), "init", &[])
}

/// Keeps `text` as the property `name` of `object`.
pub(super) fn set_text(object: Id, name: &'static str, text: &str) {
    let text = string::make(text);
    property_set_object(object, name, text);
    counted::release(text);
}

fn copy_into(object: Id, name: &'static str, value: Id) {
    let copy = match value {
        0 => 0,
        value => runtime::send(value, "copy", &[]),
    };
    property_set_object(object, name, copy);
    counted::release(copy);
}

fn usual_groups() -> Id {
    let groups: Vec<Id> = USUAL_GROUPS
        .iter()
        .map(|row| {
            let components: Vec<Id> = row
                .iter()
                .map(|name| {
                    let component = new("Component");
                    set_text(component, "componentKey", &format!("{PREFIX}{name}Component"));
                    counted::autorelease(component)
                })
                .collect();
            let group = new("ComponentGroup");
            let list = collections::array_from(&components);
            property_set_object(group, "components", list);
            counted::release(list);
            counted::autorelease(group)
        })
        .collect();
    collections::array_autoreleased(&groups)
}

extern "C" fn init_configuration(this: Id, _: Sel) -> Id {
    property_set_object(this, "groups", usual_groups());
    this
}

extern "C" fn init_with_groups(this: Id, _: Sel, groups: Id) -> Id {
    copy_into(this, "groups", groups);
    this
}

extern "C" fn init_component(this: Id, _: Sel, key: Id, size: isize) -> Id {
    copy_into(this, "componentKey", key);
    property_set(this, "preferredSize", size as u64);
    this
}

extern "C" fn component_with(class: Class, _: Sel, key: Id, size: isize) -> Id {
    let made = runtime::alloc_instance(class);
    counted::autorelease(init_component(made, 0, key, size))
}

extern "C" fn init_group(this: Id, _: Sel, components: Id) -> Id {
    copy_into(this, "components", components);
    this
}

extern "C" fn group_with(class: Class, _: Sel, components: Id) -> Id {
    let made = runtime::alloc_instance(class);
    counted::autorelease(init_group(made, 0, components))
}

extern "C" fn init_style(this: Id, _: Sel, key: Id, title: Id, attributes: Id) -> Id {
    copy_into(this, "styleKey", key);
    copy_into(this, "title", title);
    copy_into(this, "attributes", attributes);
    this
}

// ----- Descriptors -----

/// Puts into a descriptor what runs of attributes have, together.
pub(super) fn describe_runs(descriptor: Id, runs: &[Id]) {
    let value = |run: Id, key: &str| collections::dictionary_named(run, key);
    let gather = |key: &str| {
        let mut all: Vec<Id> = Vec::new();
        for found in runs.iter().map(|&run| value(run, key)).filter(|&found| found != 0) {
            let same = |&known: &Id| runtime::send(known, "isEqual:", &[found]) & 0xFF != 0;
            if !all.iter().any(same) {
                all.push(found);
            }
        }
        all
    };
    for (name, key) in [
        ("fonts", "NSFont"),
        ("textColors", "NSColor"),
        ("highlights", "NSBackgroundColor"),
    ] {
        property_set_object(descriptor, name, collections::array_autoreleased(&gather(key)));
    }
    let on = |key: &str| {
        runs.iter().any(|&run| {
            let found = value(run, key);
            found != 0 && runtime::send(found, "integerValue", &[]) != 0
        })
    };
    property_set(descriptor, "underlinePresent", u64::from(on("NSUnderline")));
    property_set(descriptor, "strikethroughPresent", u64::from(on("NSStrikethrough")));
    let paragraphs = gather("NSParagraphStyle");
    let alignments: Vec<Id> = paragraphs
        .iter()
        .map(|&paragraph| {
            let number = runtime::send(paragraph, "alignment", &[]);
            let name = ["Left", "Center", "Right", "Justified", "Natural"]
                .get(number)
                .copied()
                .unwrap_or("Natural");
            string::hand_out(&format!("{PREFIX}TextAlignment{name}"))
        })
        .collect();
    property_set_object(
        descriptor,
        "textAlignments",
        collections::array_autoreleased(&alignments),
    );
    let lists: Vec<Id> = paragraphs
        .iter()
        .map(|&paragraph| runtime::send(paragraph, "textLists", &[]))
        .filter(|&lists| lists != 0)
        .flat_map(collections::array_items)
        .collect();
    property_set_object(descriptor, "textLists", collections::array_autoreleased(&lists));
}

extern "C" fn init_with_attributes(this: Id, _: Sel, attributes: Id) -> Id {
    describe_runs(this, &[attributes]);
    this
}

extern "C" fn init_with_string(this: Id, _: Sel, text: Id, location: usize, length: usize) -> Id {
    let count = runtime::send(text, "length", &[]);
    let end = location.saturating_add(length).min(count);
    let mut runs = Vec::new();
    let mut at = location.min(count);
    while at < end || (runs.is_empty() && at < count) {
        let mut run = [0usize; 2];
        let place = run.as_mut_ptr() as usize;
        runs.push(runtime::send(text, "attributesAtIndex:effectiveRange:", &[at, place]));
        at = (run[0] + run[1]).max(at + 1);
    }
    describe_runs(this, &runs);
    this
}

/// What the property `name` of a value holds.
pub(super) fn get(object: Id, name: &'static str) -> Id {
    property_get(object, name).unwrap_or(0) as Id
}
