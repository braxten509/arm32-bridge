//! Telling views and controllers that their traits are others now, and everyone who asked for certain ones.
//!
//! Used by `super::{register, inherited}`, `screens::views`. Uses `super::{collection, inherited, kinds}`,
//! `core_data`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, comparing before and after, telling one object, and registrations.

use std::collections::HashSet;

use super::collection::{
    object_of, same, Set, ACTIVE, CATEGORY, CONTRAST, DIRECTION, GAMUT, HORIZONTAL, LEVEL, STYLE, VERTICAL, WEIGHT,
};
use super::inherited::{below, has_overrides, set_for, Look, OWNERS};
use super::kinds;
use crate::apple::core_data::collections;
use crate::apple::screens::controls::{get_id, tell};
use crate::apple::screens::views::allows_cross_shape;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const REGISTRATION: &str = "_UITraitChangeRegistration";
/// On an object: its registrations.
const ASKED: &str = "traitChangeRegistrations";
/// On a view: the look it was last told of.
const SHOWN_LOOK: &str = "shownLook";

const TABLE: &[Described] = &[Described {
    name: REGISTRATION,
    properties: &[
        ("traits", Copied),
        ("handler", Copied),
        ("target", Weak),
        ("action", Whole(0)),
        ("owner", Weak),
        ("kept", Strong),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(TABLE);
    for name in OWNERS {
        let class = runtime::class_named(name);
        if class == 0 {
            continue;
        }
        methods(
            class,
            &[
                ("traitCollectionDidChange:", stubs::ignore_object as usize),
                ("registerForTraitChanges:withHandler:", ask_with_block as usize),
                ("registerForTraitChanges:withTarget:action:", ask_with_target as usize),
                ("registerForTraitChanges:withAction:", ask_with_action as usize),
                ("unregisterForTraitChanges:", ask_no_more as usize),
            ],
        );
    }
}

// ----- Before and after -----

/// The traits each of some objects had.
pub(in crate::apple::screens) struct Before(Vec<(Id, Set)>);

/// What everything an object reaches has now, to compare with after a change.
pub(in crate::apple::screens) fn remember(object: Id) -> Before {
    remember_many(&[object])
}

/// What everything reachable from `roots` has now, deduplicated across roots.
pub(super) fn remember_many(roots: &[Id]) -> Before {
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for &root in roots {
        for object in below(root) {
            if seen.insert(object) {
                entries.push((counted::retain(object), set_for(object)));
            }
        }
    }
    Before(entries)
}

/// Tells all whose traits are others now, from the outside in.
pub(in crate::apple::screens) fn tell_changes(before: Before) {
    for (object, old) in before.0 {
        let new = set_for(object);
        if !same(old, new) {
            tell_one(object, old, new);
        }
        counted::release(object);
    }
}

// ----- Telling one object -----

fn tell_one(object: Id, old: Set, new: Set) {
    let last = object_of(old);
    let _look = has_overrides().then(|| Look::of(object));
    let is_view = runtime::is_kind_of(object, runtime::class_named("UIView"));
    if is_view {
        crate::apple::screens::storyboard::trait_storage::apply(object);
    }
    let looks = [STYLE, GAMUT, CONTRAST, LEVEL, ACTIVE];
    let layout_traits: &[usize] = if allows_cross_shape() {
        &[CATEGORY, DIRECTION, HORIZONTAL, VERTICAL, WEIGHT]
    } else {
        &[CATEGORY, DIRECTION, WEIGHT]
    };
    if is_view && looks.iter().any(|&index| old.traits[index] != new.traits[index]) {
        // Its picture and its words were made with the old colors.
        property_set(
            object,
            SHOWN_LOOK,
            looks
                .iter()
                .fold(0, |all, &index| all << 8 | new.traits[index] as u64 & 0xff),
        );
        runtime::send(object, "setNeedsDisplay", &[]);
        runtime::send(object, "setNeedsLayout", &[]);
        tell(object, "_colorsMayHaveChanged", &[]);
    } else if is_view
        && layout_traits
            .iter()
            .any(|&index| old.traits[index] != new.traits[index])
    {
        runtime::send(object, "setNeedsDisplay", &[]);
        runtime::send(object, "setNeedsLayout", &[]);
    }
    runtime::send(object, "traitCollectionDidChange:", &[last]);
    tell(object, "_traitsDidChangeFromCollection:", &[last]);
    for registration in registrations(object) {
        let traits = get_id(registration, "traits");
        let traits = if traits == 0 {
            Vec::new()
        } else {
            collections::array_items(traits)
        };
        if traits
            .into_iter()
            .any(|trait_class| kinds::differs(trait_class, old, new))
        {
            call(registration, object, last);
        }
    }
}

fn call(registration: Id, object: Id, last: Id) {
    let handler = get_id(registration, "handler");
    if handler != 0 {
        // SAFETY: a `void (^)(id<UITraitEnvironment>, UITraitCollection *)`.
        let invoke: extern "C" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        invoke(handler, object, last);
        return;
    }
    let target = get_id(registration, "target");
    let action = property_get(registration, "action").unwrap_or(0) as Sel;
    let target = if target == 0 { object } else { target };
    if let Some(function) = runtime::imp_to_tell(target, action) {
        // A method that takes fewer arguments leaves the others alone.
        let act: extern "C" fn(Id, Sel, Id, Id) = unsafe { std::mem::transmute(function) };
        act(target, action, object, last);
    }
}

// ----- Registrations -----

fn registrations(object: Id) -> Vec<Id> {
    match get_id(object, ASKED) {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

fn add(object: Id, traits: Id, fill: impl FnOnce(Id)) -> Id {
    let made = counted::autorelease(runtime::send(runtime::class_named(REGISTRATION), "new", &[]));
    runtime::send(made, "setTraits:", &[traits]);
    property_set(made, "owner", object as u64);
    fill(made);
    let mut all = registrations(object);
    all.push(made);
    property_set_object(object, ASKED, collections::array_autoreleased(&all));
    made
}

extern "C" fn ask_with_block(this: Id, _: Sel, traits: Id, handler: usize) -> Id {
    add(this, traits, |made| {
        runtime::send(made, "setHandler:", &[handler]);
    })
}

extern "C" fn ask_with_target(this: Id, _: Sel, traits: Id, target: Id, action: Sel) -> Id {
    add(this, traits, |made| {
        property_set(made, "target", target as u64);
        property_set(made, "action", action as u64);
    })
}

extern "C" fn ask_with_action(this: Id, selector: Sel, traits: Id, action: Sel) -> Id {
    ask_with_target(this, selector, traits, 0, action)
}

extern "C" fn ask_no_more(this: Id, _: Sel, registration: Id) {
    let mut all = registrations(this);
    all.retain(|&one| one != registration);
    property_set_object(this, ASKED, collections::array_autoreleased(&all));
}
