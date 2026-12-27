//! `UIAction`: a block with a title and a picture that a control runs or a menu lists.
//!
//! Used by `super::register`. Uses `super::list`, `shared::{described, object, properties, counted}`,
//! `core_data::collections`, `apple_objects::runtime` and `apple_system::mach`.
//!
//! A control sends an action like any target's: the action object is the target, and the control holds it.
//!
//! Main parts, in order: the table, `register`, `UIAction`, `UIControl`'s and `UIButton`'s methods, menus.

use super::list;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{self, Copied, Weak};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

/// `UIControlEventPrimaryActionTriggered` comes with a finger lifted inside a button.
const PRIMARY: usize = 1 << 13;
const TOUCH_UP_INSIDE: usize = 1 << 6;
const RUN: &str = "_runFrom:";
const SYSTEM_BUTTON: usize = 1;

const ACTION: &[Described] = &[Described {
    name: "UIAction",
    parent: "UIMenuElement",
    properties: &[
        ("attributes", Kind::Whole(0)),
        ("state", Kind::Whole(0)),
        ("discoverabilityTitle", Copied),
        ("selectedImage", Kind::Strong),
        ("sender", Weak),
        ("handler", Copied),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(ACTION);
    let action = runtime::class_named("UIAction");
    class_methods(
        action,
        &[
            ("actionWithHandler:", action_with_handler as usize),
            ("actionWithTitle:image:identifier:handler:", action_with_title as usize),
        ],
    );
    methods(
        action,
        &[
            ("performWithSender:target:", perform as usize),
            (RUN, run_from as usize),
        ],
    );
    methods(
        runtime::class_named("UIControl"),
        &[
            ("addAction:forControlEvents:", add_action as usize),
            ("removeAction:forControlEvents:", remove_action as usize),
            ("removeActionForIdentifier:forControlEvents:", remove_named as usize),
            ("sendAction:", send_action as usize),
            ("actionsForTarget:forControlEvent:", actions_for_target as usize),
            ("enumerateEventHandlers:", enumerate_handlers as usize),
        ],
    );
    let button = runtime::class_named("UIButton");
    class_methods(
        button,
        &[
            ("buttonWithType:primaryAction:", button_with_action as usize),
            ("systemButtonWithPrimaryAction:", system_button as usize),
            ("systemButtonWithImage:target:action:", button_with_image as usize),
        ],
    );
    methods(button, &[("initWithFrame:primaryAction:", init_with_action as usize)]);
    methods(
        runtime::class_named("UIMenu"),
        &[
            ("menuByReplacingChildren:", with_children as usize),
            ("selectedElements", selected as usize),
        ],
    );
}

// ----- UIAction -----

extern "C" fn action_with_handler(class: Class, _: Sel, handler: usize) -> Id {
    action_with_title(class, 0, 0, 0, 0, handler)
}

extern "C" fn action_with_title(class: Class, _: Sel, title: Id, image: Id, name: Id, handler: usize) -> Id {
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let name = match name {
        0 => runtime::send(
            runtime::send(runtime::class_named("NSUUID"), "UUID", &[]),
            "UUIDString",
            &[],
        ),
        name => name,
    };
    for (setter, value) in [("setTitle:", title), ("setImage:", image), ("setIdentifier:", name)] {
        if value != 0 {
            runtime::send(made, setter, &[value]);
        }
    }
    if handler != 0 {
        let copy = mach::block_copy(handler as *mut _) as Id;
        property_set_object(made, "handler", copy);
        mach::block_release(copy as *mut _);
    }
    counted::autorelease(made)
}

extern "C" fn run_from(this: Id, _: Sel, sender: Id) {
    let handler = property_get(this, "handler").unwrap_or(0) as usize;
    if handler == 0 {
        return;
    }
    counted::retain(this);
    property_set(this, "sender", sender as u64);
    let header = handler as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(handler, this);
    property_set(this, "sender", 0);
    counted::release(this);
}

extern "C" fn perform(this: Id, _: Sel, sender: Id, _target: Id) {
    run_from(this, 0, sender);
}

// ----- UIControl -----

fn kept(this: Id) -> Vec<Id> {
    match property_get(this, "actions") {
        Some(list) if list != 0 => collections::array_items(list as Id),
        _ => Vec::new(),
    }
}

fn keep(this: Id, actions: &[Id]) {
    let list = collections::array_from(actions);
    property_set_object(this, "actions", list);
    counted::release(list);
}

fn name_of(action: Id) -> String {
    match runtime::send(action, "identifier", &[]) {
        0 => String::new(),
        name => string::get(name),
    }
}

/// An action of the same name takes the place of the one before.
extern "C" fn add_action(this: Id, _: Sel, action: Id, events: usize) {
    if action == 0 {
        return;
    }
    let name = runtime::send(action, "identifier", &[]);
    remove_named(this, 0, name, events);
    let mut actions = kept(this);
    if !actions.contains(&action) {
        actions.push(action);
        keep(this, &actions);
    }
    runtime::send(
        this,
        "addTarget:action:forControlEvents:",
        &[action, runtime::sel(RUN), events],
    );
}

extern "C" fn remove_action(this: Id, _: Sel, action: Id, events: usize) {
    if action != 0 {
        remove_named(this, 0, runtime::send(action, "identifier", &[]), events);
    }
}

extern "C" fn remove_named(this: Id, _: Sel, name: Id, events: usize) {
    if name == 0 {
        return;
    }
    let name = string::get(name);
    let mut actions = kept(this);
    let gone: Vec<Id> = actions
        .iter()
        .copied()
        .filter(|&action| name_of(action) == name)
        .collect();
    if gone.is_empty() {
        return;
    }
    for &action in &gone {
        runtime::send(
            this,
            "removeTarget:action:forControlEvents:",
            &[action, runtime::sel(RUN), events],
        );
    }
    let targets = runtime::send(this, "allTargets", &[]);
    let still = |action: Id| targets != 0 && runtime::send(targets, "containsObject:", &[action]) & 0xFF != 0;
    actions.retain(|action| !gone.contains(action) || still(*action));
    keep(this, &actions);
}

extern "C" fn send_action(this: Id, _: Sel, action: Id) {
    if action != 0 {
        run_from(action, 0, this);
    }
}

/// The names of the messages a target gets for one event.
extern "C" fn actions_for_target(this: Id, _: Sel, target: Id, events: usize) -> Id {
    let names: Vec<Id> = super::super::control::actions_of(this, target, events)
        .into_iter()
        .map(|action| counted::autorelease(string::make(&runtime::lock().sel_name(action))))
        .collect();
    if names.is_empty() {
        0
    } else {
        list(&names)
    }
}

/// Calls a block with an action, or a target and its message, for each thing the control tells.
extern "C" fn enumerate_handlers(this: Id, _: Sel, block: usize) {
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let call: extern "C" fn(usize, Id, Id, Sel, usize, *mut bool) = unsafe { std::mem::transmute((*header).invoke) };
    let run = runtime::sel(RUN);
    let mut stop = false;
    for (target, message, events) in super::super::control::targets_of(this) {
        match message == run {
            true => call(block, target, 0, 0, events, &mut stop),
            false => call(block, 0, target, message, events, &mut stop),
        }
        if stop {
            return;
        }
    }
}

// ----- UIButton -----

pub(super) fn take_primary(button: Id, action: Id) -> Id {
    if action != 0 {
        let title = runtime::send(action, "title", &[]);
        if title != 0 {
            runtime::send(button, "setTitle:forState:", &[title, 0]);
        }
        let image = runtime::send(action, "image", &[]);
        if image != 0 {
            runtime::send(button, "setImage:forState:", &[image, 0]);
        }
        add_action(button, 0, action, TOUCH_UP_INSIDE | PRIMARY);
    }
    button
}

extern "C" fn button_with_action(class: Class, _: Sel, kind: isize, action: Id) -> Id {
    take_primary(runtime::send(class, "buttonWithType:", &[kind as usize]), action)
}

extern "C" fn system_button(class: Class, _: Sel, action: Id) -> Id {
    take_primary(runtime::send(class, "buttonWithType:", &[SYSTEM_BUTTON]), action)
}

extern "C" fn button_with_image(class: Class, _: Sel, image: Id, target: Id, action: Sel) -> Id {
    let button = runtime::send(class, "buttonWithType:", &[SYSTEM_BUTTON]);
    runtime::send(button, "setImage:forState:", &[image, 0]);
    runtime::send(
        button,
        "addTarget:action:forControlEvents:",
        &[target, action, TOUCH_UP_INSIDE],
    );
    button
}

extern "C" fn init_with_action(this: Id, _: Sel, frame: crate::apple::graphics::geometry::Rect, action: Id) -> Id {
    let made = super::super::helpers::call_rect(this, "initWithFrame:", frame);
    take_primary(made, action)
}

// ----- UIMenu -----

extern "C" fn with_children(this: Id, _: Sel, children: Id) -> Id {
    let copy = runtime::send(this, "copy", &[]);
    runtime::send(copy, "setChildren:", &[children]);
    counted::autorelease(copy)
}

/// The actions of a menu that are on (`UIMenuElementStateOn`).
extern "C" fn selected(this: Id, _: Sel) -> Id {
    let children = runtime::send(this, "children", &[]);
    if children == 0 {
        return list(&[]);
    }
    let on: Vec<Id> = collections::array_items(children)
        .into_iter()
        .filter(|&child| runtime::responds(child, "state") && runtime::send(child, "state", &[]) as isize == 1)
        .collect();
    list(&on)
}
