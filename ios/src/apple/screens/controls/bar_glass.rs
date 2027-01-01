//! The iOS 26 glass capsules behind the buttons of a navigation bar or toolbar.
//!
//! Used by sibling `bar_layout` (`refresh_bar`) after it has placed the buttons, for apps told the newer
//! looks. Uses `super::{bar_items, helpers, surfaces}`, `graphics::geometry`, `screens::views` and `shared`.
//!
//! A capsule stays on its bar from one layout to the next, so a bar that lays itself out again and again,
//! as under a large title, keeps its glass. Only the bar's own buttons get one, never views the app added.
//!
//! Main parts, in order: the measures, `lay`, and joining buttons that stand side by side.

use super::bar_items::decorations::{Placed, PROMINENT};
use super::helpers::{frame_of, get_flag, new_view_named};
use super::surfaces::glass;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

const CAPSULE_HEIGHT: f64 = 44.0;
/// How far a capsule reaches past its buttons at each end.
const CAPSULE_END: f64 = 4.0;
/// Buttons closer than this share one capsule.
const SHARED_GAP: f64 = 14.0;
/// On a capsule: the item of its first button, 0 for the back button.
const BEHIND: &str = "barCapsule";

/// The buttons one capsule stands behind.
struct Group {
    around: Rect,
    item: Id,
    first: Id,
    joins: bool,
}

/// Puts one capsule behind each group of neighbouring buttons in `placed`, and takes the others away.
pub(super) fn lay(bar: Id, placed: &[Placed]) {
    let mut spare: Vec<Id> = view_state(bar)
        .subviews
        .iter()
        .copied()
        .filter(|&view| property_get(view, BEHIND).is_some())
        .collect();
    for group in groups(placed) {
        let known = spare
            .iter()
            .position(|&capsule| property_get(capsule, BEHIND) == Some(group.item as u64));
        let capsule = known.map(|index| spare.swap_remove(index));
        lay_capsule(bar, capsule, &group);
    }
    for capsule in spare {
        glass::remove(capsule);
        runtime::send(capsule, "removeFromSuperview", &[]);
    }
}

/// The buttons that get glass, joined where they stand side by side, from the left.
fn groups(placed: &[Placed]) -> Vec<Group> {
    let flag = |item: Id, name: &'static str, otherwise: bool| item != 0 && get_flag(item, name, otherwise);
    // A prominent button is filled with its tint instead.
    let prominent = |item: Id| item != 0 && property_get(item, "style") == Some(PROMINENT);
    let mut shown: Vec<Group> = placed
        .iter()
        .filter(|one| !prominent(one.item) && !flag(one.item, "hidesSharedBackground", false))
        .map(|one| Group {
            around: frame_of(one.view),
            item: one.item,
            first: one.view,
            joins: one.item == 0 || get_flag(one.item, "sharesBackground", true),
        })
        .filter(|group| group.around.size.width > 0.0)
        .collect();
    shown.sort_by(|left, right| left.around.origin.x.total_cmp(&right.around.origin.x));
    let mut groups: Vec<Group> = Vec::new();
    for next in shown {
        match groups.last_mut() {
            Some(group) if group.joins && next.joins && next.around.origin.x - end_of(group.around) < SHARED_GAP => {
                group.around.size.width = end_of(group.around).max(end_of(next.around)) - group.around.origin.x;
            }
            _ => groups.push(next),
        }
    }
    groups
}

fn end_of(frame: Rect) -> f64 {
    frame.origin.x + frame.size.width
}

fn lay_capsule(bar: Id, known: Option<Id>, group: &Group) {
    let around = group.around;
    let bar_width = frame_of(bar).size.width;
    let width = (around.size.width + 2.0 * CAPSULE_END).max(CAPSULE_HEIGHT);
    let middle_x = around.origin.x + around.size.width / 2.0;
    let middle_y = around.origin.y + around.size.height / 2.0;
    let left = middle_x - width / 2.0;
    let left = if bar_width > 0.0 {
        left.clamp(0.0, (bar_width - width).max(0.0))
    } else {
        left
    };
    let frame = Rect::new(left, middle_y - CAPSULE_HEIGHT / 2.0, width, CAPSULE_HEIGHT);
    let view = known.unwrap_or_else(|| {
        let made = new_view_named("UIVisualEffectView", frame);
        runtime::send(made, "setUserInteractionEnabled:", &[0]);
        property_set(made, BEHIND, group.item as u64);
        made
    });
    glass::fit_panel(view, frame, CAPSULE_HEIGHT / 2.0);
    // Under its button, also when the button has just been put in again.
    runtime::send(bar, "insertSubview:belowSubview:", &[view, group.first]);
    if known.is_none() {
        counted::release(view);
    }
}
