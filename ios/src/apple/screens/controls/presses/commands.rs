//! `UIKeyCommand`: finding the shortcut a key stands for in the responders and the menu bar, and doing it.
//!
//! Used by `super::delivery`. Uses `super::{objects, usage}`, `super::super::menus` for the menu bar's commands,
//! `core_data`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the class, `register`, the responder chain, matching a key, finding and performing, and a
//! view controller's own commands.

use super::delivery::Typed;
use super::modifiers::{ALTERNATE, COMMAND, CONTROL, NUMERIC_PAD, SHIFT};
use super::usage;
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::menus;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::Kind::{Copied, Flag, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIMenuElementAttributes`
const DISABLED: usize = 1;
const HIDDEN: usize = 1 << 2;
/// The modifiers that tell shortcuts apart; Caps Lock does not.
const COUNTED: isize = SHIFT | CONTROL | ALTERNATE | COMMAND;
const MOST_RESPONDERS: usize = 256;
const ADDED: &str = "addedKeyCommands";

const CLASSES: &[Described] = &[Described {
    name: "UIKeyCommand",
    parent: "UICommand",
    properties: &[
        ("input", Copied),
        ("modifierFlags", Whole(0)),
        ("wantsPriorityOverSystemBehavior", Flag(false)),
        ("allowsAutomaticLocalization", Flag(true)),
        ("allowsAutomaticMirroring", Flag(true)),
    ],
    of_class: &[
        (
            "keyCommandWithInput:modifierFlags:action:",
            Make(&["input", "modifierFlags", "action"]),
        ),
        (
            "keyCommandWithInput:modifierFlags:action:discoverabilityTitle:",
            Make(&["input", "modifierFlags", "action", "discoverabilityTitle"]),
        ),
        (
            "commandWithTitle:image:action:input:modifierFlags:propertyList:",
            Make(&["title", "image", "action", "input", "modifierFlags", "propertyList"]),
        ),
        (
            "commandWithTitle:image:action:input:modifierFlags:propertyList:alternates:",
            Make(&[
                "title",
                "image",
                "action",
                "input",
                "modifierFlags",
                "propertyList",
                "alternates",
            ]),
        ),
    ],
    ..BARE
}];

/// A shortcut found for a key.
#[derive(Clone, Copy)]
pub(super) struct Found {
    command: Id,
    action: Sel,
    target: Id,
    /// It comes before what the key would do to a text.
    pub(super) first: bool,
}

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named("UIViewController"),
        &[
            ("addKeyCommand:", add_command as usize),
            ("removeKeyCommand:", remove_command as usize),
            ("keyCommands", added_commands as usize),
        ],
    );
}

/// `first` and the responders after it.
pub(super) fn chain_from(first: Id) -> Vec<Id> {
    let mut chain = Vec::new();
    let mut current = first;
    while current != 0 && chain.len() < MOST_RESPONDERS && !chain.contains(&current) {
        chain.push(current);
        current = runtime::send(current, "nextResponder", &[]);
    }
    chain
}

/// Whether a command's input and modifiers are what was pressed.
fn matches(input: &str, wanted: isize, typed: &Typed) -> bool {
    if wanted & NUMERIC_PAD != 0 && typed.flags & NUMERIC_PAD == 0 {
        return false;
    }
    let (held, wanted) = (typed.flags & COUNTED, wanted & COUNTED);
    if usage::special_input(typed.usage).is_some_and(|special| special == input) {
        return held == wanted;
    }
    let base = usage::unshifted(typed.usage).map(String::from);
    if base.is_some_and(|base| base == input) && held == wanted {
        return true;
    }
    // A sign that needs Shift is asked for by the sign, with or without Shift among the modifiers.
    !input.is_empty() && typed.ignoring == input && held & !SHIFT == wanted & !SHIFT
}

/// The message a command sends for this key, its own or one of its alternates'.
fn action_for(command: Id, typed: &Typed) -> Option<Sel> {
    if !runtime::responds(command, "input") {
        return None;
    }
    let input = runtime::send(command, "input", &[]);
    if input == 0 {
        return None;
    }
    let input = string::get(input);
    let wanted = runtime::send(command, "modifierFlags", &[]) as isize;
    if matches(&input, wanted, typed) {
        return Some(runtime::send(command, "action", &[]) as Sel);
    }
    let alternates = runtime::send(command, "alternates", &[]);
    if alternates == 0 {
        return None;
    }
    collections::array_items(alternates)
        .into_iter()
        .find(|&alternate| {
            let extra = runtime::send(alternate, "modifierFlags", &[]) as isize;
            extra != 0 && matches(&input, wanted | extra, typed)
        })
        .map(|alternate| runtime::send(alternate, "action", &[]) as Sel)
}

/// The commands of the responders, then those of the menu bar.
fn commands_of(chain: &[Id]) -> Vec<Id> {
    let mut commands = Vec::new();
    for &responder in chain {
        let own = runtime::send(responder, "keyCommands", &[]);
        if own != 0 {
            commands.extend(collections::array_items(own));
        }
        // A controller's subclass may answer `keyCommands` itself; what was added counts all the same.
        if let Some(added) = property_get(responder, ADDED).filter(|&added| added != 0) {
            let added = collections::array_items(added as Id);
            let new: Vec<Id> = added.into_iter().filter(|one| !commands.contains(one)).collect();
            commands.extend(new);
        }
    }
    commands.extend(menus::shortcut_commands());
    commands
}

/// Who takes `command`, if it can be done now.
fn target_of(first: Id, command: Id, action: Sel) -> Option<Id> {
    let target = runtime::send(first, "targetForAction:withSender:", &[action, command]);
    if target == 0 {
        return None;
    }
    if runtime::responds(target, "validateCommand:") {
        runtime::send(target, "validateCommand:", &[command]);
    }
    let attributes = runtime::send(command, "attributes", &[]);
    (attributes & (DISABLED | HIDDEN) == 0).then_some(target)
}

/// The shortcut this key is for, if somebody can do it now.
pub(super) fn find(first: Id, typed: &Typed) -> Option<Found> {
    let chain = chain_from(first);
    for command in commands_of(&chain) {
        let Some(action) = action_for(command, typed).filter(|&action| action != 0) else {
            continue;
        };
        if let Some(target) = target_of(first, command, action) {
            let wants = runtime::send(command, "wantsPriorityOverSystemBehavior", &[]) & 0xFF != 0;
            return Some(Found {
                command,
                action,
                target,
                first: wants,
            });
        }
    }
    None
}

pub(super) fn perform(found: &Found, event: Id) {
    counted::retain(found.command);
    let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    runtime::send(
        application,
        "sendAction:to:from:forEvent:",
        &[found.action, found.target, found.command, event],
    );
    counted::release(found.command);
}

// ----- A view controller's own commands -----

fn added_to(controller: Id) -> Vec<Id> {
    match property_get(controller, ADDED) {
        Some(list) if list != 0 => collections::array_items(list as Id),
        _ => Vec::new(),
    }
}

fn keep_commands(controller: Id, commands: &[Id]) {
    let list = collections::array_from(commands);
    property_set_object(controller, ADDED, list);
    counted::release(list);
}

extern "C" fn add_command(this: Id, _: Sel, command: Id) {
    let mut commands = added_to(this);
    if command != 0 && !commands.contains(&command) {
        commands.push(command);
        keep_commands(this, &commands);
    }
}

extern "C" fn remove_command(this: Id, _: Sel, command: Id) {
    let mut commands = added_to(this);
    commands.retain(|&one| one != command);
    keep_commands(this, &commands);
}

extern "C" fn added_commands(this: Id, _: Sel) -> Id {
    counted::autorelease(collections::array_from(&added_to(this)))
}
