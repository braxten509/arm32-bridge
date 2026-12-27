//! `UISheetPresentationControllerDetent`: the heights at which a sheet rests.
//!
//! Used by `super::{register, sheets, sheet_pulling}`. Uses `controls::helpers`, `core_data::{collections, string}`,
//! `shared` and `apple_system::mach`.
//!
//! Main parts, in order: `register`, making them, and `heights`.

use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::helpers::{get_id, new_object};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Real, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const CLASS: &str = "UISheetPresentationControllerDetent";
/// What a program's block is told about the sheet's room.
const ROOM: &str = "_UISheetDetentResolutionContext";
pub(super) const MEDIUM: &str = "com.apple.UIKit.medium";
pub(super) const LARGE: &str = "com.apple.UIKit.large";
/// The share of the largest height at which a medium sheet rests.
const MEDIUM_SHARE: f64 = 0.5;
/// `UISheetPresentationControllerDetentInactive`: a height that isn't there now.
const INACTIVE: f64 = f64::MAX;

const CLASSES: &[Described] = &[
    Described {
        name: CLASS,
        properties: &[("identifier", Copied), ("resolver", Copied)],
        ..BARE
    },
    Described {
        name: ROOM,
        properties: &[("containerTraitCollection", Strong), ("maximumDetentValue", Real(0.0))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    let class = runtime::class_named(CLASS);
    class_methods(
        class,
        &[
            ("mediumDetent", medium as usize),
            ("largeDetent", large as usize),
            ("customDetentWithIdentifier:resolver:", custom as usize),
        ],
    );
    methods(class, &[("resolvedValueInContext:", resolved as usize)]);
}

// ----- Making them -----

fn made(identifier: Id, resolver: usize) -> Id {
    let detent = counted::autorelease(new_object(CLASS));
    runtime::send(detent, "setIdentifier:", &[identifier]);
    if resolver != 0 {
        runtime::send(detent, "setResolver:", &[resolver]);
    }
    detent
}

extern "C" fn medium(_: Class, _: Sel) -> Id {
    made(string::make(MEDIUM), 0)
}

extern "C" fn large(_: Class, _: Sel) -> Id {
    made(string::make(LARGE), 0)
}

/// Without a name of its own a detent gets one nobody else has.
extern "C" fn custom(_: Class, _: Sel, identifier: Id, resolver: usize) -> Id {
    let name = if identifier == 0 {
        let unique = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
        runtime::send(unique, "UUIDString", &[])
    } else {
        identifier
    };
    made(name, resolver)
}

pub(super) fn name_of(detent: Id) -> String {
    match get_id(detent, "identifier") {
        0 => String::new(),
        name => string::get(name),
    }
}

// ----- How high they are -----

extern "C" fn resolved(this: Id, _: Sel, room: Id) -> f64 {
    let highest: f64 = ask(room, "maximumDetentValue");
    let resolver = property_get(this, "resolver").unwrap_or(0) as usize;
    if resolver != 0 {
        // SAFETY: the program's block takes the room and answers a height.
        return unsafe {
            let invoke: extern "C" fn(usize, Id) -> f64 =
                std::mem::transmute((*(resolver as *const BlockHeader)).invoke);
            invoke(resolver, room)
        };
    }
    if name_of(this) != MEDIUM {
        return highest;
    }
    // Where the screen is low there is no half height.
    let traits = get_id(room, "containerTraitCollection");
    let is_low = traits != 0 && runtime::send(traits, "verticalSizeClass", &[]) == 1;
    if is_low {
        INACTIVE
    } else {
        (highest * MEDIUM_SHARE).round()
    }
}

/// The names of a sheet's detents with their heights, lowest first; never none.
pub(super) fn heights(detents: Id, traits: Id, highest: f64) -> Vec<(String, f64)> {
    let room = counted::autorelease(new_object(ROOM));
    property_set_object(room, "containerTraitCollection", traits);
    crate::apple::graphics::layers::send_struct(room, "setMaximumDetentValue:", highest);
    let list = if detents == 0 {
        Vec::new()
    } else {
        collections::array_items(detents)
    };
    let mut all: Vec<(String, f64)> = list
        .into_iter()
        .map(|detent| (name_of(detent), resolved(detent, 0, room)))
        .filter(|&(_, height)| height.is_finite() && height < INACTIVE && height > 0.0)
        .map(|(name, height)| (name, height.min(highest)))
        .collect();
    all.sort_by(|one, two| one.1.total_cmp(&two.1));
    if all.is_empty() {
        all.push((LARGE.to_string(), highest));
    }
    all
}
