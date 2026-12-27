//! Sections whose groups scroll by themselves, across the direction of the whole view.
//!
//! Used by `super::{register, layout}` and `super::super::showing`. Uses `super::layout`, `controls::helpers`,
//! `shared` and `apple_objects::runtime`.
//!
//! Each such section has a scroll view of its own inside the collection view, which holds its cells. When it moves,
//! the layout answers other places, as if the cells lay in the collection view itself.
//!
//! Main parts, in order: `register`, the scroll views, their places, moving, and where a scroll comes to rest.

use std::collections::HashMap;
use std::sync::Mutex;

use super::layout::{inner_of, runs_down};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::collections::calls::{bounds_of, meets};
use crate::apple::screens::controls::collections::showing;
use crate::apple::screens::controls::helpers::{get_id, new_view, set_frame, view_class};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "_UICollectionViewOrthogonalScrollView";
const OWNER: &str = "orthogonalOwner";
const SECTION: &str = "orthogonalSection";
// `UICollectionLayoutSectionOrthogonalScrollingBehavior`
const TO_GROUP: usize = 2;
const PAGES: usize = 3;
const GROUP_BY_GROUP: usize = 4;
const GROUPS_CENTERED: usize = 5;
/// `UIScrollViewDecelerationRateFast`
const FAST: f64 = 0.99;

/// The scroll view of each section, held.
static SCROLLS: Mutex<Option<HashMap<Id, HashMap<usize, Id>>>> = Mutex::new(None);

pub(super) fn register() {
    let class = view_class(CLASS, "UIScrollView");
    methods(
        class,
        &[
            ("setBounds:", set_bounds as usize),
            (
                "scrollViewWillEndDragging:withVelocity:targetContentOffset:",
                will_end as usize,
            ),
        ],
    );
}

fn scrolls_of(view: Id) -> HashMap<usize, Id> {
    let scrolls = SCROLLS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    scrolls
        .as_ref()
        .and_then(|all| all.get(&view).cloned())
        .unwrap_or_default()
}

/// How far each section of a view was scrolled by itself.
pub(super) fn offsets(view: Id) -> HashMap<usize, Point> {
    let scrolls = scrolls_of(view).into_iter();
    scrolls
        .map(|(section, scroll)| (section, bounds_of(scroll).origin))
        .collect()
}

// ----- The scroll views -----

/// The view that holds the cells of a section which scrolls by itself, and how its coordinates differ.
pub(in crate::apple::screens::controls::collections) struct Room {
    pub(in crate::apple::screens::controls::collections) view: Id,
    pub(in crate::apple::screens::controls::collections) shift: Point,
}

fn scroll_for(view: Id, section: usize) -> Id {
    if let Some(&scroll) = scrolls_of(view).get(&section) {
        return scroll;
    }
    let made = new_view(runtime::class_named(CLASS), Rect::default());
    property_set(made, OWNER, view as u64);
    property_set(made, SECTION, section as u64);
    for (message, value) in [
        ("setShowsHorizontalScrollIndicator:", 0),
        ("setShowsVerticalScrollIndicator:", 0),
        ("setClipsToBounds:", 0),
        ("setDelegate:", made),
        // `UIScrollViewContentInsetAdjustmentNever`
        ("setContentInsetAdjustmentBehavior:", 2),
    ] {
        if runtime::responds(made, message) {
            runtime::send(made, message, &[value]);
        }
    }
    let mut scrolls = SCROLLS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let all = scrolls.get_or_insert_with(HashMap::new);
    all.entry(view).or_default().insert(section, made);
    made
}

pub(in crate::apple::screens::controls::collections) fn room_for(view: Id, section: usize) -> Option<Room> {
    let (inner, _, _) = inner_of(get_id(view, "collectionViewLayout"), section)?;
    let scroll = scroll_for(view, section);
    let offset = bounds_of(scroll).origin;
    Some(Room {
        view: scroll,
        shift: Point {
            x: offset.x - inner.frame.origin.x,
            y: offset.y - inner.frame.origin.y,
        },
    })
}

/// Lets go of the scroll views of a collection view that goes away.
pub(in crate::apple::screens::controls::collections) fn forget_view(view: Id) {
    let old = {
        let mut scrolls = SCROLLS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        scrolls.as_mut().and_then(|all| all.remove(&view))
    };
    for scroll in old.into_iter().flat_map(HashMap::into_values) {
        property_set(scroll, OWNER, 0);
        counted::release(scroll);
    }
}

// ----- Their places -----

/// Gives the scroll view of each section that shows its place, and hides the others.
pub(in crate::apple::screens::controls::collections) fn arrange(view: Id, sections: usize) {
    let layout = get_id(view, "collectionViewLayout");
    if !super::is_ours(layout) {
        return;
    }
    let shows = bounds_of(view);
    for section in 0..sections {
        let Some((inner, behavior, _)) = inner_of(layout, section) else {
            continue;
        };
        if !meets(inner.frame, shows) {
            continue;
        }
        let scroll = scroll_for(view, section);
        if runtime::send(scroll, "superview", &[]) != view {
            runtime::send(view, "addSubview:", &[scroll]);
        }
        set_frame(scroll, inner.frame);
        send_struct::<Size>(scroll, "setContentSize:", inner.content);
        let inset = if runs_down(layout) {
            crate::apple::screens::controls::helpers::Insets {
                top: -inner.insets.top,
                left: -inner.insets.left,
                bottom: 0.0,
                right: inner.insets.right,
            }
        } else {
            crate::apple::screens::controls::helpers::Insets {
                top: -inner.insets.top,
                left: -inner.insets.left,
                bottom: inner.insets.bottom,
                right: 0.0,
            }
        };
        send_struct(scroll, "setContentInset:", inset);
        runtime::send(scroll, "setPagingEnabled:", &[usize::from(behavior == PAGES)]);
        if behavior == GROUP_BY_GROUP || behavior == GROUPS_CENTERED {
            send_struct(scroll, "setDecelerationRate:", FAST);
        }
        runtime::send(scroll, "setHidden:", &[0]);
    }
    for (section, scroll) in scrolls_of(view) {
        if inner_of(layout, section).is_none_or(|(inner, ..)| !meets(inner.frame, shows)) {
            runtime::send(scroll, "setHidden:", &[1]);
        }
    }
}

// ----- Moving -----

extern "C" fn set_bounds(this: Id, selector: Sel, bounds: Rect) {
    let before = bounds_of(this).origin;
    let class = runtime::class_named("UIScrollView");
    let up = runtime::lock()
        .lookup(class, selector)
        .expect("UIScrollView setBounds:");
    let up: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(up) };
    up(this, selector, bounds);
    let owner = get_id(this, OWNER);
    if owner != 0 && before != bounds.origin {
        showing::forget_attributes(owner);
        runtime::send(owner, "setNeedsLayout", &[]);
    }
}

// ----- Where a scroll comes to rest -----

/// The group nearest to a place: its start, or its middle when groups rest in the middle.
fn nearest(stops: &[(f64, f64)], place: f64) -> usize {
    let far = |(start, _): &(f64, f64)| (start - place).abs();
    let mut best = 0;
    for (index, stop) in stops.iter().enumerate() {
        if far(stop) < far(&stops[best]) {
            best = index;
        }
    }
    best
}

extern "C" fn will_end(this: Id, _: Sel, _scroll: Id, velocity: Point, target: *mut Point) {
    let owner = get_id(this, OWNER);
    let section = get_id(this, SECTION);
    let layout = get_id(owner, "collectionViewLayout");
    let Some((inner, behavior, _)) = inner_of(layout, section) else {
        return;
    };
    if inner.stops.is_empty() || !matches!(behavior, TO_GROUP | GROUP_BY_GROUP | GROUPS_CENTERED) {
        return;
    }
    let moves_right = runs_down(layout);
    let (now, speed, shown, whole) = match moves_right {
        true => (
            bounds_of(this).origin.x,
            velocity.x,
            inner.frame.size.width,
            inner.content.width,
        ),
        false => (
            bounds_of(this).origin.y,
            velocity.y,
            inner.frame.size.height,
            inner.content.height,
        ),
    };
    let wanted = unsafe {
        if moves_right {
            (*target).x
        } else {
            (*target).y
        }
    };
    // Groups that rest in the middle start this much further left than the view's edge.
    let lead = |index: usize| match behavior {
        GROUPS_CENTERED => (shown - inner.stops[index].1) / 2.0,
        _ => 0.0,
    };
    let last = inner.stops.len() - 1;
    let group = match behavior {
        TO_GROUP => nearest(&inner.stops, wanted),
        _ => {
            let here = nearest(&inner.stops, now + lead(0));
            let ahead = inner.stops[here].0 - lead(here) < now;
            match speed {
                speed if speed > 0.0 => {
                    (here + usize::from(ahead || inner.stops[here].0 - lead(here) == now)).min(last)
                }
                speed if speed < 0.0 => here - usize::from(!ahead && here > 0),
                _ => here,
            }
        }
    };
    let rest = (inner.stops[group].0 - lead(group)).min(whole - shown).max(0.0);
    unsafe {
        if moves_right {
            (*target).x = rest;
        } else {
            (*target).y = rest;
        }
    }
}
