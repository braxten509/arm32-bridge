//! `UIDragInteraction` and `UIDropInteraction`: what makes a view give or take dragged things.
//!
//! Used by `super::{register, lists}`. Uses `super::carrying`, `controls::helpers`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, coming to a view, the finger, and watching while a drag is on.

use super::carrying;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::controls::helpers::{get_flag, get_id};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Fill, Whole};
use crate::apple::shared::described::Kind::{Flag, Weak};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const DRAG: &str = "UIDragInteraction";
pub(super) const DROP: &str = "UIDropInteraction";
const RECOGNIZER: &str = "dragRecognizer";
/// What watches a drag while it is on: every picture, and other fingers.
const LINK: &str = "dragDisplayLink";
const TAPS: &str = "dragTapRecognizer";

const CLASSES: &[Described] = &[
    Described {
        name: DRAG,
        properties: &[
            ("delegate", Weak),
            ("view", Weak),
            // On an iPhone a program has to turn it on.
            ("enabled", Flag(false)),
            ("allowsSimultaneousRecognitionDuringLift", Flag(false)),
        ],
        of_class: &[("isEnabledByDefault", Whole(0)), ("enabledByDefault", Whole(0))],
        of_object: &[("initWithDelegate:", Fill(&["delegate"]))],
        ..BARE
    },
    Described {
        name: DROP,
        properties: &[
            ("delegate", Weak),
            ("view", Weak),
            ("allowsSimultaneousDropSessions", Flag(false)),
        ],
        of_object: &[("initWithDelegate:", Fill(&["delegate"]))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named(DRAG),
        &[
            ("willMoveToView:", drag_leaves as usize),
            ("didMoveToView:", drag_comes as usize),
            ("_dragPressed:", pressed as usize),
            ("_dragRests:", rests as usize),
            ("_dragTapped:", tapped as usize),
        ],
    );
    methods(
        runtime::class_named(DROP),
        &[
            ("willMoveToView:", drop_leaves as usize),
            ("didMoveToView:", drop_comes as usize),
        ],
    );
}

pub(super) fn view_of(interaction: Id) -> Id {
    property_get(interaction, "view").unwrap_or(0) as Id
}

pub(super) fn delegate_of(interaction: Id) -> Id {
    runtime::send(interaction, "delegate", &[])
}

// ----- Coming to a view -----

extern "C" fn drag_leaves(this: Id, _: Sel, view: Id) {
    let recognizer = get_id(this, RECOGNIZER);
    if view == 0 && recognizer != 0 {
        runtime::send(view_of(this), "removeGestureRecognizer:", &[recognizer]);
        property_set_object(this, RECOGNIZER, 0);
    }
}

extern "C" fn drag_comes(this: Id, _: Sel, view: Id) {
    property_set(this, "view", view as u64);
    if view == 0 {
        return;
    }
    let recognizer = runtime::send(runtime::class_named("UILongPressGestureRecognizer"), "alloc", &[]);
    let action = runtime::sel("_dragPressed:");
    let recognizer = runtime::send(recognizer, "initWithTarget:action:", &[this, action]);
    runtime::send(view, "addGestureRecognizer:", &[recognizer]);
    property_set_object(this, RECOGNIZER, recognizer);
    counted::release(recognizer);
}

extern "C" fn drop_leaves(_this: Id, _: Sel, _view: Id) {}

extern "C" fn drop_comes(this: Id, _: Sel, view: Id) {
    property_set(this, "view", view as u64);
}

// ----- The finger -----

/// Where a recognizer's finger is in the window.
fn finger_of(recognizer: Id) -> Point {
    let selector = runtime::sel("locationInView:");
    runtime::imp_for(recognizer, selector).map_or(Point::default(), |function| {
        let ask: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(function) };
        ask(recognizer, selector, 0)
    })
}

extern "C" fn pressed(this: Id, _: Sel, recognizer: Id) {
    const BEGAN: usize = 1;
    const CHANGED: usize = 2;
    const ENDED: usize = 3;
    let finger = finger_of(recognizer);
    match runtime::send(recognizer, "state", &[]) {
        BEGAN if get_flag(this, "enabled", false) => carrying::begin(this, finger),
        CHANGED => carrying::follow(this, finger),
        ENDED => carrying::let_go(this, finger),
        _ => carrying::give_up(this),
    }
}

// ----- While a drag is on -----

/// Has the drag hear of every picture, and of taps of other fingers.
pub(super) fn watch(this: Id, window: Id) {
    let class = runtime::class_named("CADisplayLink");
    let link = runtime::send(
        class,
        "displayLinkWithTarget:selector:",
        &[this, runtime::sel("_dragRests:")],
    );
    let run_loop = runtime::send(runtime::class_named("NSRunLoop"), "mainRunLoop", &[]);
    let mode = string::hand_out("kCFRunLoopCommonModes");
    runtime::send(link, "addToRunLoop:forMode:", &[run_loop, mode]);
    property_set_object(this, LINK, link);
    let taps = runtime::send(runtime::class_named("UITapGestureRecognizer"), "alloc", &[]);
    let taps = runtime::send(taps, "initWithTarget:action:", &[this, runtime::sel("_dragTapped:")]);
    runtime::send(window, "addGestureRecognizer:", &[taps]);
    property_set_object(this, TAPS, taps);
    counted::release(taps);
}

pub(super) fn stop_watching(this: Id) {
    runtime::send(get_id(this, LINK), "invalidate", &[]);
    property_set_object(this, LINK, 0);
    let taps = get_id(this, TAPS);
    if taps != 0 {
        runtime::send(runtime::send(taps, "view", &[]), "removeGestureRecognizer:", &[taps]);
        property_set_object(this, TAPS, 0);
    }
}

extern "C" fn rests(this: Id, _: Sel, _link: Id) {
    carrying::rest(this);
}

extern "C" fn tapped(this: Id, _: Sel, recognizer: Id) {
    carrying::tapped(this, finger_of(recognizer));
}
