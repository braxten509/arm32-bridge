//! Pulling a sheet with a finger: to another height, or away.
//!
//! Used by `super::sheets`. Uses `super::{controller, detents, hiding, sheet_look, sheets, transition}`,
//! `controls::{helpers, scroll}`, `graphics::geometry`, `screens::views` and `shared`.
//!
//! A list in the sheet scrolls as usual; the sheet takes the finger only where the list is at its upper end.
//!
//! Main parts, in order: `register`, `watch`, whether a pull begins, following it, and letting go.

use super::controller::{container_of, presented_of, view_of};
use super::hiding::{hide, may_close, tell_delegate, unlink, Leaving};
use super::sheet_look;
use super::sheets::{self, all_heights, height_now, kind_of, lay_out_at, resting, set_pulled, settle, Kind};
use super::transition::{self, room_in};
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::controls::content_offset_of;
use crate::apple::screens::controls::helpers::{
    class_is, get_flag, get_float, get_id, new_object, set_float, set_frame,
};
use crate::apple::screens::controls::scroll_gestures::{goes_first, GOES_FIRST};
use crate::apple::screens::views::{animate_here, drain_modal_queue, view_state};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Stands for the finger where a transition wants something that steers it.
const STEERING: &str = "_UISheetInteraction";
const BEGAN: usize = 1;
const CHANGED: usize = 2;
const ENDED: usize = 3;
/// How little a sheet follows where it can't go.
const RESISTANCE: f64 = 0.12;
/// For how many seconds a finger's speed is thought on, to find where a sheet goes.
const AHEAD: f64 = 0.15;
const SECONDS: f64 = 0.4;
const DEEPEST: usize = 128;

pub(super) fn register(class: Class) {
    methods(
        class,
        &[
            ("gamebridgePulled:", pulled as usize),
            ("gestureRecognizerShouldBegin:", should_begin as usize),
            (GOES_FIRST, goes_first as usize),
        ],
    );
    methods(
        define_class(STEERING, "NSObject", 8),
        &[("startInteractiveTransition:", nothing as usize)],
    );
}

/// The finger is there already.
extern "C" fn nothing(_: Id, _: Sel, _context: Id) {}

/// Gives a sheet's card the recognizer for pulls, once.
pub(super) fn watch(sheet: Id, card: Id) {
    let class = runtime::class_named("UIPanGestureRecognizer");
    let recognizer = runtime::send(class, "alloc", &[]);
    let action = runtime::sel("gamebridgePulled:");
    let recognizer = runtime::send(recognizer, "initWithTarget:action:", &[sheet, action]);
    runtime::send(recognizer, "setMaximumNumberOfTouches:", &[1]);
    runtime::send(recognizer, "setDelegate:", &[sheet]);
    runtime::send(card, "addGestureRecognizer:", &[recognizer]);
    property_set_object(sheet, "puller", recognizer);
    counted::release(recognizer);
}

fn asked_point(recognizer: Id, name: &str, view: Id) -> Point {
    let selector = runtime::sel(name);
    runtime::imp_for(recognizer, selector).map_or(Point::default(), |function| {
        // SAFETY: these three methods of a pan recognizer take a view and answer a point.
        let ask: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(function) };
        ask(recognizer, selector, view)
    })
}

// ----- Whether a pull begins -----

/// The innermost list under a finger that can scroll up and down, if there is one.
fn list_at(card: Id, point: Point) -> Id {
    let selector = runtime::sel("hitTest:withEvent:");
    let Some(function) = runtime::imp_for(card, selector) else {
        return 0;
    };
    // SAFETY: `hitTest:withEvent:` has that shape.
    let find: extern "C" fn(Id, Sel, Point, Id) -> Id = unsafe { std::mem::transmute(function) };
    let mut view = find(card, selector, point, 0);
    for _ in 0..DEEPEST {
        if view == 0 || view == card {
            break;
        }
        if class_is(view, "UIScrollView") && get_flag(view, "scrollEnabled", true) {
            return view;
        }
        view = view_state(view).superview;
    }
    0
}

extern "C" fn should_begin(this: Id, _: Sel, recognizer: Id) -> bool {
    if recognizer != get_id(this, "puller") {
        return true;
    }
    let container = container_of(this);
    let kind = kind_of(this);
    if container == 0 || kind == Kind::Whole || transition::is_busy(get_id(presented_of(this), "presenting")) {
        return false;
    }
    let card = view_of(this);
    let moved = asked_point(recognizer, "translationInView:", container);
    if moved.y.abs() <= moved.x.abs() {
        return false;
    }
    let goes_down = moved.y > 0.0;
    let all = all_heights(this);
    let is_highest = all.last().is_some_and(|&(_, most)| height_now(this) >= most - 0.5);
    let now = asked_point(recognizer, "locationInView:", card);
    let list = list_at(
        card,
        Point {
            x: now.x - moved.x,
            y: now.y - moved.y,
        },
    );
    if list == 0 {
        return goes_down || !is_highest;
    }
    let insets: crate::apple::screens::controls::Insets = ask(list, "contentInset");
    let is_at_top = content_offset_of(list).y <= -insets.top + 0.5;
    if goes_down {
        is_at_top
    } else {
        !is_highest && is_at_top && get_flag(this, "prefersScrollingExpandsWhenScrolledToEdge", true)
    }
}

// ----- Following the finger -----

extern "C" fn pulled(this: Id, _: Sel, recognizer: Id) {
    let container = container_of(this);
    if container == 0 {
        return;
    }
    let state = runtime::send(recognizer, "state", &[]);
    if state == BEGAN {
        set_float(this, "pullStart", height_now(this));
        set_pulled(this, true);
    }
    let moved = asked_point(recognizer, "translationInView:", container).y;
    let wanted = get_float(this, "pullStart", 0.0) - moved;
    match state {
        BEGAN | CHANGED => follow(this, wanted),
        ENDED => {
            let speed = asked_point(recognizer, "velocityInView:", container).y;
            let_go(this, wanted, wanted - speed * AHEAD);
        }
        _ => let_go(this, wanted, get_float(this, "pullStart", wanted)),
    }
}

fn leaving_of(this: Id) -> Id {
    get_id(this, "pulledAway")
}

fn follow(this: Id, wanted: f64) {
    let all = all_heights(this);
    let (lowest, highest) = (all[0].1, all[all.len() - 1].1);
    if wanted > highest {
        return show(this, highest + (wanted - highest) * RESISTANCE, lowest);
    }
    if wanted < lowest && leaving_of(this) == 0 && property_get(this, "staysAnyway") != Some(1) {
        if may_close(this) {
            begin_leaving(this);
        } else {
            property_set(this, "staysAnyway", 1);
        }
    }
    let height = if wanted < lowest && leaving_of(this) == 0 {
        lowest - (lowest - wanted) * RESISTANCE
    } else {
        wanted
    };
    show(this, height, lowest);
}

/// Shows the card this high; below its lowest height it keeps its size and goes down.
fn show(this: Id, height: f64, lowest: f64) {
    lay_out_at(this, height.max(lowest));
    let is_centered = kind_of(this) == Kind::Centered;
    if height < lowest || is_centered {
        let card = view_of(this);
        let mut place = sheets::place_at(this, height.max(lowest));
        place.origin.y += lowest - height;
        if is_centered {
            place.size.height = lowest;
        }
        set_frame(card, place);
        let share = (height / lowest.max(1.0)).clamp(0.0, 1.0);
        let shade = get_id(container_of(this), "shade");
        let light: f64 = ask(shade, "alpha");
        crate::apple::graphics::layers::send_struct(shade, "setAlpha:", light.min(share));
        let context = leaving_of(this);
        if context != 0 {
            transition::set_percent(context, 1.0 - share);
        }
        if all_heights(this).len() == 1 {
            sheet_look::push_to(this, share);
        }
    } else {
        sheet_look::push_back(this, true);
    }
}

/// The user pulls the sheet away: the screen is told that it goes, but it may stay after all.
fn begin_leaving(this: Id) {
    let screen = presented_of(this);
    let owner = get_id(screen, "presenting");
    if owner == 0 {
        return;
    }
    tell_delegate(this, "presentationControllerWillDismiss:");
    counted::retain(this);
    let steering = counted::autorelease(new_object(STEERING));
    let leaving = Leaving {
        owner,
        is_animated: true,
        restores: true,
        steering,
        done: Box::new(move |is_finished| {
            property_set(this, "pulledAway", 0);
            if is_finished {
                unlink(owner, screen);
                tell_delegate(this, "presentationControllerDidDismiss:");
            }
            drain_modal_queue(screen, owner);
            counted::release(this);
        }),
    };
    let context = hide(screen, leaving);
    property_set(this, "pulledAway", context as u64);
}

// ----- Letting go -----

fn let_go(this: Id, height: f64, target: f64) {
    let all = all_heights(this);
    let lowest = all[0].1;
    let context = leaving_of(this);
    let stayed = property_get(this, "staysAnyway") == Some(1);
    property_set(this, "staysAnyway", 0);
    set_pulled(this, false);
    if context != 0 {
        let goes = target < lowest / 2.0;
        transition::leave_alone(context, !goes);
        if goes {
            return slide_away(this, context);
        }
        settle_with(this, move || transition::complete(context, false));
        return;
    }
    if stayed && height < lowest {
        tell_delegate(this, "presentationControllerDidAttemptToDismiss:");
    }
    let nearest = all
        .iter()
        .min_by(|one, two| (one.1 - target).abs().total_cmp(&(two.1 - target).abs()));
    if let Some((name, _)) = nearest {
        sheets::choose(this, &name.clone());
    }
    settle(this, true);
}

fn settle_with(this: Id, then: impl FnOnce() + Send + 'static) {
    let height = resting(this).1;
    animate_here(
        SECONDS,
        Some(1.0),
        || {
            lay_out_at(this, height);
            sheet_look::push_back(this, true);
        },
        Some(Box::new(move |_| then())),
    );
}

fn slide_away(this: Id, context: Id) {
    let card = view_of(this);
    let mut place = view_state(card).frame;
    place.origin.y = room_in(container_of(this)).size.height;
    animate_here(
        SECONDS,
        Some(1.0),
        || {
            set_frame(card, place);
            sheet_look::along(this, true);
        },
        Some(Box::new(move |_| transition::complete(context, true))),
    );
}
