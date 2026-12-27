//! The entries of menus a navigation bar makes itself: an item that had no room, renaming, and sharing.
//!
//! Used by `super::title`. Uses `super::renaming`, `controls::helpers`, `shared` and `apple_objects::runtime`.
//!
//! Each is a `UIAction` of a class of ours that does its work when chosen, in place of running a block.
//!
//! Main parts, in order: `register`, making the entries, a menu of them, and running one.

use super::renaming;
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::helpers::{get_flag, get_id, new_object};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "_UIBarCommand";
const INSTANCE_SIZE: usize = 8;
const KIND: &str = "commandKind";
/// What the command works on: an item, or a navigation item.
const SUBJECT: &str = "commandSubject";
const ITEM: u64 = 0;
pub(super) const RENAME: u64 = 1;
pub(super) const SHARE: u64 = 2;
/// `UIMenuElementAttributesDisabled`.
const DISABLED: u64 = 1;

pub(super) fn register() {
    let action = define_class(CLASS, "UIAction", INSTANCE_SIZE);
    methods(action, &[("performWithSender:target:", perform as usize)]);
}

/// An autoreleased command.
pub(super) fn command(kind: u64, subject: Id, title: Id, image: Id) -> Id {
    let made = new_object(CLASS);
    property_set(made, KIND, kind);
    property_set(made, SUBJECT, subject as u64);
    property_set_object(made, "title", title);
    property_set_object(made, "image", image);
    counted::autorelease(made)
}

/// The entry that stands for a bar item in a menu.
fn entry_for(item: Id) -> Id {
    let ready = get_id(item, "menuRepresentation");
    if ready != 0 {
        return ready;
    }
    let menu = get_id(item, "menu");
    if menu != 0 {
        return menu;
    }
    let mut title = get_id(item, "title");
    if title == 0 {
        let primary = get_id(item, "primaryAction");
        title = if primary != 0 {
            runtime::send(primary, "title", &[])
        } else {
            string::hand_out("Item")
        };
    }
    let entry = command(ITEM, item, title, get_id(item, "image"));
    if !get_flag(item, "enabled", true) {
        property_set(entry, "attributes", DISABLED);
    }
    entry
}

/// An autoreleased menu of these elements.
pub(super) fn menu(title: Id, elements: &[Id]) -> Id {
    let list = collections::array_from(elements);
    let made = runtime::send(
        runtime::class_named("UIMenu"),
        "menuWithTitle:children:",
        &[title, list],
    );
    counted::release(list);
    made
}

/// The menu that holds items a bar has no room for, and the ones a program always puts there.
pub(super) fn overflow(items: &[Id], further: Id) -> Id {
    let mut elements: Vec<Id> = items.iter().map(|&item| entry_for(item)).collect();
    if further != 0 {
        elements.push(further);
    }
    menu(string::hand_out(""), &elements)
}

extern "C" fn perform(this: Id, _: Sel, sender: Id, _target: Id) {
    let subject = get_id(this, SUBJECT);
    match property_get(this, KIND).unwrap_or(ITEM) {
        RENAME => renaming::begin(subject),
        SHARE => super::document_properties::share(subject),
        _ => run_item(subject, sender),
    }
}

fn run_item(item: Id, sender: Id) {
    let primary = get_id(item, "primaryAction");
    if primary != 0 {
        runtime::send(primary, "performWithSender:target:", &[sender, 0]);
        return;
    }
    let action = property_get(item, "action").unwrap_or(0) as usize;
    if action != 0 {
        let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
        let target = get_id(item, "target");
        runtime::send(application, "sendAction:to:from:forEvent:", &[action, target, item, 0]);
    }
}
