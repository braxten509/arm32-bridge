//! Which view holds a layout rule, and when a tree of views has to be worked out again.
//!
//! Used by `super::{rules, passes, fitting}`, `super::super::{stack_view, labels, buttons}` and
//! `crate::apple::screens::{views, storyboard}`. Uses `super::rules`, `super::super::helpers`,
//! `crate::apple::core_data::collections`, `crate::apple::screens::views`,
//! `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, finding views (`view_of`, `top_of`, `shared_parent`), turning
//! rules on and off, marking trees as changed, and the methods of `UIView`.
//!
//! A tree is marked at its topmost view. Games that never use rules pay nothing: `IN_USE` stays off.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;

use super::super::helpers::{class_is, get_id};
use super::rules;
use crate::apple::core_data::{collections, string};
use crate::apple::screens::views::{layout_wanted, view_state, view_state_raw};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

/// The most superviews followed, against views that hold each other.
const MOST_PARENTS: usize = 256;
/// The view that holds a rule, kept on the rule.
const HOLDER: &str = "heldBy";
/// When a rule was turned on, counted over all rules.
const TURN: &str = "turnedOnAs";

/// Some view is placed by rules, or wants to be.
static IN_USE: AtomicBool = AtomicBool::new(false);
static NEXT_TURN: AtomicU64 = AtomicU64::new(1);

/// Gives `UIView` its rule methods.
pub(super) fn register() {
    methods(
        runtime::class_named("UIView"),
        &[
            (
                "translatesAutoresizingMaskIntoConstraints",
                translates_autoresizing as usize,
            ),
            (
                "setTranslatesAutoresizingMaskIntoConstraints:",
                set_translates_autoresizing as usize,
            ),
            ("constraints", rules_held as usize),
            ("addConstraint:", add_rule as usize),
            ("addConstraints:", add_rules as usize),
            ("removeConstraint:", remove_rule as usize),
            ("removeConstraints:", remove_rules as usize),
            ("constraintsAffectingLayoutForAxis:", rules_about as usize),
            ("updateConstraints", stubs::return_nothing as usize),
            ("updateConstraintsIfNeeded", update_if_needed as usize),
            ("needsUpdateConstraints", needs_update as usize),
            ("setNeedsUpdateConstraints", set_needs_update as usize),
        ],
    );
}

pub(super) fn in_use() -> bool {
    IN_USE.load(Ordering::Relaxed)
}

// ----- Finding views -----

/// The view an item of a rule stands in: itself, or the view a guide belongs to.
pub(super) fn view_of(item: Id) -> Id {
    if item != 0 && class_is(item, "UILayoutGuide") {
        runtime::send(item, "owningView", &[])
    } else {
        item
    }
}

/// `view` and the views around it, innermost first.
pub(super) fn line_of(view: Id) -> impl Iterator<Item = Id> {
    let start = (view != 0).then_some(view);
    std::iter::successors(start, |&view| match view_state(view).superview {
        0 => None,
        parent => Some(parent),
    })
    .take(MOST_PARENTS)
}

/// The topmost view around `view`.
pub(super) fn top_of(view: Id) -> Id {
    line_of(view).last().unwrap_or(0)
}

/// The innermost view that holds both items, or 0. A missing second item changes nothing.
pub(super) fn shared_parent(first: Id, second: Id) -> Id {
    if second == 0 {
        return view_of(first);
    }
    let (first, second) = (view_of(first), view_of(second));
    if first == second {
        return first;
    }
    let around: Vec<Id> = line_of(first).collect();
    line_of(second).find(|view| around.contains(view)).unwrap_or(0)
}

// ----- Turning rules on and off -----

/// The view that holds `rule`, or 0 for a rule that is off.
pub(super) fn holder(rule: Id) -> Id {
    get_id(rule, HOLDER)
}

/// The place of `rule` among all rules, in the order they were turned on.
pub(super) fn turn_of(rule: Id) -> u64 {
    property_get(rule, TURN).unwrap_or(0)
}

/// Lets `view` hold `rule`, which turns the rule on.
fn hold(view: Id, rule: Id) {
    match holder(rule) {
        current if current == view => return,
        0 => {}
        _ => deactivate(rule),
    }
    counted::retain(rule);
    view_state_raw(view).automatic.rules.push(rule);
    property_set(rule, HOLDER, view as u64);
    property_set(rule, TURN, NEXT_TURN.fetch_add(1, Ordering::Relaxed));
    layout_changed(view);
}

/// Lets `view` hold the rules a screen file gave it.
pub(in crate::apple::screens) fn adopt_rules(view: Id, rules: &[Id]) {
    for &rule in rules.iter().filter(|&&rule| rules::items(rule).0 != 0) {
        hold(view, rule);
    }
}

pub(super) fn activate(rule: Id) {
    if rule == 0 || holder(rule) != 0 {
        return;
    }
    let (first, second) = rules::items(rule);
    match shared_parent(first, second) {
        0 => {
            let anchors = ["firstAnchor", "secondAnchor"]
                .map(|name| string::get(runtime::send(runtime::send(rule, name, &[]), "description", &[])));
            collections::raise_named(
                "NSGenericException",
                format!(
                    "Unable to activate constraint with anchors {} and {} because they have no common ancestor.  Does \
                     the constraint or its anchors reference items in different view hierarchies?  That's illegal.",
                    anchors[0], anchors[1]
                ),
            );
        }
        parent => hold(parent, rule),
    }
}

pub(super) fn deactivate(rule: Id) {
    let view = if rule == 0 { 0 } else { holder(rule) };
    if view == 0 {
        return;
    }
    property_set(rule, HOLDER, 0);
    view_state_raw(view).automatic.rules.retain(|&held| held != rule);
    layout_changed(view);
    counted::release(rule);
}

// ----- Marking trees as changed -----

/// Reports whether `view` or any descendant uses Auto Layout rules.
pub(in crate::apple::screens) fn has_rules_in_subtree(view: Id) -> bool {
    fn walk(view: Id, depth: usize) -> bool {
        if view == 0 || depth > MOST_PARENTS {
            return false;
        }
        let state = view_state(view);
        if !state.automatic.rules.is_empty() || (depth > 0 && state.automatic.placed_by_rules) {
            return true;
        }
        state.subviews.iter().any(|&child| walk(child, depth + 1))
    }
    walk(view, 0)
}

/// Has the tree around `view` worked out again before the next layout.
pub(in crate::apple::screens) fn layout_changed(view: Id) {
    IN_USE.store(true, Ordering::Relaxed);
    let top = top_of(view);
    if top != 0 {
        view_state_raw(top).automatic.stale = true;
        layout_wanted();
    }
}

pub(super) fn rule_changed(rule: Id) {
    match holder(rule) {
        0 => {}
        view => layout_changed(view),
    }
}

/// Lets rules place `view` from now on, as `UIStackView` does with the views it arranges.
pub(in crate::apple::screens) fn place_by_rules(view: Id) {
    let notes = &mut view_state_raw(view).automatic;
    if !notes.placed_by_rules {
        notes.placed_by_rules = true;
        layout_changed(view);
    }
}

/// Hears that what `view` shows changed, and with it perhaps its intrinsic size, insets, or baseline.
pub(crate) fn own_size_changed(view: Id) {
    if in_use() {
        let notes = &view_state(view).automatic;
        if notes.placed_by_rules || notes.frame_counts {
            layout_changed(view);
        }
    }
    crate::apple::screens::tables::note_invalidation(view, true);
}

/// Hears that `view` has a new frame that `super::passes` did not set.
pub(crate) fn geometry_changed(view: Id) {
    super::margins::view_geometry_changed(view);
    if !in_use() {
        return;
    }
    let state = view_state(view);
    let notes = &state.automatic;
    if !notes.placed_by_rules {
        if notes.frame_counts {
            layout_changed(view);
        }
    } else if !notes.moving && !super::passes::is_in_place(view) {
        // Moved by hand: the next layout puts it back.
        match state.superview {
            0 => layout_changed(view),
            parent => {
                runtime::send(parent, "setNeedsLayout", &[]);
            }
        }
    }
}

/// Hears that the scroll view `view` was scrolled.
pub(crate) fn offset_changed(view: Id) {
    if in_use() && view_state(view).automatic.offset_counts {
        layout_changed(view);
    }
}

/// Hears that `view` has a new superview.
pub(crate) fn joined(view: Id) {
    super::margins::view_joined(view);
    /// The method name `updateConstraints`, and what `UIView` itself does for it.
    static PLAIN: OnceLock<(Sel, Option<usize>)> = OnceLock::new();
    let (update, plain) = *PLAIN.get_or_init(|| {
        let update = runtime::sel("updateConstraints");
        let class = runtime::class_named("UIView");
        (update, runtime::lock().lookup(class, update))
    });
    // A view that makes its rules in `-updateConstraints` needs it called to have any.
    if in_use() || runtime::imp_for(view, update) != plain {
        layout_changed(view);
    }
}

/// Hears that `view` is about to leave its superview: rules between its tree and the rest go.
pub(crate) fn leaving(view: Id) {
    if !in_use() {
        return;
    }
    let inside = |item: Id| line_of(view_of(item)).any(|parent| parent == view);
    for parent in line_of(view_state(view).superview) {
        for rule in view_state(parent).automatic.rules.clone() {
            let (first, second) = rules::items(rule);
            if inside(first) || (second != 0 && inside(second)) {
                deactivate(rule);
            }
        }
    }
    layout_changed(view_state(view).superview);
}

/// Hears that `view` ends: its rules go, and nothing leads to it any more.
pub(crate) fn ended(view: Id) {
    if !in_use() {
        return;
    }
    if view_state(view).superview != 0 {
        leaving(view);
    }
    for rule in std::mem::take(&mut view_state_raw(view).automatic.rules) {
        property_set(rule, HOLDER, 0);
        rules::forget_item(rule, view);
        counted::release(rule);
    }
    super::guides::forget_owner(view);
    super::anchors::forget_item(view);
}

// ----- Methods of UIView -----

extern "C" fn translates_autoresizing(this: Id, _: Sel) -> bool {
    !view_state(this).automatic.placed_by_rules
}

extern "C" fn set_translates_autoresizing(this: Id, _: Sel, translates: u8) {
    if translates == 0 {
        place_by_rules(this);
    } else if view_state(this).automatic.placed_by_rules {
        let notes = &mut view_state_raw(this).automatic;
        notes.placed_by_rules = false;
        notes.place = None;
        layout_changed(this);
    }
}

extern "C" fn rules_held(this: Id, _: Sel) -> Id {
    collections::array_from(&view_state(this).automatic.rules)
}

extern "C" fn add_rule(this: Id, _: Sel, rule: Id) {
    if rule == 0 || holder(rule) == this {
        return;
    }
    let (first, second) = rules::items(rule);
    let shared = shared_parent(first, second);
    if shared == 0 || !line_of(shared).any(|view| view == this) {
        let text = string::get(runtime::send(rule, "description", &[]));
        collections::raise_named(
            "NSGenericException",
            format!(
                "Unable to install constraint on view.  Does the constraint reference something from outside the \
                 subtree of the view?  That's illegal. constraint:{text} view:{}",
                string::get(runtime::send(this, "description", &[]))
            ),
        );
        return;
    }
    hold(this, rule);
}

extern "C" fn add_rules(this: Id, selector: Sel, list: Id) {
    for rule in collections::array_items(list) {
        add_rule(this, selector, rule);
    }
}

extern "C" fn remove_rule(this: Id, _: Sel, rule: Id) {
    if rule != 0 && holder(rule) == this {
        deactivate(rule);
    }
}

extern "C" fn remove_rules(this: Id, selector: Sel, list: Id) {
    for rule in collections::array_items(list) {
        remove_rule(this, selector, rule);
    }
}

/// The rules that name `this`, held by it or by a view around it.
extern "C" fn rules_about(this: Id, _: Sel, vertical: isize) -> Id {
    let about = |rule: Id| {
        let told = rules::read(rule);
        let along = |attribute| super::places::axis_of(attribute) == usize::from(vertical != 0);
        [told.ends.first, told.ends.second]
            .iter()
            .any(|&(item, attribute)| item == this && along(attribute))
    };
    let mut list: Vec<Id> = line_of(this)
        .flat_map(|view| view_state(view).automatic.rules.clone())
        .collect();
    list.retain(|&rule| about(rule));
    collections::array_from(&list)
}

extern "C" fn needs_update(this: Id, _: Sel) -> bool {
    view_state(this).automatic.wants_update
}

extern "C" fn set_needs_update(this: Id, _: Sel) {
    view_state_raw(this).automatic.wants_update = true;
    layout_changed(this);
}

extern "C" fn update_if_needed(this: Id, _: Sel) {
    super::passes::update_rules(this, 0);
}
