//! `UITextItem`: a link, a picture or a tagged stretch of a text view that a tap or a long press acts on.
//!
//! Used by `super::view_touches`. Uses `super::view_places`, `super::super::menus` for the menu over an item,
//! `core_data`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, `register`, what a delegate may be asked, a tap, and a long press.

use std::ops::Range as Units;

use super::view_places::Shown;
use crate::apple::core_data::string::{self, Range};
use crate::apple::screens::controls::menus;
use crate::apple::shared::answer_blocks::repeating_block;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach;

/// `UITextItemContentType`
pub(super) const LINK: usize = 1;
pub(super) const ATTACHMENT: usize = 2;
pub(super) const TAG: usize = 3;

const MENU_SECONDS: f64 = 0.25;

const CLASSES: &[Described] = &[
    Described {
        name: "UITextItem",
        properties: &[
            ("contentType", Whole(0)),
            ("link", Strong),
            ("textAttachment", Strong),
            ("tagIdentifier", Strong),
        ],
        ..BARE
    },
    Described {
        name: "UITextItemMenuPreview",
        properties: &[("view", Strong)],
        ..BARE
    },
    Described {
        name: "UITextItemMenuConfiguration",
        properties: &[("preview", Strong), ("menu", Strong)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    methods(runtime::class_named("UITextItem"), &[("range", item_range as usize)]);
    let preview = runtime::class_named("UITextItemMenuPreview");
    class_methods(preview, &[("defaultPreview", default_preview as usize)]);
    methods(preview, &[("initWithView:", preview_with as usize)]);
    class_methods(
        runtime::class_named("UITextItemMenuConfiguration"),
        &[
            ("configurationWithMenu:", with_menu as usize),
            ("configurationWithPreview:menu:", with_preview as usize),
        ],
    );
}

extern "C" fn item_range(this: Id, _: Sel) -> Range {
    let number = |key: &'static str| property_get(this, key).unwrap_or(0) as usize;
    Range {
        location: number("location"),
        length: number("length"),
    }
}

fn made(class: &str) -> Id {
    counted::autorelease(runtime::alloc_instance(runtime::class_named(class)))
}

extern "C" fn default_preview(_: Class, _: Sel) -> Id {
    made("UITextItemMenuPreview")
}

extern "C" fn preview_with(this: Id, _: Sel, view: Id) -> Id {
    property_set_object(this, "view", view);
    this
}

extern "C" fn with_preview(_: Class, _: Sel, preview: Id, menu: Id) -> Id {
    let configuration = made("UITextItemMenuConfiguration");
    property_set_object(configuration, "preview", preview);
    property_set_object(configuration, "menu", menu);
    configuration
}

extern "C" fn with_menu(class: Class, selector: Sel, menu: Id) -> Id {
    with_preview(class, selector, default_preview(class, selector), menu)
}

/// What a touch found: its kind, the object it stands for, and where in the text it is.
pub(super) struct Found {
    pub(super) kind: usize,
    pub(super) value: Id,
    pub(super) units: Units<usize>,
}

fn item_of(found: &Found) -> Id {
    let item = made("UITextItem");
    property_set(item, "contentType", found.kind as u64);
    property_set(item, "location", found.units.start as u64);
    property_set(item, "length", found.units.len() as u64);
    let key = match found.kind {
        LINK => "link",
        ATTACHMENT => "textAttachment",
        _ => "tagIdentifier",
    };
    property_set_object(item, key, found.value);
    item
}

fn delegate_with(view: Id, name: &str) -> Option<Id> {
    let delegate = runtime::send(view, "delegate", &[]);
    (delegate != 0 && runtime::responds(delegate, name)).then_some(delegate)
}

/// An object a block holds on to for as long as the block lives.
struct Held(Id);

impl Held {
    fn new(object: Id) -> Held {
        Held(counted::retain(object))
    }

    fn object(&self) -> Id {
        self.0
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        counted::release(self.0);
    }
}

/// An action that opens a link, as a tap on it does unless the delegate says otherwise.
fn open_action(link: Id) -> Id {
    let link = Held::new(link);
    let block = repeating_block(Box::new(move || {
        let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
        runtime::send(
            application,
            "openURL:options:completionHandler:",
            &[link.object(), 0, 0],
        );
    }));
    action("Open Link", block)
}

fn action(title: &str, handler: usize) -> Id {
    let made = runtime::send(
        runtime::class_named("UIAction"),
        "actionWithTitle:image:identifier:handler:",
        &[string::hand_out(title), 0, 0, handler],
    );
    mach::block_release(handler as *mut _);
    made
}

/// What a tap on an item does; false if the delegate knows nothing of items, so that the older rules hold.
pub(super) fn tapped(view: Id, found: &Found) -> bool {
    let name = "textView:primaryActionForTextItem:defaultAction:";
    let Some(delegate) = delegate_with(view, name) else {
        return false;
    };
    let usual = match found.kind {
        LINK => open_action(found.value),
        _ => 0,
    };
    let chosen = runtime::send(delegate, name, &[view, item_of(found), usual]);
    if chosen != 0 {
        runtime::send(chosen, "performWithSender:target:", &[view, 0]);
    }
    true
}

/// The menu a long press on an item brings up unless the delegate makes another.
fn usual_menu(found: &Found) -> Id {
    let mut actions = Vec::new();
    if found.kind == LINK {
        actions.push(open_action(found.value));
        let link = Held::new(found.value);
        let block = repeating_block(Box::new(move || {
            let board = runtime::send(runtime::class_named("UIPasteboard"), "generalPasteboard", &[]);
            runtime::send(board, "setURL:", &[link.object()]);
        }));
        actions.push(action("Copy Link", block));
    }
    let title = match found.kind {
        LINK => runtime::send(found.value, "absoluteString", &[]),
        _ => string::hand_out(""),
    };
    let list = crate::apple::core_data::collections::array_autoreleased(&actions);
    runtime::send(
        runtime::class_named("UIMenu"),
        "menuWithTitle:children:",
        &[title, list],
    )
}

/// What a long press on an item shows; false if there is no menu for it.
pub(super) fn held(view: Id, shown: &Shown, found: &Found) -> bool {
    let name = "textView:menuConfigurationForTextItem:defaultMenu:";
    let usual = usual_menu(found);
    let item = item_of(found);
    let configuration = match delegate_with(view, name) {
        Some(delegate) => runtime::send(delegate, name, &[view, item, usual]),
        None if found.kind == LINK => {
            let class = runtime::class_named("UITextItemMenuConfiguration");
            runtime::send(class, "configurationWithMenu:", &[usual])
        }
        None => return false,
    };
    if configuration == 0 {
        return true;
    }
    let menu = runtime::send(configuration, "menu", &[]);
    let preview = runtime::send(configuration, "preview", &[]);
    let lifted = match preview {
        0 => 0,
        preview => runtime::send(preview, "view", &[]),
    };
    let Some(anchor) = shown.selection(found.units.clone()).first().copied() else {
        return false;
    };
    let delegate = runtime::send(view, "delegate", &[]);
    let name = "textView:textItemMenuWillDisplayForTextItem:animator:";
    menus::tell_with_animator(delegate, name, view, item, MENU_SECONDS);
    let (menu_item, watched) = (Held::new(item), Held::new(view));
    let closing = Box::new(move || {
        let delegate = runtime::send(watched.object(), "delegate", &[]);
        let name = "textView:textItemMenuWillEndForTextItem:animator:";
        menus::tell_with_animator(delegate, name, watched.object(), menu_item.object(), MENU_SECONDS);
    });
    menus::pop_up(view, anchor, menu, lifted, closing);
    true
}
