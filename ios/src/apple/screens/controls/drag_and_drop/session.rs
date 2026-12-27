//! One drag as programs see it: its items, where it is, and the objects it carries.
//!
//! Used by `super::{register, carrying, landing, lists}`. Uses `core_data::{collections, string}`,
//! `controls::helpers`, `shared` and `apple_objects::runtime`.
//!
//! The same object answers for `UIDragSession` and `UIDropSession`, as drags never leave the program here.
//!
//! Main parts, in order: the table, `register`, making, what is in it, and loading.

use super::call_with;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::controls::helpers::{get_float, get_id, later};
use crate::apple::screens::touch::point_in_view;
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Itself;
use crate::apple::shared::described::Kind::{Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use std::sync::{Arc, Mutex};

const CLASS: &str = "_UIDragDropSession";

const TABLE: &[Described] = &[Described {
    name: CLASS,
    properties: &[
        ("items", Strong),
        ("localContext", Strong),
        ("allowsMoveOperation", Flag(true)),
        ("restrictedToDraggingApplication", Flag(false)),
        ("progressIndicatorStyle", Whole(1)),
        ("progress", Strong),
    ],
    of_object: &[("localDragSession", Itself)],
    ..BARE
}];

pub(super) fn register() {
    describe(TABLE);
    methods(
        runtime::class_named(CLASS),
        &[
            ("locationInView:", location_in as usize),
            ("hasItemsConformingToTypeIdentifiers:", has_kinds as usize),
            ("canLoadObjectsOfClass:", can_load as usize),
            ("loadObjectsOfClass:completion:", load as usize),
        ],
    );
}

// ----- Making -----

/// A new session without items; the caller has it.
pub(super) fn made(finger: Point) -> Id {
    let session = runtime::send(runtime::class_named(CLASS), "new", &[]);
    runtime::send(session, "setItems:", &[collections::array_autoreleased(&[])]);
    let progress = runtime::send(runtime::class_named("NSProgress"), "progressWithTotalUnitCount:", &[1]);
    property_set_object(session, "progress", progress);
    put_finger(session, finger);
    session
}

/// Where the finger is, in points of the window.
pub(super) fn put_finger(session: Id, finger: Point) {
    property_set(session, "finger.x", finger.x.to_bits());
    property_set(session, "finger.y", finger.y.to_bits());
}

pub(super) fn finger(session: Id) -> Point {
    Point {
        x: get_float(session, "finger.x", 0.0),
        y: get_float(session, "finger.y", 0.0),
    }
}

/// The finger in a view's own points.
pub(super) fn place_in(session: Id, view: Id) -> Point {
    match view {
        0 => finger(session),
        view => point_in_view(view, finger(session)),
    }
}

extern "C" fn location_in(this: Id, _: Sel, view: Id) -> Point {
    place_in(this, view)
}

// ----- What is in it -----

pub(super) fn items(session: Id) -> Vec<Id> {
    collections::array_items(get_id(session, "items"))
}

pub(super) fn add_items(session: Id, new: &[Id]) {
    let all = [items(session), new.to_vec()].concat();
    property_set_object(session, "items", collections::array_autoreleased(&all));
}

fn providers(session: Id) -> Vec<Id> {
    let items = items(session).into_iter();
    items
        .map(|item| get_id(item, "itemProvider"))
        .filter(|&provider| provider != 0)
        .collect()
}

extern "C" fn has_kinds(this: Id, _: Sel, kinds: Id) -> bool {
    let kinds = collections::array_items(kinds);
    let message = "hasItemConformingToTypeIdentifier:";
    let has = |provider: Id| {
        kinds
            .iter()
            .any(|&kind| runtime::send(provider, message, &[kind]) as u8 != 0)
    };
    providers(this).into_iter().any(has)
}

fn loads(provider: Id, class: Id) -> bool {
    runtime::send(provider, "canLoadObjectOfClass:", &[class]) as u8 != 0
}

extern "C" fn can_load(this: Id, _: Sel, class: Id) -> bool {
    providers(this).into_iter().any(|provider| loads(provider, class))
}

// ----- Loading -----

/// Loads an object from each item that has one of the class, and gives them all at once on the main thread.
extern "C" fn load(this: Id, _: Sel, class: Id, done: usize) -> Id {
    let providers: Vec<Id> = providers(this)
        .into_iter()
        .filter(|&provider| loads(provider, class))
        .collect();
    let done = counted::retain(runtime::send(done, "copy", &[]));
    let finish = move |objects: Vec<Id>| {
        let list = collections::array_from(&objects);
        later(move || {
            if done != 0 {
                call_with(done, list);
            }
            counted::release(list);
            counted::release(done);
        });
    };
    let count = providers.len();
    let message = "progressWithTotalUnitCount:";
    let progress = runtime::send(runtime::class_named("NSProgress"), message, &[count.max(1)]);
    if count == 0 {
        finish(Vec::new());
        return progress;
    }
    // What has come so far, by the place of its item, and how many are still to come.
    let loaded = Arc::new(Mutex::new((vec![0; count], count)));
    for (place, provider) in providers.into_iter().enumerate() {
        let loaded = loaded.clone();
        let came = answer_block(Box::new(move |[object, ..]| {
            let all = {
                let mut loaded = loaded.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                loaded.0[place] = counted::retain(object);
                loaded.1 -= 1;
                (loaded.1 == 0).then(|| std::mem::take(&mut loaded.0))
            };
            if let Some(all) = all {
                let objects: Vec<Id> = all.into_iter().filter(|&object| object != 0).collect();
                finish(objects.clone());
                objects.into_iter().for_each(counted::release);
            }
        }));
        runtime::send(provider, "loadObjectOfClass:completionHandler:", &[class, came]);
        counted::release(came);
    }
    progress
}

/// The kinds of data in a session, as text for the log.
pub(super) fn told(session: Id) -> String {
    let kinds = providers(session).into_iter();
    let kinds = kinds.map(|provider| string::describe(runtime::send(provider, "registeredTypeIdentifiers", &[])));
    kinds.collect::<Vec<_>>().join(" ")
}
