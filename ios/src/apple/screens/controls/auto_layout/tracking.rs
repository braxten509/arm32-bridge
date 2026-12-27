//! `UITrackingLayoutGuide` and `UIKeyboardLayoutGuide`: rules that hold while the guide is near or away from an edge.
//!
//! Used by `super::register` and `super::super::keyboard_dismissal`. Uses `super::guides`,
//! `super::super::helpers`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, tracked rules, the keyboard guide's settings, and the dismiss padding.

use crate::apple::core_data::collections;
use crate::apple::screens::controls::helpers::{get_flag, get_float, get_id, set_float};
use crate::apple::screens::views::view_state;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// The bits of `NSDirectionalRectEdge`: top, leading, bottom, trailing.
const EDGES: [usize; 4] = [1, 2, 4, 8];
const NEAR: [&str; 4] = ["near.top", "near.leading", "near.bottom", "near.trailing"];
const AWAY: [&str; 4] = ["away.top", "away.leading", "away.bottom", "away.trailing"];
/// The keyboard stays docked at the foot of the screen, so these are the edges it is near.
const DOCKED: usize = 2 | 4 | 8;

pub(super) fn register() {
    methods(
        runtime::class_named("UITrackingLayoutGuide"),
        &[
            ("setConstraints:activeWhenNearEdge:", set_near as usize),
            ("setConstraints:activeWhenAwayFromEdge:", set_away as usize),
            ("constraintsActivatedWhenNearEdge:", near as usize),
            ("constraintsActivatedWhenAwayFromEdge:", away as usize),
            ("constraintsActiveWhenNearEdge:", near as usize),
            ("constraintsActiveWhenAwayFromEdge:", away as usize),
            ("removeAllTrackedConstraints", remove_all as usize),
        ],
    );
    methods(
        runtime::class_named("UIKeyboardLayoutGuide"),
        &[
            ("followsUndockedKeyboard", follows_undocked as usize),
            ("setFollowsUndockedKeyboard:", set_follows_undocked as usize),
            ("usesBottomSafeArea", uses_safe_area as usize),
            ("setUsesBottomSafeArea:", set_uses_safe_area as usize),
            ("keyboardDismissPadding", dismiss_padding as usize),
            ("setKeyboardDismissPadding:", set_dismiss_padding as usize),
        ],
    );
}

// ----- Tracked rules -----

fn switch(rules: Id, on: bool) {
    let name = match on {
        true => "activateConstraints:",
        false => "deactivateConstraints:",
    };
    if rules != 0 {
        runtime::send(runtime::class_named("NSLayoutConstraint"), name, &[rules]);
    }
}

/// Keeps `rules` under each edge named and puts them in force if they hold where the guide is.
fn keep(guide: Id, keys: [&'static str; 4], rules: Id, edges: usize, near: bool) {
    let copy = match rules {
        0 => 0,
        rules => runtime::send(rules, "copy", &[]),
    };
    for (edge, key) in EDGES.into_iter().zip(keys) {
        if edges & edge != 0 {
            switch(get_id(guide, key), false);
            property_set_object(guide, key, copy);
        }
    }
    let holds = match near {
        true => edges & DOCKED == edges,
        false => edges & DOCKED == 0,
    };
    switch(copy, holds && edges != 0);
    if copy != 0 {
        runtime::send(copy, "release", &[]);
    }
}

fn kept(guide: Id, keys: [&'static str; 4], edges: usize) -> Id {
    let found = EDGES
        .into_iter()
        .zip(keys)
        .filter(|(edge, _)| edges & edge != 0)
        .map(|(_, key)| get_id(guide, key))
        .find(|&rules| rules != 0);
    found.unwrap_or_else(|| collections::array_autoreleased(&[]))
}

extern "C" fn set_near(this: Id, _: Sel, rules: Id, edges: usize) {
    keep(this, NEAR, rules, edges, true);
}

extern "C" fn set_away(this: Id, _: Sel, rules: Id, edges: usize) {
    keep(this, AWAY, rules, edges, false);
}

extern "C" fn near(this: Id, _: Sel, edges: usize) -> Id {
    kept(this, NEAR, edges)
}

extern "C" fn away(this: Id, _: Sel, edges: usize) -> Id {
    kept(this, AWAY, edges)
}

extern "C" fn remove_all(this: Id, _: Sel) {
    for key in NEAR.into_iter().chain(AWAY) {
        switch(get_id(this, key), false);
        property_set_object(this, key, 0);
    }
}

// ----- The keyboard guide's settings -----

/// The keyboard here never undocks, so following it changes nothing about where the guide is.
extern "C" fn follows_undocked(this: Id, _: Sel) -> bool {
    get_flag(this, "followsUndockedKeyboard", false)
}

extern "C" fn set_follows_undocked(this: Id, _: Sel, follows: bool) {
    property_set(this, "followsUndockedKeyboard", u64::from(follows));
}

/// There is no bottom safe area here, so both settings put a hidden keyboard's guide at the view's foot.
extern "C" fn uses_safe_area(this: Id, _: Sel) -> bool {
    get_flag(this, "usesBottomSafeArea", true)
}

extern "C" fn set_uses_safe_area(this: Id, _: Sel, uses: bool) {
    property_set(this, "usesBottomSafeArea", u64::from(uses));
}

extern "C" fn dismiss_padding(this: Id, _: Sel) -> f64 {
    get_float(this, "keyboardDismissPadding", 0.0)
}

extern "C" fn set_dismiss_padding(this: Id, _: Sel, padding: f64) {
    set_float(this, "keyboardDismissPadding", padding);
}

// ----- The dismiss padding -----

/// The extra reach above the keyboard that a dismissing swipe has over `view`: that of the nearest guide.
pub(in crate::apple::screens::controls) fn padding_over(view: Id) -> f64 {
    let mut around = view;
    while around != 0 {
        let guide = get_id(around, "keyboardLayoutGuide");
        if guide != 0 {
            let padding = get_float(guide, "keyboardDismissPadding", 0.0);
            if padding > 0.0 {
                return padding;
            }
        }
        around = view_state(around).superview;
    }
    0.0
}
