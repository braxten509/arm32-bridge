//! `UIKey`, `UIPress` and `UIPressesEvent`: what a responder is told of a key.
//!
//! Used by `super::delivery`. Uses `services::extras` for sets, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, `register`, the modifiers held down, and making a press and its event.

use std::sync::atomic::{AtomicIsize, Ordering};

use super::usage;
use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Real, Strong, Text, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIPressPhase`
pub(super) const BEGAN: isize = 0;
pub(super) const CHANGED: isize = 1;
pub(super) const ENDED: isize = 3;
pub(super) const CANCELLED: isize = 4;
/// `UIEventTypePresses`
const PRESSES_EVENT: u64 = 3;

static HELD: AtomicIsize = AtomicIsize::new(0);

const CLASSES: &[Described] = &[
    Described {
        name: "UIKey",
        properties: &[
            ("characters", Text("")),
            ("charactersIgnoringModifiers", Text("")),
            ("modifierFlags", Whole(0)),
            ("keyCode", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "UIPress",
        properties: &[
            ("timestamp", Real(0.0)),
            ("phase", Whole(0)),
            ("type", Whole(0)),
            ("force", Real(0.0)),
            ("window", Weak),
            ("responder", Weak),
            ("gestureRecognizers", Copied),
            ("key", Strong),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    let event = define_class("UIPressesEvent", "UIEvent", 8);
    methods(
        event,
        &[
            ("allPresses", all_presses as usize),
            ("pressesForGestureRecognizer:", presses_for as usize),
        ],
    );
    for name in ["UIEvent", "UIGestureRecognizer"] {
        methods(
            runtime::class_named(name),
            &[("modifierFlags", modifier_flags as usize)],
        );
    }
}

/// The modifier keys that are down now.
fn held_modifiers() -> isize {
    HELD.load(Ordering::Relaxed)
}

pub(super) fn set_held_modifiers(flags: isize) {
    HELD.store(flags, Ordering::Relaxed);
}

extern "C" fn modifier_flags(_: Id, _: Sel) -> isize {
    held_modifiers()
}

/// A new key with what it writes; the caller owns it.
pub(super) fn make_key(code: u32, characters: &str, ignoring: &str, flags: isize) -> Id {
    let key = runtime::alloc_instance(runtime::class_named("UIKey"));
    for (name, value) in [("characters", characters), ("charactersIgnoringModifiers", ignoring)] {
        let text = string::make(value);
        property_set_object(key, name, text);
        counted::release(text);
    }
    property_set(key, "modifierFlags", flags as u64);
    property_set(key, "keyCode", u64::from(code));
    key
}

/// A new press of `key` that has just begun; the caller owns it.
pub(super) fn make_press(code: u32, key: Id, window: Id, responder: Id, stamp: f64) -> Id {
    let press = runtime::alloc_instance(runtime::class_named("UIPress"));
    property_set_object(press, "key", key);
    property_set(press, "type", usage::press_type(code) as u64);
    property_set(press, "window", window as u64);
    property_set(press, "responder", responder as u64);
    update_press(press, BEGAN, stamp);
    press
}

pub(super) fn update_press(press: Id, phase: isize, stamp: f64) {
    property_set(press, "phase", phase as u64);
    property_set(press, "timestamp", stamp.to_bits());
    let force: f64 = if phase == ENDED || phase == CANCELLED { 0.0 } else { 1.0 };
    property_set(press, "force", force.to_bits());
}

/// An event with these presses, autoreleased.
pub(super) fn make_event(presses: &[Id], stamp: f64) -> Id {
    let event = runtime::alloc_instance(runtime::class_named("UIPressesEvent"));
    property_set(event, "type", PRESSES_EVENT);
    let set = extras::set_from(presses);
    property_set_object(event, "presses", set);
    counted::release(set);
    property_set(event, "timestamp", stamp.to_bits());
    counted::autorelease(event)
}

extern "C" fn all_presses(this: Id, _: Sel) -> Id {
    property_get(this, "presses").unwrap_or(0) as Id
}

/// A key goes to every recognizer that asks for presses of its kind, so all of an event's presses are theirs.
extern "C" fn presses_for(this: Id, _: Sel, _recognizer: Id) -> Id {
    property_get(this, "presses").unwrap_or(0) as Id
}
