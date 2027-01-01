//! Sublayer hierarchy management, view/layer interleaving, and presentation layer snapshots.
//!
//! Used by `super::register`, `super::{geometry, timing}`, `graphics::pictures`, and
//! `graphics::drawing::render`. Uses `super::{appearance, geometry, state}`, `super::super::{animation,
//! drawing}`, `crate::apple::core_data::collections`, `crate::apple::shared::{object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::apple::screens::views`.
//!
//! Main parts, in order: traversal limit constant, `Child` enum, public hierarchy queries (`parent_of`,
//! `children`, `view_children`, `shown`), `register`, private attach/detach helpers, and Objective-C
//! hierarchy and presentation-layer methods.

use super::super::{animation, drawing};
use super::appearance::hidden;
use super::geometry::bounds;
use super::state::{anchor, is_kind, read, sublayers_of, view_of, with, z_position};
use crate::apple::core_data::collections;
use crate::apple::screens::views::{view_state, view_state_mut};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::doors::graphics::detach as detach_view;

const MAX_TREE_DEPTH: usize = 256;

/// Something drawn inside a layer: a subview (via its layer) or a standalone sublayer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Child {
    View(Id),
    Layer(Id),
}

/// Returns the superlayer of `layer` (for a view's layer, its superview's layer or attached parent).
pub fn parent_of(layer: Id) -> Id {
    match view_of(layer) {
        0 => read(layer, |state| state.superlayer),
        view => match view_state(view).superview {
            0 => read(layer, |state| state.superlayer),
            parent => view_state(parent).layer,
        },
    }
}

/// Lists what is drawn inside `layer` from back to front before `zPosition` sorting.
///
/// For a view's layer this merges subviews with standalone sublayers at the positions where the app
/// inserted them, matching Apple's unified sublayer list.
pub fn children(layer: Id) -> Vec<Child> {
    match view_of(layer) {
        0 => sublayers_of(layer).into_iter().filter_map(child_of).collect(),
        view => view_children(view, layer),
    }
}

/// Lists the interleaved subviews and standalone sublayers of `view`'s `layer`.
pub fn view_children(view: Id, layer: Id) -> Vec<Child> {
    let own = sublayers_of(layer);
    let above: Vec<Id> = own
        .iter()
        .map(|&sublayer| read(sublayer, |state| state.above))
        .collect();
    let mut placed = vec![false; own.len()];
    let mut output = Vec::new();
    let mut put_above = |subview: Id, output: &mut Vec<Child>| {
        for (i, &sublayer) in own.iter().enumerate() {
            if above[i] == subview && !placed[i] {
                placed[i] = true;
                output.extend(child_of(sublayer));
            }
        }
    };
    put_above(0, &mut output);
    for subview in view_state(view).subviews.clone() {
        output.push(Child::View(subview));
        put_above(subview, &mut output);
    }
    // Layers anchored above a removed subview sit on top because their old slot is gone.
    output.extend(
        own.iter()
            .zip(&placed)
            .filter(|(_, &is_placed)| !is_placed)
            .filter_map(|(&sublayer, _)| child_of(sublayer)),
    );
    output
}

/// Reports whether `layer` is attached to an on-screen window tree.
pub fn shown(layer: Id) -> bool {
    let mut current = layer;
    for _ in 0..MAX_TREE_DEPTH {
        let parent = parent_of(current);
        if parent == 0 {
            return is_kind(view_of(current), "UIWindow");
        }
        current = parent;
    }
    false
}

/// Registers `CALayer`'s `+layer`, hierarchy, and presentation/model layer Objective-C methods.
pub(super) fn register(layer: Class) {
    class_methods(layer, &[("layer", layer_class_layer as usize)]);
    methods(
        layer,
        &[
            ("presentationLayer", layer_presentation as usize),
            ("modelLayer", layer_model as usize),
            ("superlayer", layer_superlayer as usize),
            ("sublayers", layer_sublayers as usize),
            ("setSublayers:", layer_set_sublayers as usize),
            ("addSublayer:", layer_add_sublayer as usize),
            ("insertSublayer:atIndex:", layer_insert_at as usize),
            ("insertSublayer:above:", layer_insert_above as usize),
            ("insertSublayer:below:", layer_insert_below as usize),
            ("replaceSublayer:with:", layer_replace_sublayer as usize),
            ("removeFromSuperlayer", layer_remove_from_superlayer as usize),
        ],
    );
}

/// Converts a sublayer into a drawable `Child`, treating a detached view's layer as its view.
fn child_of(layer: Id) -> Option<Child> {
    match view_of(layer) {
        0 => Some(Child::Layer(layer)),
        view if view_state(view).superview == 0 => Some(Child::View(view)),
        _ => None,
    }
}

fn detach(layer: Id) {
    let parent = read(layer, |state| state.superlayer);
    if parent != 0 {
        with(parent, |state| state.sublayers.retain(|&sublayer| sublayer != layer));
        with(layer, |state| state.superlayer = 0);
    }
    crate::apple::graphics::metal::layer_frames::forget_layer(layer);
    crate::apple::graphics::metal::wake_layer_waiters(layer);
}

/// Resolves the subview anchor and own-sublayer insertion slot for `index` in `parent`'s full child list.
fn place_at(parent: Id, index: usize) -> (Id, usize) {
    let order = children(parent);
    let own = sublayers_of(parent);
    match order.get(index.min(order.len()).wrapping_sub(1)) {
        None => (0, 0),
        Some(&Child::View(subview)) => (
            subview,
            own.iter()
                .position(|&sublayer| read(sublayer, |state| state.above) == subview)
                .unwrap_or(own.len()),
        ),
        Some(&Child::Layer(before)) => (
            read(before, |state| state.above),
            own.iter()
                .position(|&sublayer| sublayer == before)
                .map_or(own.len(), |i| i + 1),
        ),
    }
}

/// Finds `sibling`'s index in `parent`'s unified child list (matching either a standalone layer or view layer).
fn index_of(parent: Id, sibling: Id) -> Option<usize> {
    let view = view_of(sibling);
    children(parent)
        .iter()
        .position(|&child| child == Child::Layer(sibling) || (view != 0 && child == Child::View(view)))
}

/// Inserts `layer` into `parent` at `index` in its unified child list (`None` appends on top).
fn attach(parent: Id, layer: Id, index: Option<usize>) {
    if parent == 0 || layer == 0 || parent == layer {
        return;
    }
    // The layer retains its sublayers, matching Apple.
    runtime::send(layer, "retain", &[]);
    // Moving a view's layer detaches the view from its previous superview unless re-ordered within it.
    if let view @ 1.. = view_of(layer) {
        let superview = view_state(view).superview;
        if superview != 0 && view_of(parent) == superview {
            let subviews = &mut view_state_mut(superview).subviews;
            subviews.retain(|&subview| subview != view);
            let slot = index.map_or(subviews.len(), |i| i.min(subviews.len()));
            subviews.insert(slot, view);
            runtime::send(layer, "release", &[]);
            return;
        }
        detach_view(view);
    }
    let previous = read(layer, |state| state.superlayer);
    detach(layer);
    let (above, slot) = match index {
        Some(i) => place_at(parent, i),
        None => (
            view_state_of_layer(parent)
                .and_then(|subviews| subviews.last().copied())
                .unwrap_or(0),
            usize::MAX,
        ),
    };
    with(parent, |state| {
        let clamped = slot.min(state.sublayers.len());
        state.sublayers.insert(clamped, layer);
    });
    with(layer, |state| (state.superlayer, state.above) = (parent, above));
    if previous != 0 {
        runtime::send(layer, "release", &[]);
    }
}

/// Returns a copy of `layer`'s backing view's subviews, or `None` for a standalone layer.
fn view_state_of_layer(layer: Id) -> Option<Vec<Id>> {
    match view_of(layer) {
        0 => None,
        view => Some(view_state(view).subviews.clone()),
    }
}

pub(super) extern "C" fn layer_class_layer(class: Class, _: Sel) -> Id {
    runtime::send(runtime::send(class, "alloc", &[]), "init", &[])
}

/// `-presentationLayer`: builds a snapshot layer carrying currently animated values over the model.
extern "C" fn layer_presentation(this: Id, _: Sel) -> Id {
    let presented = animation::presented(this, animation::model_of(this));
    let class = lock().class_of(this);
    let copy = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let (size, anchor_point, z, is_hidden) = (
        presented.bounds.unwrap_or_else(|| bounds(this)),
        anchor(this),
        z_position(this),
        hidden(this),
    );
    with(copy, |state| {
        (state.bounds, state.anchor, state.z, state.position, state.transform) =
            (size, anchor_point, z, presented.position, presented.transform);
    });
    property_set(copy, "opacity", presented.opacity.to_bits());
    property_set(copy, "hidden", is_hidden as u64);
    if let Some(color) = presented.background {
        property_set_object(copy, "backgroundColor", drawing::make_color(color));
    }
    copy
}

extern "C" fn layer_model(this: Id, _: Sel) -> Id {
    this
}

pub(super) extern "C" fn layer_superlayer(this: Id, _: Sel) -> Id {
    parent_of(this)
}

pub(super) extern "C" fn layer_sublayers(this: Id, _: Sel) -> Id {
    let list = sublayers_of(this);
    if list.is_empty() {
        0
    } else {
        collections::array_from(&list)
    }
}

extern "C" fn layer_set_sublayers(this: Id, _: Sel, list: Id) {
    for previous in sublayers_of(this) {
        detach(previous);
        runtime::send(previous, "release", &[]);
    }
    let items = if list == 0 {
        Vec::new()
    } else {
        collections::array_items(list)
    };
    for layer in items {
        attach(this, layer, None);
    }
}

pub(super) extern "C" fn layer_add_sublayer(this: Id, _: Sel, layer: Id) {
    attach(this, layer, None);
}

extern "C" fn layer_insert_at(this: Id, _: Sel, layer: Id, index: u32) {
    attach(this, layer, Some(index as usize));
}

pub(super) extern "C" fn layer_insert_above(this: Id, _: Sel, layer: Id, sibling: Id) {
    let slot = index_of(this, sibling).map(|i| i + 1);
    attach(this, layer, slot);
}

pub(super) extern "C" fn layer_insert_below(this: Id, _: Sel, layer: Id, sibling: Id) {
    let slot = index_of(this, sibling);
    attach(this, layer, slot);
}

pub(super) extern "C" fn layer_replace_sublayer(this: Id, _: Sel, old: Id, new: Id) {
    if !sublayers_of(this).contains(&old) {
        return;
    }
    let slot = index_of(this, old);
    detach(old);
    attach(this, new, slot);
    runtime::send(old, "release", &[]);
}

/// Detaches the layer from its superlayer (and detaches its backing view from its superview).
pub(super) extern "C" fn layer_remove_from_superlayer(this: Id, _: Sel) {
    if let view @ 1.. = view_of(this) {
        detach_view(view);
    }
    if read(this, |state| state.superlayer) != 0 {
        detach(this);
        runtime::send(this, "release", &[]);
    }
}
