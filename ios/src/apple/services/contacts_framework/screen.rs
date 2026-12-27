//! `CNContactViewController`: a screen that shows one contact's name, numbers and addresses.
//!
//! Used by `super::register`. Uses `crate::apple::shared`, `screens::controls`, `formatting` for the
//! name and address lines, and `values` for label words.
//!
//! Main parts, in order: the class's table, `register`, what the screen shows and its initializers.

use super::formatting::{address_lines, full_name};
use super::values::readable_label;
use super::{autoreleased_text, list_of, text_of};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::color_of;
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UIViewAutoresizing` flexible width and height.
const FILL: usize = 2 | 16;
const PAGE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
const INK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

const SCREENS: &[Described] = &[Described {
    name: "CNContactViewController",
    parent: "UIViewController",
    properties: &[
        ("contact", Kind::Strong),
        ("contactStore", Kind::Strong),
        ("parentGroup", Kind::Strong),
        ("parentContainer", Kind::Strong),
        ("displayedPropertyKeys", Kind::Copied),
        ("delegate", Kind::Weak),
        ("allowsEditing", Kind::Flag(true)),
        ("allowsActions", Kind::Flag(true)),
        ("shouldShowLinkedContacts", Kind::Flag(false)),
        ("message", Kind::Copied),
        ("alternateName", Kind::Copied),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(SCREENS);
    let class = runtime::class_named("CNContactViewController");
    methods(
        class,
        &[
            ("viewDidLoad", loaded as usize),
            ("highlightPropertyWithKey:identifier:", highlight as usize),
        ],
    );
    class_methods(
        class,
        &[
            ("viewControllerForContact:", for_contact as usize),
            ("viewControllerForUnknownContact:", for_contact as usize),
            ("viewControllerForNewContact:", for_contact as usize),
            ("descriptorForRequiredKeys", keys as usize),
        ],
    );
}

extern "C" fn for_contact(this: Class, _: Sel, contact: Id) -> Id {
    let made = runtime::alloc_instance(this);
    let made = runtime::send(made, "init", &[]);
    property_set_object(made, "contact", contact);
    counted::autorelease(made)
}

extern "C" fn keys(_this: Class, _: Sel) -> Id {
    autoreleased_text("CNContactViewControllerKeys")
}

// Every row is shown already, so there is nothing to scroll to or mark.
extern "C" fn highlight(_this: Id, _: Sel, _key: Id, _identifier: Id) {}

/// The lines of the screen: the name, then each value under its label.
fn lines(screen: Id) -> Vec<String> {
    let contact = property_get(screen, "contact").unwrap_or(0) as Id;
    let mut lines = Vec::new();
    let alternate = property_get(screen, "alternateName").unwrap_or(0) as Id;
    let name = full_name(contact, 0).or_else(|| (alternate != 0).then(|| string::get(alternate)));
    lines.extend(name);
    let message = property_get(screen, "message").unwrap_or(0) as Id;
    if message != 0 {
        lines.push(string::get(message));
    }
    if contact == 0 {
        return lines;
    }
    for list in ["phoneNumbers", "emailAddresses", "urlAddresses", "postalAddresses"] {
        for entry in list_of(contact, list) {
            let value = runtime::send(entry, "value", &[]);
            let shown = match list {
                "phoneNumbers" => text_of(value, "stringValue"),
                "postalAddresses" => address_lines(value),
                _ if value == 0 => String::new(),
                _ => string::get(value),
            };
            lines.push(format!("\n{}\n{shown}", readable_label(&text_of(entry, "label"))));
        }
    }
    lines
}

extern "C" fn loaded(this: Id, _: Sel) {
    let view = runtime::send(this, "view", &[]);
    runtime::send(view, "setBackgroundColor:", &[color_of(PAGE)]);
    let text = runtime::alloc_instance(runtime::class_named("UITextView"));
    let text = runtime::send(text, "init", &[]);
    runtime::send(text, "setEditable:", &[0]);
    let shown = string::make(&lines(this).join("\n"));
    runtime::send(text, "setText:", &[shown]);
    counted::release(shown);
    runtime::send(text, "setTextColor:", &[color_of(INK)]);
    runtime::send(text, "setBackgroundColor:", &[color_of(PAGE)]);
    let bounds = crate::apple::shared::asking::ask::<Rect>(view, "bounds");
    crate::apple::graphics::layers::send_struct(text, "setFrame:", bounds);
    runtime::send(text, "setAutoresizingMask:", &[FILL]);
    runtime::send(view, "addSubview:", &[text]);
    counted::release(text);
}
