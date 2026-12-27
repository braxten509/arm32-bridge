//! Moving an item of a collection view with a finger.
//!
//! It follows the finger while the others make room, and the data source is told once it is let go.
//!
//! Used by `super::{register, controller, showing, state}`. Uses `super::{attributes, calls, layout, showing, state,
//! updates, view}`, `views::animate_here`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `Moving`, `register`, beginning, following, ending, what a layout answers meanwhile, a long
//! press, and paths of the data source.

use super::attributes;
use super::calls::{allows, bounds_of, method, path_id, path_of, paths_id, tell};
use super::state::{view_for, with};
use super::view::{delegate_of, layout_of, source_of};
use super::{layout, showing, updates, Category, Element};
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::clamp_content_offset;
use crate::apple::screens::controls::drag_and_drop::extra_rows;
use crate::apple::screens::controls::helpers::get_id;
use crate::apple::screens::views::animate_here;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const SECONDS: f64 = 0.25;
/// Above everything a layout places.
const ON_TOP: isize = 10_000;
/// How near to an edge the finger scrolls the content, and by how much each time it moves.
const EDGE: f64 = 40.0;
const STEP: f64 = 8.0;

/// The item that follows a finger: where the data source has it, where it is now, and the finger.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Moving {
    from: Vec<usize>,
    at: Vec<usize>,
    finger: Point,
}

pub(super) fn register() {
    methods(
        runtime::class_named("UICollectionView"),
        &[
            ("beginInteractiveMovementForItemAtIndexPath:", begin as usize),
            ("updateInteractiveMovementTargetPosition:", follow as usize),
            ("endInteractiveMovement", end as usize),
            ("cancelInteractiveMovement", cancel as usize),
            ("_moveItemByPress:", pressed as usize),
            ("presentationIndexPathForDataSourceIndexPath:", shown_path as usize),
            ("dataSourceIndexPathForPresentationIndexPath:", source_path_id as usize),
            (
                "presentationSectionIndexForDataSourceSectionIndex:",
                same_section as usize,
            ),
            (
                "dataSourceSectionIndexForPresentationSectionIndex:",
                same_section as usize,
            ),
            ("performUsingPresentationValues:", run_block as usize),
        ],
    );
    methods(
        runtime::class_named("UICollectionViewLayout"),
        &[
            (
                "targetIndexPathForInteractivelyMovingItem:withPosition:",
                target_path as usize,
            ),
            (
                "layoutAttributesForInteractivelyMovingItemAtIndexPath:withTargetPosition:",
                moving_attributes as usize,
            ),
            (
                "invalidationContextForInteractivelyMovingItems:withTargetPosition:previousIndexPaths:previousPosition:",
                context_while_moving as usize,
            ),
            (
                "invalidationContextForEndingInteractiveMovementOfItemsToFinalIndexPaths:previousIndexPaths:\
                 movementCancelled:",
                context_at_the_end as usize,
            ),
        ],
    );
}

fn moving(this: Id) -> Option<Moving> {
    with(this, |state| state.moving.clone())
}

// ----- Beginning -----

/// Whether an item may be moved: only where the data source can be told.
fn may_move(this: Id, path: &[usize]) -> bool {
    let source = source_of(this);
    let can = source != 0 && runtime::responds(source, "collectionView:moveItemAtIndexPath:toIndexPath:");
    let message = "collectionView:canMoveItemAtIndexPath:";
    can && allows(source, message, &[this, path_id(path)], true)
}

extern "C" fn begin(this: Id, _: Sel, path: Id) -> bool {
    let path = path_of(path);
    let cell = view_for(this, &Element::beside(Category::Cell, "", path.clone()));
    if cell == 0 || moving(this).is_some() || !may_move(this, &path) {
        return false;
    }
    let finger: Point = ask(cell, "center");
    let from = path.clone();
    with(this, |state| state.moving = Some(Moving { from, at: path, finger }));
    show(this);
    true
}

/// Puts the moving cell where the finger is.
fn show(this: Id) {
    let Some(moving) = moving(this) else {
        return;
    };
    let element = Element::beside(Category::Cell, "", moving.at);
    let attributes = showing::attributes_for(this, &element);
    if attributes != 0 && view_for(this, &element) != 0 {
        showing::renew(this, &element, followed(this, &element, attributes));
    }
}

/// The attributes of an element, or for the one that follows a finger those the layout gives it there.
pub(super) fn followed(this: Id, element: &Element, attributes: Id) -> Id {
    match moving(this) {
        Some(moving) if element.category == Category::Cell && moving.at == element.path => {
            let message = "layoutAttributesForInteractivelyMovingItemAtIndexPath:withTargetPosition:";
            let layout = layout_of(this);
            let asked = method::<extern "C" fn(Id, Sel, Id, Point) -> Id>(layout, message);
            asked.map_or(attributes, |(function, selector)| {
                function(layout, selector, path_id(&element.path), moving.finger)
            })
        }
        _ => attributes,
    }
}

// ----- Following -----

extern "C" fn follow(this: Id, _: Sel, finger: Point) {
    let Some(old) = moving(this) else {
        return;
    };
    with(this, |state| {
        if let Some(moving) = &mut state.moving {
            moving.finger = finger;
        }
    });
    let layout = layout_of(this);
    let message = "targetIndexPathForInteractivelyMovingItem:withPosition:";
    let target = method::<extern "C" fn(Id, Sel, Id, Point) -> Id>(layout, message)
        .map_or(0, |(function, selector)| {
            function(layout, selector, path_id(&old.at), finger)
        });
    let target = agreed(this, &old, target);
    if target != old.at && target.len() == 2 {
        let context = "invalidationContextForInteractivelyMovingItems:withTargetPosition:previousIndexPaths:\
                       previousPosition:";
        type Context = extern "C" fn(Id, Sel, Id, Point, Id, Point) -> Id;
        let context = method::<Context>(layout, context).map_or(0, |(function, selector)| {
            let (new, before) = (paths_id([&target]), paths_id([&old.at]));
            function(layout, selector, new, finger, before, old.finger)
        });
        with(this, |state| {
            if let Some(moving) = &mut state.moving {
                moving.at = target.clone();
            }
        });
        updates::move_shown(this, &old.at, &target, context);
    }
    show(this);
    scroll_near_edge(this, finger);
}

/// Where the delegate lets the item go.
fn agreed(this: Id, old: &Moving, target: Id) -> Vec<usize> {
    if target == 0 {
        return old.at.clone();
    }
    let delegate = delegate_of(this);
    let newer = "collectionView:targetIndexPathForMoveOfItemFromOriginalIndexPath:atCurrentIndexPath:\
                 toProposedIndexPath:";
    let older = "collectionView:targetIndexPathForMoveFromItemAtIndexPath:toProposedIndexPath:";
    let (from, at) = (path_id(&old.from), path_id(&old.at));
    let answer =
        tell(delegate, newer, &[this, from, at, target]).or_else(|| tell(delegate, older, &[this, at, target]));
    match answer {
        Some(answer) if answer != 0 => path_of(answer),
        _ => path_of(target),
    }
}

/// Scrolls on while the finger is near the upper or lower edge.
fn scroll_near_edge(this: Id, finger: Point) {
    let bounds = bounds_of(this);
    let (from_top, from_bottom) = (
        finger.y - bounds.origin.y,
        bounds.origin.y + bounds.size.height - finger.y,
    );
    let step = match (from_top < EDGE, from_bottom < EDGE) {
        (true, false) => -STEP,
        (false, true) => STEP,
        _ => return,
    };
    let wanted = Point {
        x: bounds.origin.x,
        y: bounds.origin.y + step,
    };
    let offset = clamp_content_offset(this, wanted);
    if offset != bounds.origin {
        send_struct(this, "setContentOffset:", offset);
    }
}

// ----- Ending -----

extern "C" fn end(this: Id, _: Sel) {
    finish(this, false);
}

extern "C" fn cancel(this: Id, _: Sel) {
    finish(this, true);
}

fn finish(this: Id, cancelled: bool) {
    let Some(moving) = with(this, |state| state.moving.take()) else {
        return;
    };
    let layout = layout_of(this);
    let last = if cancelled { &moving.from } else { &moving.at };
    let message = "invalidationContextForEndingInteractiveMovementOfItemsToFinalIndexPaths:previousIndexPaths:\
                   movementCancelled:";
    let arguments = [paths_id([last]), paths_id([&moving.at]), usize::from(cancelled)];
    let context = runtime::send(layout, message, &arguments);
    if cancelled && moving.at != moving.from {
        updates::move_shown(this, &moving.at, &moving.from, context);
    } else if !cancelled && moving.at != moving.from {
        let message = "collectionView:moveItemAtIndexPath:toIndexPath:";
        let arguments = [this, path_id(&moving.from), path_id(&moving.at)];
        tell(source_of(this), message, &arguments);
    }
    // The cell settles at its place.
    let element = Element::beside(Category::Cell, "", last.clone());
    let attributes = showing::attributes_for(this, &element);
    if attributes != 0 {
        animate_here(SECONDS, None, || showing::renew(this, &element, attributes), None);
    }
}

// ----- What a layout answers meanwhile -----

/// The place of the item under the finger, or where the moving one is already.
extern "C" fn target_path(this: Id, _: Sel, before: Id, finger: Point) -> Id {
    let view = get_id(this, layout::VIEW);
    match showing::item_at(view, finger) {
        Some(path) if view != 0 => path_id(&path),
        _ => before,
    }
}

extern "C" fn moving_attributes(this: Id, _: Sel, path: Id, finger: Point) -> Id {
    let view = get_id(this, layout::VIEW);
    let element = Element::beside(Category::Cell, "", path_of(path));
    let made = attributes::copied(showing::attributes_for(view, &element), None, false);
    if made != 0 {
        send_struct(made, "setCenter:", finger);
        attributes::put_depth(made, ON_TOP);
    }
    made
}

fn put_paths(context: Id, new: Id, before: Id) {
    property_set_object(context, "targetIndexPathsForInteractivelyMovingItems", new);
    property_set_object(context, "previousIndexPathsForInteractivelyMovingItems", before);
}

extern "C" fn context_while_moving(this: Id, _: Sel, new: Id, finger: Point, before: Id, _was: Point) -> Id {
    let context = layout::new_context(this);
    put_paths(context, new, before);
    property_set(context, "interactiveMovementTarget", finger.x.to_bits());
    property_set(context, "interactiveMovementTarget.y", finger.y.to_bits());
    context
}

extern "C" fn context_at_the_end(this: Id, _: Sel, new: Id, before: Id, _cancelled: bool) -> Id {
    let context = layout::new_context(this);
    put_paths(context, new, before);
    context
}

// ----- A long press -----

/// A recognizer on the view that picks up the item under a finger that rests.
pub(super) fn press_recognizer(view: Id) -> Id {
    let recognizer = runtime::send(runtime::class_named("UILongPressGestureRecognizer"), "alloc", &[]);
    let action = runtime::sel("_moveItemByPress:");
    let recognizer = runtime::send(recognizer, "initWithTarget:action:", &[view, action]);
    runtime::send(view, "addGestureRecognizer:", &[recognizer]);
    counted::autorelease(recognizer)
}

extern "C" fn pressed(this: Id, selector: Sel, recognizer: Id) {
    const BEGAN: usize = 1;
    const CHANGED: usize = 2;
    const ENDED: usize = 3;
    let place = method::<extern "C" fn(Id, Sel, Id) -> Point>(recognizer, "locationInView:")
        .map_or(Point::default(), |(function, selector)| {
            function(recognizer, selector, this)
        });
    match runtime::send(recognizer, "state", &[]) {
        BEGAN => {
            if let Some(path) = showing::item_at(this, place) {
                begin(this, selector, path_id(&path));
            }
        }
        CHANGED => follow(this, selector, place),
        ENDED => end(this, selector),
        _ => cancel(this, selector),
    }
}

// ----- Paths of the data source -----

/// Where the data source has what the view shows at a path, while an item is being moved.
pub(super) fn source_path(this: Id, path: &[usize]) -> Vec<usize> {
    match moving(this) {
        Some(moving) => renumbered(path, &moving.at, &moving.from),
        None => path.to_vec(),
    }
}

/// The path of an item once the one at `out` was taken out and put in at `into`.
fn renumbered(path: &[usize], out: &[usize], into: &[usize]) -> Vec<usize> {
    if path == out {
        return into.to_vec();
    }
    let [section, mut item] = *path else {
        return path.to_vec();
    };
    if out[0] == section && out[1] < item {
        item -= 1;
    }
    if into[0] == section && into[1] <= item {
        item += 1;
    }
    vec![section, item]
}

/// The same, or the extra row that shows at the path and is not in the data source at all.
pub(super) fn place_in_source(this: Id, path: &[usize]) -> Result<Vec<usize>, extra_rows::Row> {
    let path = source_path(this, path);
    match path[..] {
        [section, item] => extra_rows::standing_at(this, (section, item)).map(|(section, item)| vec![section, item]),
        _ => Ok(path),
    }
}

extern "C" fn shown_path(this: Id, _: Sel, path: Id) -> Id {
    match moving(this) {
        Some(moving) if path != 0 => path_id(&renumbered(&path_of(path), &moving.from, &moving.at)),
        _ => match path_of(path)[..] {
            [section, item] => {
                let (section, item) = extra_rows::shown(this, (section, item));
                path_id(&[section, item])
            }
            _ => path,
        },
    }
}

extern "C" fn source_path_id(this: Id, _: Sel, path: Id) -> Id {
    match path {
        0 => 0,
        path => place_in_source(this, &path_of(path)).map_or(0, |path| path_id(&path)),
    }
}

extern "C" fn same_section(_: Id, _: Sel, section: usize) -> usize {
    section
}

extern "C" fn run_block(_: Id, _: Sel, block: usize) {
    if block != 0 {
        unsafe { crate::apple_system::mach::call_block(block) };
    }
}
