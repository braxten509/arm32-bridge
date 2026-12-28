//! The traits of a view, controller, window or scene: from what is around it, with its own overrides on top.
//!
//! Used by `super::{changes, overrides, colors}`, `screens::views` and `graphics::pictures`. Uses
//! `super::collection`, `screens::views`, `shared` and `apple_objects::runtime`.
//!
//! Hardly any program overrides traits. Until one does, all have the device's and nothing is worked out.
//!
//! Main parts, in order: `register`, overrides, finding the traits, and `Look`.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use super::changes;
use super::collection::{
    current, device_collection, device_traits, exchange_current, merge, object_of, set_of, single, Set, DARK_STYLE,
    NOTHING, STYLE,
};
use crate::apple::core_data::collections;
use crate::apple::screens::views::view_state;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// On each object: what it overrides, as a program told it by `traitOverrides` or a newer way.
pub(super) const OVERRIDES: &str = "traitOverrideCollection";
/// The same from what presents or holds it: `setOverrideTraitCollection:forChildViewController:`.
const FROM_PARENT: &str = "parentTraitOverride";
const LOOK: &str = "overrideUserInterfaceStyle";
/// Classes that have traits, and so may override them.
pub(super) const OWNERS: [&str; 5] = [
    "UIView",
    "UIViewController",
    "UIPresentationController",
    "UIWindowScene",
    "UIScreen",
];
const DEEPEST: usize = 256;

/// Whether anything overrides a trait since the program began.
static SPECIAL: AtomicBool = AtomicBool::new(false);

pub(in crate::apple::screens) fn has_overrides() -> bool {
    SPECIAL.load(Ordering::Relaxed)
}

pub(super) fn register() {
    for name in OWNERS {
        let class = runtime::class_named(name);
        if class == 0 {
            continue;
        }
        methods(
            class,
            &[
                ("traitCollection", collection_of as usize),
                (LOOK, look as usize),
                ("setOverrideUserInterfaceStyle:", set_look as usize),
                ("_setTraitOverrideCollection:", set_overrides as usize),
            ],
        );
    }
    methods(
        runtime::class_named("UIViewController"),
        &[
            (
                "setOverrideTraitCollection:forChildViewController:",
                set_for_child as usize,
            ),
            ("overrideTraitCollectionForChildViewController:", for_child as usize),
        ],
    );
    methods(
        runtime::class_named("UIPresentationController"),
        &[
            ("overrideTraitCollection", overrides_of as usize),
            ("setOverrideTraitCollection:", set_overrides as usize),
        ],
    );
}

// ----- Overrides -----

fn kept(object: Id, name: &'static str) -> Id {
    property_get(object, name).unwrap_or(0) as Id
}

/// Changes something an object overrides, and tells all it concerns.
pub(super) fn change(object: Id, work: impl FnOnce()) {
    let before = changes::remember(object);
    work();
    SPECIAL.store(true, Ordering::Relaxed);
    changes::tell_changes(before);
}

extern "C" fn look(this: Id, _: Sel) -> usize {
    property_get(this, LOOK).unwrap_or(0) as usize
}

extern "C" fn set_look(this: Id, selector: Sel, style: usize) {
    if look(this, selector) != style {
        change(this, || property_set(this, LOOK, style as u64));
    }
}

extern "C" fn overrides_of(this: Id, _: Sel) -> Id {
    kept(this, OVERRIDES)
}

pub(super) extern "C" fn set_overrides(this: Id, _: Sel, collection: Id) {
    if kept(this, OVERRIDES) != collection {
        change(this, || property_set_object(this, OVERRIDES, collection));
    }
}

extern "C" fn set_for_child(_this: Id, _: Sel, collection: Id, child: Id) {
    if child != 0 && kept(child, FROM_PARENT) != collection {
        change(child, || property_set_object(child, FROM_PARENT, collection));
    }
}

extern "C" fn for_child(_this: Id, _: Sel, child: Id) -> Id {
    kept(child, FROM_PARENT)
}

/// What an object changes in the traits it gets.
fn own(object: Id) -> Set {
    let mut set = NOTHING;
    for name in [FROM_PARENT, OVERRIDES] {
        let collection = kept(object, name);
        if collection != 0 {
            set = merge(set, set_of(collection));
        }
    }
    match property_get(object, LOOK).unwrap_or(0) {
        0 => set,
        style => merge(set, single(STYLE, style as i64)),
    }
}

// ----- Finding the traits -----

/// What an object takes its traits from: the next one around it, or 0.
fn around(object: Id) -> Id {
    let is = |name: &str| runtime::is_kind_of(object, runtime::class_named(name));
    if is("UIView") {
        let controller = kept(object, "viewController");
        if controller != 0 {
            return controller;
        }
        let state = view_state(object);
        if state.superview != 0 {
            return state.superview;
        }
        return if is("UIWindow") {
            runtime::send(object, "windowScene", &[])
        } else {
            0
        };
    }
    if is("UIViewController") {
        let parent = runtime::send(object, "parentViewController", &[]);
        if parent != 0 {
            return parent;
        }
        let presenter = runtime::send(object, "presentingViewController", &[]);
        if presenter != 0 {
            return runtime::send(object, "presentationController", &[]);
        }
        return match kept(object, "view") {
            0 => 0,
            view => view_state(view).superview,
        };
    }
    if is("UIPresentationController") {
        // What is presented lies on the window, not on the controller that asked for it.
        let presenter = runtime::send(object, "presentingViewController", &[]);
        let view = if presenter == 0 { 0 } else { kept(presenter, "view") };
        return if view == 0 {
            0
        } else {
            crate::apple::screens::views::window_of(view)
        };
    }
    0
}

pub(super) fn set_for(object: Id) -> Set {
    let usual = Set {
        traits: device_traits(),
        own: 0,
    };
    if !has_overrides() {
        return usual;
    }
    let mut chain = Vec::new();
    let mut next = object;
    while next != 0 && chain.len() < DEEPEST && !chain.contains(&next) {
        chain.push(next);
        next = around(next);
    }
    chain
        .into_iter()
        .rev()
        .fold(usual, |set, object| merge(set, own(object)))
}

/// Whether an object is shown in the dark look.
pub(in crate::apple::screens) fn is_dark_for(object: Id) -> bool {
    set_for(object).traits[STYLE] == DARK_STYLE
}

extern "C" fn collection_of(this: Id, _: Sel) -> Id {
    if has_overrides() {
        object_of(set_for(this))
    } else {
        device_collection()
    }
}

/// All an object's traits reach: itself, its view, and everything in that.
pub(super) fn below(object: Id) -> Vec<Id> {
    let mut all = Vec::new();
    let mut seen = HashSet::new();
    let mut waiting = vec![object];
    while let Some(object) = waiting.pop() {
        if object == 0 || !seen.insert(object) {
            continue;
        }
        all.push(object);
        let is = |name: &str| runtime::is_kind_of(object, runtime::class_named(name));
        if is("UIView") {
            waiting.extend(view_state(object).subviews.iter().rev());
            for controller in [kept(object, "viewController"), kept(object, "rootViewController")] {
                waiting.push(controller);
            }
        } else if is("UIViewController") {
            waiting.push(kept(object, "view"));
            waiting.push(runtime::send(object, "presentedViewController", &[]));
            let children = runtime::send(object, "childViewControllers", &[]);
            waiting.extend(if children == 0 {
                Vec::new()
            } else {
                collections::array_items(children)
            });
        } else if is("UIPresentationController") {
            waiting.push(runtime::send(object, "presentedViewController", &[]));
        } else if is("UIWindowScene") {
            waiting.extend(collections::array_items(runtime::send(object, "windows", &[])));
        }
    }
    all
}

// ----- Drawing for a view -----

/// While it lives, colors and pictures are chosen for a view: `UITraitCollection.currentTraitCollection` is its own.
pub struct Look {
    before: Id,
    is_changed: bool,
}

impl Look {
    /// As `of`, or `None` where nothing chooses for itself.
    pub fn if_changed(object: Id) -> Option<Self> {
        has_overrides().then(|| Look::of(object))
    }

    pub(crate) fn of(object: Id) -> Self {
        if !has_overrides() {
            return Look {
                before: 0,
                is_changed: false,
            };
        }
        let own = object_of(set_for(object));
        let chosen = if own == device_collection() { 0 } else { own };
        Look {
            before: exchange_current(chosen),
            is_changed: true,
        }
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        if self.is_changed {
            exchange_current(self.before);
        }
    }
}

/// What the calling thread draws for, as a set.
pub(super) fn current_set() -> Set {
    set_of(current())
}
