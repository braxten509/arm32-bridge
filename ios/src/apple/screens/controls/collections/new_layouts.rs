//! Changing a collection view's layout for another, at once, animated, or as far as a finger has moved.
//!
//! Used by `super::register`. Uses `super::{attributes, calls, layout, showing, state, view}`, `views::animate_here`,
//! `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, taking another layout, a layout between two, and following a finger.

use std::collections::HashSet;

use super::attributes::{self, element_of, frame_of};
use super::calls::{bounds_of, tell, with_rect};
use super::state::{view_for, with};
use super::view::{delegate_of, layout_of, point_from_delegate, put_layout};
use super::{layout, showing, Element};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::clamp_content_offset;
use crate::apple::screens::controls::helpers::{get_float, get_id, set_float};
use crate::apple::screens::views::{animate_here, may_animate};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::Strong;
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

const SECONDS: f64 = 0.3;
const BETWEEN: &str = "UICollectionViewTransitionLayout";
const PROGRESS: &str = "transitionProgress";
const DONE: &str = "transitionDone";

pub(super) fn register() {
    methods(
        runtime::class_named("UICollectionView"),
        &[
            ("setCollectionViewLayout:", set as usize),
            ("setCollectionViewLayout:animated:", set_animated as usize),
            ("setCollectionViewLayout:animated:completion:", set_and_tell as usize),
            (
                "startInteractiveTransitionToCollectionViewLayout:completion:",
                start as usize,
            ),
            ("finishInteractiveTransition", finish as usize),
            ("cancelInteractiveTransition", cancel as usize),
        ],
    );
    describe(&[Described {
        name: BETWEEN,
        parent: "UICollectionViewLayout",
        properties: &[("currentLayout", Strong), ("nextLayout", Strong)],
        ..BARE
    }]);
    methods(
        runtime::class_named(BETWEEN),
        &[
            ("initWithCurrentLayout:nextLayout:", between as usize),
            (PROGRESS, progress as usize),
            ("setTransitionProgress:", set_progress as usize),
            ("updateValue:forAnimatedKey:", put_value as usize),
            ("valueForAnimatedKey:", value as usize),
            ("prepareLayout", prepare_both as usize),
            ("collectionViewContentSize", size_between as usize),
            ("layoutAttributesForElementsInRect:", attributes_in as usize),
            ("layoutAttributesForItemAtIndexPath:", attributes_for_item as usize),
        ],
    );
}

// ----- Taking another layout -----

extern "C" fn set(this: Id, _: Sel, layout: Id) {
    take(this, layout, false, None);
}

extern "C" fn set_animated(this: Id, _: Sel, layout: Id, animated: bool) {
    take(this, layout, animated, None);
}

extern "C" fn set_and_tell(this: Id, _: Sel, layout: Id, animated: bool, done: usize) {
    let done = (done != 0).then(|| mach::block_copy(done as *mut _) as usize);
    let tell = done.map(|block| -> Box<dyn FnOnce(bool) + Send> {
        Box::new(move |finished| {
            let call: extern "C" fn(usize, bool) =
                unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
            call(block, finished);
            mach::block_release(block as *mut _);
        })
    });
    take(this, layout, animated, tell);
}

/// Tells every view on screen that the layout changes, before or after.
fn tell_views(this: Id, message: &str, old: Id, new: Id) {
    for shown in with(this, |state| state.shown.clone()) {
        if runtime::responds(shown.view, message) {
            runtime::send(shown.view, message, &[old, new]);
        }
    }
}

fn take(this: Id, new: Id, animated: bool, done: Option<Box<dyn FnOnce(bool) + Send>>) {
    let old = layout_of(this);
    if new == 0 || new == old {
        if let Some(done) = done {
            layout::soon(move || done(true));
        }
        return;
    }
    let was_shown = with(this, |state| state.prepared && !state.shown.is_empty());
    counted::autorelease(counted::retain(old));
    showing::forget_kept(this);
    put_layout(this, new);
    if !was_shown {
        layout::invalidate_all(new);
        if let Some(done) = done {
            layout::soon(move || done(true));
        }
        return;
    }
    // The old one still has to answer where things were.
    property_set(old, layout::VIEW, this as u64);
    layout::invalidate_all(new);
    runtime::send(old, "prepareForTransitionToLayout:", &[new]);
    runtime::send(new, "prepareForTransitionFromLayout:", &[old]);
    showing::settle(this);
    tell_views(this, "willTransitionFromLayout:toLayout:", old, new);
    let mut target = bounds_of(this);
    let offset = clamp_content_offset(this, target.origin);
    let message = "collectionView:targetContentOffsetForProposedContentOffset:";
    target.origin = point_from_delegate(this, message, offset);
    let wanted = showing::wanted_in(this, target);
    let shows: HashSet<Element> = wanted.iter().map(|(element, _)| element.clone()).collect();
    for (element, attributes) in &wanted {
        if view_for(this, element) == 0 {
            let first = one_of(old, element);
            showing::bring(this, element, if first == 0 { *attributes } else { first });
        }
    }
    let others: Vec<Element> = with(this, |state| {
        let shown = state.shown.iter().map(|shown| shown.element.clone());
        shown.filter(|element| !shows.contains(element)).collect()
    });
    let work = || {
        send_struct(this, "setContentOffset:", target.origin);
        for (element, attributes) in &wanted {
            showing::renew(this, element, *attributes);
        }
        for element in &others {
            let place = showing::attributes_for(this, element);
            if place != 0 {
                showing::renew(this, element, place);
            }
        }
        runtime::send(old, "finalizeLayoutTransition", &[]);
        runtime::send(new, "finalizeLayoutTransition", &[]);
    };
    counted::retain(this);
    let (old_kept, new_kept) = (counted::retain(old), counted::retain(new));
    let end: Box<dyn FnOnce(bool) + Send> = Box::new(move |finished| {
        if get_id(old_kept, layout::VIEW) == this && layout_of(this) != old_kept {
            property_set(old_kept, layout::VIEW, 0);
        }
        tell_views(this, "didTransitionFromLayout:toLayout:", old_kept, new_kept);
        runtime::send(this, "setNeedsLayout", &[]);
        if let Some(done) = done {
            done(finished);
        }
        for object in [old_kept, new_kept, this] {
            counted::release(object);
        }
    });
    if animated && may_animate() {
        animate_here(SECONDS, None, work, Some(end));
    } else {
        work();
        end(true);
    }
}

/// What a layout answers for one element.
fn one_of(layout: Id, element: &Element) -> Id {
    let path = super::calls::path_id(&element.path);
    match element.category {
        super::Category::Cell => runtime::send(layout, "layoutAttributesForItemAtIndexPath:", &[path]),
        super::Category::Supplementary => runtime::send(
            layout,
            "layoutAttributesForSupplementaryViewOfKind:atIndexPath:",
            &[crate::apple::core_data::string::hand_out(&element.kind), path],
        ),
        super::Category::Decoration => 0,
    }
}

// ----- A layout between two -----

extern "C" fn between(this: Id, _: Sel, now: Id, next: Id) -> Id {
    property_set_object(this, "currentLayout", now);
    property_set_object(this, "nextLayout", next);
    this
}

fn both(this: Id) -> (Id, Id) {
    (get_id(this, "currentLayout"), get_id(this, "nextLayout"))
}

extern "C" fn progress(this: Id, _: Sel) -> f64 {
    get_float(this, PROGRESS, 0.0)
}

extern "C" fn set_progress(this: Id, _: Sel, value: f64) {
    set_float(this, PROGRESS, value);
    runtime::send(this, "invalidateLayout", &[]);
}

/// A game's own numbers that go from one layout to the other.
fn values(this: Id) -> Id {
    if get_id(this, "animatedValues") == 0 {
        let made = runtime::send(runtime::class_named("NSMutableDictionary"), "dictionary", &[]);
        property_set_object(this, "animatedValues", made);
    }
    get_id(this, "animatedValues")
}

extern "C" fn put_value(this: Id, _: Sel, value: f64, key: Id) {
    let class = runtime::class_named("NSNumber");
    let made = super::calls::method::<extern "C" fn(Id, Sel, f64) -> Id>(class, "numberWithDouble:");
    if let (Some((make, selector)), true) = (made, key != 0) {
        runtime::send(values(this), "setObject:forKey:", &[make(class, selector, value), key]);
    }
}

extern "C" fn value(this: Id, _: Sel, key: Id) -> f64 {
    match runtime::send(values(this), "objectForKey:", &[key]) {
        0 => 0.0,
        number => ask(number, "doubleValue"),
    }
}

extern "C" fn prepare_both(this: Id, _: Sel) {
    let view = property_get(this, layout::VIEW).unwrap_or(0);
    let (now, next) = both(this);
    for layout in [now, next] {
        property_set(layout, layout::VIEW, view);
        runtime::send(layout, "prepareLayout", &[]);
    }
}

fn mix(first: f64, second: f64, part: f64) -> f64 {
    first + (second - first) * part
}

extern "C" fn size_between(this: Id, _: Sel) -> Size {
    let (now, next) = both(this);
    let (first, second): (Size, Size) = (
        ask(now, "collectionViewContentSize"),
        ask(next, "collectionViewContentSize"),
    );
    let part = progress(this, 0);
    Size {
        width: mix(first.width, second.width, part),
        height: mix(first.height, second.height, part),
    }
}

/// Attributes on the way from one place to the other; those of the one that exists if there is only one.
fn mixed(this: Id, element: &Element) -> Id {
    let (now, next) = both(this);
    let (first, second) = (one_of(now, element), one_of(next, element));
    if first == 0 || second == 0 {
        return first.max(second);
    }
    let part = progress(this, 0);
    let (from, to) = (frame_of(first), frame_of(second));
    let made = attributes::copied(first, None, false);
    let frame = Rect {
        origin: Point {
            x: mix(from.origin.x, to.origin.x, part),
            y: mix(from.origin.y, to.origin.y, part),
        },
        size: Size {
            width: mix(from.size.width, to.size.width, part),
            height: mix(from.size.height, to.size.height, part),
        },
    };
    attributes::put_frame(made, frame);
    let alpha = mix(ask(first, "alpha"), ask(second, "alpha"), part);
    send_struct(made, "setAlpha:", alpha);
    made
}

extern "C" fn attributes_in(this: Id, _: Sel, rect: Rect) -> Id {
    let (now, next) = both(this);
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for layout in [now, next] {
        let list = with_rect(layout, "layoutAttributesForElementsInRect:", rect);
        if list == 0 {
            continue;
        }
        for attributes in collections::array_items(list) {
            let element = element_of(attributes);
            if seen.insert(element.clone()) {
                let mixed = mixed(this, &element);
                found.push(if mixed == 0 { attributes } else { mixed });
            }
        }
    }
    collections::array_autoreleased(&found)
}

extern "C" fn attributes_for_item(this: Id, _: Sel, path: Id) -> Id {
    let path = super::calls::path_of(path);
    mixed(this, &Element::beside(super::Category::Cell, "", path))
}

// ----- Following a finger -----

/// Shows a layout between the one of now and another; the program moves it along by its progress.
extern "C" fn start(this: Id, _: Sel, next: Id, done: usize) -> Id {
    let now = layout_of(this);
    let message = "collectionView:transitionLayoutForOldLayout:newLayout:";
    let middle = match tell(delegate_of(this), message, &[this, now, next]) {
        Some(middle) if middle != 0 => middle,
        _ => {
            let made = runtime::send(runtime::class_named(BETWEEN), "alloc", &[]);
            let made = runtime::send(made, "initWithCurrentLayout:nextLayout:", &[now, next]);
            counted::autorelease(made)
        }
    };
    if done != 0 {
        let copy = mach::block_copy(done as *mut _);
        property_set_object(middle, DONE, copy as Id);
        mach::block_release(copy);
    }
    take(this, middle, false, None);
    middle
}

/// Ends at one of the two layouts and tells the block given at the start.
fn end(this: Id, completes: bool) {
    let middle = layout_of(this);
    if !runtime::is_kind_of(middle, runtime::class_named(BETWEEN)) {
        return;
    }
    let (now, next) = both(middle);
    let kept = counted::retain(middle);
    let done = Box::new(move |finished: bool| {
        let block = get_id(kept, DONE);
        if block != 0 {
            let call: extern "C" fn(Id, bool, bool) =
                unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
            call(block, completes, finished);
        }
        counted::release(kept);
    });
    take(this, if completes { next } else { now }, true, Some(done));
}

extern "C" fn finish(this: Id, _: Sel) {
    end(this, true);
}

extern "C" fn cancel(this: Id, _: Sel) {
    end(this, false);
}
