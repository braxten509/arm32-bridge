//! `UIArrangementViewController`: a primary and a secondary view, split side by side or overlaid.
//!
//! Used by `super::register`. Uses `screens::{controls, views}`, `graphics::geometry`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, `register`, the children, layout, and what a placement is in.
//!
//! A split goes along the longer side of the screen. Where the arrangement doesn't allow that
//! direction only the primary view shows.

use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::get_id;
use crate::apple::screens::views::send_rect;
use crate::apple::shared::asking::ask;
use crate::apple::shared::described::Kind::{Flag, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIAxis`.
const HORIZONTAL: isize = 1;
const VERTICAL: isize = 2;
const BOTH: isize = 3;
/// The line left between two views side by side.
const GAP: f64 = 1.0;
const KEYS: [&str; 2] = ["primaryController", "secondaryController"];

const CLASSES: &[Described] = &[
    Described {
        name: "UIArrangement",
        properties: &[("axes", Whole(BOTH))],
        ..BARE
    },
    Described {
        name: "UISplitArrangement",
        parent: "UIArrangement",
        ..BARE
    },
    Described {
        name: "UIOverlayArrangement",
        parent: "UIArrangement",
        ..BARE
    },
    Described {
        name: "UIArrangementViewState",
        properties: &[("zIndex", Whole(0)), ("splitAxis", Whole(0)), ("visible", Flag(true))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    let container = define_class("UIArrangementViewController", "UIViewController", 8);
    methods(
        container,
        &[
            ("setViewController:forPlacement:animated:", set_child as usize),
            ("viewControllerForPlacement:", child_at as usize),
            ("placementForViewController:", placement_of as usize),
            ("arrangement", arrangement as usize),
            ("updateArrangement:animated:", update as usize),
            ("stateForPlacement:", state as usize),
            ("viewDidLayoutSubviews", laid_out as usize),
        ],
    );
    methods(
        runtime::class_named("UIViewController"),
        &[("arrangementViewController", containing as usize)],
    );
}

fn made(class: &str) -> Id {
    let object = runtime::send(runtime::class_named(class), "alloc", &[]);
    runtime::send(object, "init", &[])
}

// ----- The children -----

/// Runs `change` inside one animation when asked to.
fn animated(wanted: u8, change: impl FnOnce()) {
    let class = runtime::class_named("UIView");
    if wanted != 0 {
        runtime::send(class, "beginAnimations:context:", &[0, 0]);
    }
    change();
    if wanted != 0 {
        runtime::send(class, "commitAnimations", &[]);
    }
}

extern "C" fn child_at(this: Id, _: Sel, placement: isize) -> Id {
    KEYS.get(placement as usize).map_or(0, |key| get_id(this, key))
}

extern "C" fn placement_of(this: Id, _: Sel, child: Id) -> isize {
    let found = KEYS.iter().position(|key| child != 0 && get_id(this, key) == child);
    // `NSNotFound`.
    found.map_or(isize::MAX, |place| place as isize)
}

extern "C" fn set_child(this: Id, _: Sel, child: Id, placement: isize, motion: u8) {
    let Some(&key) = KEYS.get(placement as usize) else {
        return;
    };
    let old = get_id(this, key);
    if old == child {
        return;
    }
    if old != 0 {
        runtime::send(old, "willMoveToParentViewController:", &[0]);
        runtime::send(runtime::send(old, "view", &[]), "removeFromSuperview", &[]);
        runtime::send(old, "removeFromParentViewController", &[]);
    }
    property_set_object(this, key, child);
    if child != 0 {
        runtime::send(this, "addChildViewController:", &[child]);
        let around = runtime::send(this, "view", &[]);
        runtime::send(around, "addSubview:", &[runtime::send(child, "view", &[])]);
        runtime::send(child, "didMoveToParentViewController:", &[this]);
        animated(motion, || arrange(this));
    }
}

extern "C" fn arrangement(this: Id, _: Sel) -> Id {
    if get_id(this, "arrangement") == 0 {
        let split = made("UISplitArrangement");
        property_set_object(this, "arrangement", split);
        runtime::send(split, "release", &[]);
    }
    get_id(this, "arrangement")
}

extern "C" fn update(this: Id, _: Sel, wanted: Id, motion: u8) {
    let copy = runtime::send(wanted, "copy", &[]);
    property_set_object(this, "arrangement", copy);
    runtime::send(copy, "release", &[]);
    animated(motion, || arrange(this));
}

// ----- Layout -----

/// Where each of the two views goes (`None`: hidden) and the axis of a split.
fn places(whole: Rect, overlay: bool, axes: isize) -> ([Option<Rect>; 2], isize) {
    let (width, height) = (whole.size.width, whole.size.height);
    let wide = width > height;
    let along = if wide { HORIZONTAL } else { VERTICAL };
    if axes & along == 0 {
        return ([Some(whole), None], 0);
    }
    let (first, second) = if wide {
        let half = ((width - GAP) / 2.0).floor();
        (
            Rect::new(0.0, 0.0, half, height),
            Rect::new(half + GAP, 0.0, width - half - GAP, height),
        )
    } else {
        let half = ((height - GAP) / 2.0).floor();
        (
            Rect::new(0.0, 0.0, width, half),
            Rect::new(0.0, half + GAP, width, height - half - GAP),
        )
    };
    if overlay {
        // The second view floats over the far half of the first.
        ([Some(whole), Some(second)], 0)
    } else {
        ([Some(first), Some(second)], along)
    }
}

fn layout_of(this: Id) -> ([Option<Rect>; 2], isize, bool) {
    let view = runtime::send(this, "view", &[]);
    let bounds = ask::<Rect>(view, "bounds");
    let current = arrangement(this, 0);
    let overlay_class = runtime::class_named("UIOverlayArrangement");
    let overlay = runtime::send(current, "isKindOfClass:", &[overlay_class]) & 0xFF != 0;
    let axes = runtime::send(current, "axes", &[]) as isize;
    let whole = Rect::new(0.0, 0.0, bounds.size.width, bounds.size.height);
    let (mut rects, axis) = places(whole, overlay, axes);
    // A view alone takes all the room.
    if get_id(this, KEYS[1]) == 0 {
        rects = [Some(whole), None];
    }
    (rects, axis, overlay)
}

fn arrange(this: Id) {
    let (rects, _, overlay) = layout_of(this);
    let around = runtime::send(this, "view", &[]);
    for (key, rect) in KEYS.into_iter().zip(rects) {
        let child = get_id(this, key);
        if child == 0 {
            continue;
        }
        let view = runtime::send(child, "view", &[]);
        runtime::send(view, "setHidden:", &[usize::from(rect.is_none())]);
        if let Some(rect) = rect {
            send_rect(view, "setFrame:", rect);
        }
    }
    let second = get_id(this, KEYS[1]);
    if overlay && second != 0 {
        runtime::send(around, "bringSubviewToFront:", &[runtime::send(second, "view", &[])]);
    }
}

extern "C" fn laid_out(this: Id, _: Sel) {
    arrange(this);
}

// ----- What a placement is in -----

extern "C" fn state(this: Id, _: Sel, placement: isize) -> Id {
    let (rects, axis, overlay) = layout_of(this);
    let state = made("UIArrangementViewState");
    let place = placement.clamp(0, 1) as usize;
    let shown = rects[place].is_some() && child_at(this, 0, placement) != 0;
    property_set(state, "visible", u64::from(shown));
    property_set(state, "zIndex", u64::from(overlay && place == 1));
    property_set(state, "splitAxis", axis as u64);
    runtime::send(state, "autorelease", &[])
}

/// The nearest arrangement controller around a view controller.
extern "C" fn containing(this: Id, _: Sel) -> Id {
    let class = runtime::class_named("UIArrangementViewController");
    let mut current = runtime::send(this, "parentViewController", &[]);
    while current != 0 {
        if runtime::send(current, "isKindOfClass:", &[class]) & 0xFF != 0 {
            return current;
        }
        current = runtime::send(current, "parentViewController", &[]);
    }
    0
}
