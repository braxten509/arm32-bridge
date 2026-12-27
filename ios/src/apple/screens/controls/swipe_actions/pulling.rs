//! Pulling a row to a side: the finger, staying open, closing, and doing an action.
//!
//! Used by `super::register`, `controls::{collections, list_cells, scroll_drag}` and `screens::tables`. Uses
//! `super::{buttons, offers}`, `controls::{configurations, helpers}`, `views`, `shared` and `apple_objects::runtime`.
//!
//! Each list has a recognizer for pulls with an object that answers for it. The cell that is pulled keeps how far,
//! below zero when its trailing actions show.
//!
//! Main parts, in order: `register`, watching a list, `shift`, whether a pull begins, following it, opening and
//! closing, and doing an action.

use super::buttons::{self, PLACE};
use super::offers::{is_table, offer, perform, table_offers, Offer, Side};
use super::DESTRUCTIVE;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::configurations;
use crate::apple::screens::controls::helpers::{
    frame_of, get_flag, get_float, get_id, reads_leftwards, set_frame, tell,
};
use crate::apple::screens::views::{animate_here, may_animate};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const HELPER: &str = "_UISwipeActionController";
/// Kept by the list: its helper, and the cell that is pulled or open.
const WATCHER: &str = "swipeWatcher";
const OPEN_CELL: &str = "swipedCell";
/// Kept by the cell: how far it is pulled, its actions, and the view with their buttons.
const SHIFT: &str = "swipeShift";
const ACTIONS: &str = "swipeActions";
const BY_PULLING: &str = "swipeByPulling";
const PULL_VIEW: &str = "swipePullView";
const SECONDS: f64 = 0.3;
/// Pulled further than this share of the list's width, a row does its first action.
const ALL_THE_WAY: f64 = 0.6;
/// A finger faster than this, in points a second, opens or closes whatever the distance.
const FAST: f64 = 300.0;
/// How little a row follows where there is nothing to show.
const RESISTANCE: f64 = 0.15;

pub(super) fn register() {
    methods(
        define_class(HELPER, "NSObject", 8),
        &[
            ("pulled:", pulled as usize),
            ("tapped:", tapped as usize),
            ("gestureRecognizerShouldBegin:", should_begin as usize),
        ],
    );
}

// ----- Watching a list -----

/// Gives a list the recognizer for pulls, once.
pub(in crate::apple::screens) fn watch(list: Id) {
    if get_id(list, WATCHER) != 0 || is_table(list) && !table_offers(list) {
        return;
    }
    let helper = runtime::send(runtime::class_named(HELPER), "new", &[]);
    property_set(helper, "list", list as u64);
    property_set_object(list, WATCHER, helper);
    let recognizer = runtime::send(runtime::class_named("UIPanGestureRecognizer"), "alloc", &[]);
    let recognizer = runtime::send(recognizer, "initWithTarget:action:", &[helper, runtime::sel("pulled:")]);
    runtime::send(recognizer, "setMaximumNumberOfTouches:", &[1]);
    runtime::send(recognizer, "setDelegate:", &[helper]);
    runtime::send(list, "addGestureRecognizer:", &[recognizer]);
    counted::release(recognizer);
    counted::release(helper);
}

/// Whether pulls of a list's rows are handled here.
pub(in crate::apple::screens) fn watches(list: Id) -> bool {
    get_id(list, WATCHER) != 0
}

fn list_of(helper: Id) -> Id {
    property_get(helper, "list").unwrap_or(0) as Id
}

/// The row at a point of the list's content, and its cell.
fn row_at(list: Id, point: Point) -> Option<(Id, Id)> {
    let (path_at, cell_at) = if is_table(list) {
        ("indexPathForRowAtPoint:", "cellForRowAtIndexPath:")
    } else {
        ("indexPathForItemAtPoint:", "cellForItemAtIndexPath:")
    };
    let selector = runtime::sel(path_at);
    let function = runtime::imp_for(list, selector)?;
    let find: extern "C" fn(Id, Sel, Point) -> Id = unsafe { std::mem::transmute(function) };
    let path = find(list, selector, point);
    let cell = if path == 0 {
        0
    } else {
        runtime::send(list, cell_at, &[path])
    };
    (cell != 0).then_some((path, cell))
}

fn path_of(list: Id, cell: Id) -> Id {
    runtime::send(list, "indexPathForCell:", &[cell])
}

// ----- How far a cell is pulled -----

fn shift_of(cell: Id) -> f64 {
    get_float(cell, SHIFT, 0.0)
}

/// Which actions lie at the right: the trailing ones, or in Arabic the leading ones.
fn side_for(cell: Id, shift: f64) -> Side {
    if (shift < 0.0) != reads_leftwards(cell) {
        Side::Trailing
    } else {
        Side::Leading
    }
}

/// Shifts what a cell shows and gives its buttons the room that frees.
fn shift(cell: Id, distance: f64, is_all_first: bool) {
    property_set(cell, SHIFT, distance.to_bits());
    let size = frame_of(cell).size;
    send_struct(cell, "setBounds:", Rect::new(-distance, 0.0, size.width, size.height));
    let view = get_id(cell, PULL_VIEW);
    if view != 0 {
        let width = distance.abs();
        let left = if distance < 0.0 { size.width } else { -width };
        set_frame(view, Rect::new(left, 0.0, width, size.height));
        buttons::lay_out(view, distance < 0.0, width, is_all_first);
    }
}

/// Makes the buttons for one side of a row; false where it offers nothing.
fn prepare(list: Id, path: Id, cell: Id, side: Side) -> bool {
    let Offer {
        actions,
        is_done_by_pulling,
    } = offer(list, path, side);
    remove_buttons(cell);
    if actions.is_empty() {
        return false;
    }
    let height = frame_of(cell).size.height;
    let view = buttons::made(&actions, height, get_id(list, WATCHER), "tapped:");
    property_set_object(cell, PULL_VIEW, view);
    property_set_object(cell, ACTIONS, collections::array_autoreleased(&actions));
    property_set(cell, BY_PULLING, is_done_by_pulling.into());
    property_set(cell, "swipeSide", side as u64);
    runtime::send(cell, "addSubview:", &[view]);
    counted::release(view);
    true
}

fn remove_buttons(cell: Id) {
    let view = get_id(cell, PULL_VIEW);
    if view != 0 {
        runtime::send(view, "removeFromSuperview", &[]);
        property_set_object(cell, PULL_VIEW, 0);
        property_set_object(cell, ACTIONS, 0);
    }
}

// ----- Whether a pull begins -----

fn asked_point(recognizer: Id, name: &str, view: Id) -> Point {
    let selector = runtime::sel(name);
    runtime::imp_for(recognizer, selector).map_or(Point::default(), |function| {
        let ask: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(function) };
        ask(recognizer, selector, view)
    })
}

/// Only a finger that goes sideways on a row with actions at that side.
extern "C" fn should_begin(this: Id, _: Sel, recognizer: Id) -> bool {
    let list = list_of(this);
    let moved = asked_point(recognizer, "translationInView:", list);
    if moved.x.abs() <= moved.y.abs() || get_flag(list, "editing", false) {
        return false;
    }
    let now = asked_point(recognizer, "locationInView:", list);
    let start = Point {
        x: now.x - moved.x,
        y: now.y - moved.y,
    };
    let Some((path, cell)) = row_at(list, start) else {
        return false;
    };
    if get_id(list, OPEN_CELL) == cell {
        return true;
    }
    close_open(list);
    if !prepare(list, path, cell, side_for(cell, moved.x)) {
        return false;
    }
    mark_open(list, path, cell);
    true
}

fn mark_open(list: Id, path: Id, cell: Id) {
    property_set_object(list, OPEN_CELL, cell);
    property_set(cell, "swiped", 1);
    configurations::need_update(cell);
    if is_table(list) {
        let message = "tableView:willBeginEditingRowAtIndexPath:";
        tell(get_id(list, "delegate"), message, &[list, path]);
    }
}

// ----- Following the finger -----

extern "C" fn pulled(this: Id, _: Sel, recognizer: Id) {
    const BEGAN: usize = 1;
    const CHANGED: usize = 2;
    const ENDED: usize = 3;
    let list = list_of(this);
    let cell = get_id(list, OPEN_CELL);
    if cell == 0 {
        return;
    }
    let state = runtime::send(recognizer, "state", &[]);
    if state == BEGAN {
        property_set(cell, "swipeStart", shift_of(cell).to_bits());
    }
    let start = get_float(cell, "swipeStart", 0.0);
    let wanted = start + asked_point(recognizer, "translationInView:", list).x;
    match state {
        BEGAN | CHANGED => follow(list, cell, wanted),
        ENDED => let_go(list, cell, asked_point(recognizer, "velocityInView:", list).x),
        _ => close(list, cell, true),
    }
}

/// How far a row must be pulled to do its first action.
fn far(list: Id, cell: Id) -> f64 {
    let full = buttons::full_width(get_id(cell, PULL_VIEW));
    (frame_of(list).size.width * ALL_THE_WAY).max(full + 40.0)
}

fn follow(list: Id, cell: Id, wanted: f64) {
    let shown = property_get(cell, "swipeSide").unwrap_or(0);
    let side = side_for(cell, wanted);
    if wanted != 0.0 && side as u64 != shown {
        // Past the middle the actions of the other side come, if there are any.
        let path = path_of(list, cell);
        if offer(list, path, side).actions.is_empty() {
            return shift(cell, wanted * RESISTANCE, false);
        }
        prepare(list, path, cell, side);
    }
    if get_id(cell, PULL_VIEW) == 0 {
        return shift(cell, wanted * RESISTANCE, false);
    }
    let is_far = get_flag(cell, BY_PULLING, false) && wanted.abs() > far(list, cell);
    let was_far = get_flag(cell, "swipeIsFar", false);
    property_set(cell, "swipeIsFar", is_far.into());
    if is_far != was_far && may_animate() {
        // The first action takes the whole width, or gives it back.
        animate_here(0.2, None, || shift(cell, wanted, is_far), None);
    } else {
        shift(cell, wanted, is_far);
    }
}

fn let_go(list: Id, cell: Id, speed: f64) {
    let distance = shift_of(cell);
    let view = get_id(cell, PULL_VIEW);
    let shown = property_get(cell, "swipeSide").unwrap_or(0);
    if view == 0 || side_for(cell, distance) as u64 != shown {
        return close(list, cell, true);
    }
    if get_flag(cell, "swipeIsFar", false) {
        property_set(cell, "swipeIsFar", 0);
        return act(list, cell, 0);
    }
    let full = buttons::full_width(view);
    let outward = speed * distance.signum();
    if outward > FAST || outward > -FAST && distance.abs() > full / 2.0 {
        open_to(cell, full * distance.signum());
    } else {
        close(list, cell, true);
    }
}

// ----- Opening and closing -----

fn open_to(cell: Id, distance: f64) {
    if may_animate() {
        animate_here(SECONDS, None, || shift(cell, distance, false), None);
    } else {
        shift(cell, distance, false);
    }
}

/// Shows the trailing actions of a row, as its round "delete" button does.
pub(in crate::apple::screens) fn open_trailing(list: Id, path: Id, cell: Id) {
    watch(list);
    let was_open = get_id(list, OPEN_CELL) == cell;
    close_open(list);
    if was_open || !prepare(list, path, cell, Side::Trailing) {
        return;
    }
    mark_open(list, path, cell);
    let full = buttons::full_width(get_id(cell, PULL_VIEW));
    open_to(cell, if reads_leftwards(cell) { full } else { -full });
}

/// Closes the open row of a list, and says whether there was one.
pub(in crate::apple::screens) fn close_open(list: Id) -> bool {
    let cell = get_id(list, OPEN_CELL);
    if cell != 0 {
        close(list, cell, true);
    }
    cell != 0
}

fn close(list: Id, cell: Id, is_animated: bool) {
    let path = path_of(list, cell);
    property_set_object(list, OPEN_CELL, 0);
    property_set(cell, "swiped", 0);
    configurations::need_update(cell);
    if is_animated && may_animate() && shift_of(cell) != 0.0 {
        counted::retain(cell);
        let end: Box<dyn FnOnce(bool) + Send> = Box::new(move |_| {
            // The row may have been pulled again meanwhile.
            if shift_of(cell) == 0.0 {
                remove_buttons(cell);
            }
            counted::release(cell);
        });
        animate_here(SECONDS, None, || shift(cell, 0.0, false), Some(end));
    } else {
        shift(cell, 0.0, false);
        remove_buttons(cell);
    }
    if is_table(list) {
        let message = "tableView:didEndEditingRowAtIndexPath:";
        tell(get_id(list, "delegate"), message, &[list, path]);
    }
}

/// Puts a cell that will show another row back as it was.
pub(in crate::apple::screens) fn reset(cell: Id) {
    if get_id(cell, PULL_VIEW) == 0 && shift_of(cell) == 0.0 {
        return;
    }
    shift(cell, 0.0, false);
    remove_buttons(cell);
    property_set(cell, "swiped", 0);
}

// ----- Doing an action -----

extern "C" fn tapped(this: Id, _: Sel, button: Id) {
    let list = list_of(this);
    let cell = get_id(list, OPEN_CELL);
    if cell != 0 {
        act(list, cell, property_get(button, PLACE).unwrap_or(0) as usize);
    }
}

fn act(list: Id, cell: Id, place: usize) {
    let actions = collections::array_items(get_id(cell, ACTIONS));
    let path = path_of(list, cell);
    let (Some(&action), true) = (actions.get(place), path != 0) else {
        return close(list, cell, true);
    };
    let distance = shift_of(cell);
    if place == 0 && runtime::send(action, "style", &[]) == DESTRUCTIVE && get_flag(cell, BY_PULLING, false) {
        // The row goes away to its side.
        let all = frame_of(cell).size.width * distance.signum();
        if may_animate() {
            animate_here(SECONDS, None, || shift(cell, all, true), None);
        } else {
            shift(cell, all, true);
        }
    }
    counted::retain(list);
    counted::retain(cell);
    let after: Box<dyn FnOnce(bool) + Send> = Box::new(move |_| {
        if get_id(list, OPEN_CELL) == cell {
            // A row the program has deleted meanwhile needs no way back.
            close(list, cell, path_of(list, cell) != 0);
        }
        counted::release(cell);
        counted::release(list);
    });
    counted::autorelease(counted::retain(action));
    perform(list, path, action, get_id(cell, PULL_VIEW), after);
}
