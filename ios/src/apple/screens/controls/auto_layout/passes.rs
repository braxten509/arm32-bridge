//! Layout passes: working rules out when they changed, and moving views where they belong.
//!
//! Used by `crate::apple::screens::views::layout` and `super::{fitting, guides}`. Uses
//! `super::{holding, solve}`, `super::super::helpers`, `crate::apple::graphics`,
//! `crate::apple::screens::views` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Busy`, `refresh`, `update_rules` (asking views for their rules),
//! `place_children`, `take_own_size`, and `set_place`.

use super::super::helpers::call_rect;
use super::guides::bounds_of;
use super::holding::{in_use, top_of};
use super::{solve, LayoutNotes};
use crate::apple::graphics::geometry::{Point, Rect, IDENTITY};
use crate::apple::graphics::layers::{send_struct, view_anchor};
use crate::apple::screens::views::{view_state, view_state_raw};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};

/// How often a tree is worked out in a row when game code keeps changing it meanwhile.
const MOST_ROUNDS: usize = 4;
/// The most views inside one another that are looked at.
const DEEPEST: usize = 256;
const HALF: f64 = 0.5;
/// Rounding errors in points smaller than this do not count as another place.
const SAME_PLACE: f64 = 1e-6;

/// Notes on a view that something is being done to it, until this goes, however that ends.
struct Busy(Id, fn(&mut LayoutNotes) -> &mut bool);

impl Busy {
    fn new(view: Id, note: fn(&mut LayoutNotes) -> &mut bool) -> Busy {
        *note(&mut view_state_raw(view).automatic) = true;
        Busy(view, note)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        *self.1(&mut view_state_raw(self.0).automatic) = false;
    }
}

/// Works out the tree around `view` if anything in it changed. Moves nothing yet.
pub(crate) fn refresh(view: Id) {
    if !in_use() || view == 0 {
        return;
    }
    let top = top_of(view);
    for _ in 0..MOST_ROUNDS {
        let notes = &view_state(top).automatic;
        if !notes.stale || notes.working {
            return;
        }
        let _working = Busy::new(top, |notes| &mut notes.working);
        update_rules(top, 0);
        let notes = &mut view_state_raw(top).automatic;
        notes.stale = false;
        let mut solved = std::mem::take(&mut notes.solved);
        let mut found = solve::work_out(top, 0, |_| {}, &mut solved);
        view_state_raw(top).automatic.solved = solved;
        solve::remember(&mut found);
        // Nothing around the topmost view does this for it.
        put_in_place(top);
    }
}

/// Calls `-updateConstraints` on every view that wants it, inner views first.
pub(super) fn update_rules(view: Id, depth: usize) {
    if depth > DEEPEST {
        return;
    }
    for child in view_state(view).subviews.clone() {
        update_rules(child, depth + 1);
    }
    if !std::mem::take(&mut view_state_raw(view).automatic.wants_update) {
        return;
    }
    // A controller hears it for its view, and passes it on to the view.
    match property_get(view, "viewController").unwrap_or(0) as Id {
        0 => runtime::send(view, "updateConstraints", &[]),
        controller => runtime::send(controller, "updateViewConstraints", &[]),
    };
}

/// Moves the views in `view` where the rules put them.
pub(crate) fn place_children(view: Id) {
    if !in_use() {
        return;
    }
    for child in view_state(view).subviews.clone() {
        put_in_place(child);
    }
}

/// Moves a view where the rules put it, if it is not there yet.
fn put_in_place(view: Id) {
    if let Some(place) = view_state(view).automatic.place.filter(|_| !is_in_place(view)) {
        set_place(view, place);
    }
}

/// Gives a view the size its rules ask for while it stays around the middle it has. Apple does this
/// for the view that is asked to lay out at once; moving it is up to the view around it.
pub(crate) fn take_own_size(view: Id) {
    let state = view_state(view);
    let Some(place) = state.automatic.place.filter(|_| state.automatic.placed_by_rules) else {
        return;
    };
    let size = bounds_of(view).size;
    if (size.width - place.size.width).abs() < SAME_PLACE && (size.height - place.size.height).abs() < SAME_PLACE {
        return;
    }
    let _moving = Busy::new(view, |notes| &mut notes.moving);
    let bounds = Rect {
        origin: state.bounds_origin,
        size: place.size,
    };
    call_rect(view, "setBounds:", bounds);
}

/// Whether the view is where the rules put it, or no rule places it.
pub(super) fn is_in_place(view: Id) -> bool {
    let state = view_state(view);
    let Some(place) = state.automatic.place.filter(|_| state.automatic.placed_by_rules) else {
        return true;
    };
    let (anchor, middle) = (view_anchor(view), middle_of(place));
    let is_near = |one: f64, other: f64| (one - other).abs() < SAME_PLACE;
    is_near(state.frame.size.width, place.size.width)
        && is_near(state.frame.size.height, place.size.height)
        && is_near(state.frame.origin.x + place.size.width * anchor.x, middle.x)
        && is_near(state.frame.origin.y + place.size.height * anchor.y, middle.y)
}

fn middle_of(place: Rect) -> Point {
    Point {
        x: place.origin.x + place.size.width * HALF,
        y: place.origin.y + place.size.height * HALF,
    }
}

/// Moves a view into its place. A turned or scaled one gets bounds and center, as `frame` is then
/// the box around it; so does one held at another point than its middle, which Apple puts there.
fn set_place(view: Id, place: Rect) {
    let _moving = Busy::new(view, |notes| &mut notes.moving);
    let (state, anchor) = (view_state(view), view_anchor(view));
    if state.transform == IDENTITY && (anchor.x, anchor.y) == (HALF, HALF) {
        call_rect(view, "setFrame:", place);
        return;
    }
    let bounds = Rect {
        origin: state.bounds_origin,
        size: place.size,
    };
    call_rect(view, "setBounds:", bounds);
    send_struct(view, "setCenter:", middle_of(place));
}
