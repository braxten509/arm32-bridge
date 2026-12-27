//! The page curl of a `UIPageViewController`: a page peeled away or laid back, by finger, tap or program.
//!
//! Used by `super::paging`. Uses `super::{abandon, location_of, motion_of, paging}`, `controls::helpers`,
//! `core_data`, `graphics`, `screens::views`, `apple_system::mach`, `shared` and `apple_objects::runtime`.
//!
//! The curl is Core Animation's `pageCurl` or `pageUnCurl` on the controller's view. While a finger drags,
//! the animation is held at the dragged share; on letting go it runs on to the end, or back.
//!
//! Main parts, in order: `register`, putting the new pages in, ending a turn, turns by tap or program, and
//! turns by dragging.

use super::paging::{arrange, is_vertical, neighbors, report, shown, store};
use super::{abandon, location_of, motion_of};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::animation::Curve;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{call_block_later, frame_of, get_id, tell};
use crate::apple::screens::views::add_view_transition;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach;

/// `UIViewAnimationTransitionCurlUp` and `CurlDown`.
const PEEL: usize = 3;
const LAY_DOWN: usize = 4;
const TURN_SECONDS: f64 = 0.5;
/// Long enough that a curl held under a finger never ends by itself.
const HELD_SECONDS: f64 = 3600.0;
const FRAME_SECONDS: f64 = 1.0 / 60.0;
/// The share dragged, or the speed in points a second, that finishes a turn.
const FINISHING_SHARE: f64 = 0.35;
const FINISHING_SPEED: f64 = 500.0;
/// The part of a book's width that turns the page when tapped.
const EDGE: f64 = 0.2;
const DRAG_START: f64 = 8.0;
const WILL: &str = "pageViewController:willTransitionToViewControllers:";

pub(super) fn register(pages: Class) {
    methods(
        pages,
        &[
            ("gamebridgePageTapped:", tapped as usize),
            ("gamebridgeCurlDragged:", dragged as usize),
        ],
    );
}

/// The tap and the drag that turn a book's pages.
pub(super) fn prepare(this: Id, view: Id) {
    for (class, action, key) in [
        ("UITapGestureRecognizer", "gamebridgePageTapped:", "tap"),
        ("UIPanGestureRecognizer", "gamebridgeCurlDragged:", "curlPan"),
    ] {
        let made = runtime::send(runtime::class_named(class), "alloc", &[]);
        let action = runtime::sel(action) as usize;
        let gesture = runtime::send(made, "initWithTarget:action:", &[this, action]);
        runtime::send(view, "addGestureRecognizer:", &[gesture]);
        property_set_object(this, key, gesture);
        counted::release(gesture);
    }
}

fn is_turning(this: Id) -> bool {
    property_get(this, "curling") == Some(1)
}

// ----- Putting the new pages in -----

fn listed(this: Id, key: &'static str) -> Vec<Id> {
    collections::array_items(get_id(this, key))
}

/// Starts the curl from what is on screen now, `seconds` long, and answers its animation or 0.
fn start(this: Id, forward: bool, seconds: f64) -> Id {
    let view = runtime::send(this, "view", &[]);
    let layer = runtime::send(view, "layer", &[]);
    let kind = if forward { PEEL } else { LAY_DOWN };
    let animation = add_view_transition(layer, kind, seconds, Curve::LINEAR);
    property_set_object(this, "curlAnimation", animation);
    animation
}

/// Shows the coming pages under the curl, remembering how things were in case the turn is given up.
fn put_in(this: Id, coming: &[Id], forward: bool) {
    let previous = shown(this);
    let (before, after) = neighbors(this);
    store(this, "curlPrevious", &previous);
    store(this, "curlBefore", &before);
    store(this, "curlAfter", &after);
    for &page in previous.iter().chain(&before).chain(&after) {
        if !coming.contains(&page) && runtime::send(page, "isViewLoaded", &[]) & 0xFF != 0 {
            runtime::send(runtime::send(page, "view", &[]), "removeFromSuperview", &[]);
        }
    }
    store(this, "viewControllers", coming);
    store(this, "before", if forward { &previous } else { &[] });
    store(this, "after", if forward { &[] } else { &previous });
    property_set(this, "asked", 1);
    property_set(this, "curling", 1);
    property_set(this, "turning", 1);
    arrange(this);
}

// ----- Ending a turn -----

/// Settles a turn that is under way: the new pages stay (`completed`) or the old ones come back.
pub(super) fn finish(this: Id, completed: bool) {
    if !is_turning(this) {
        return;
    }
    property_set(this, "curling", 0);
    property_set(this, "turning", 0);
    property_set(this, "curlRun", property_get(this, "curlRun").unwrap_or(0) + 1);
    let previous = listed(this, "curlPrevious");
    let old_before = listed(this, "curlBefore");
    let old_after = listed(this, "curlAfter");
    let by_user = property_get(this, "curlByUser") == Some(1);
    let view = runtime::send(this, "view", &[]);
    let layer = runtime::send(view, "layer", &[]);
    runtime::send(layer, "removeAnimationForKey:", &[string::hand_out("transition")]);
    if completed {
        let current = shown(this);
        property_set_object(this, "before", 0);
        property_set_object(this, "after", 0);
        property_set(this, "asked", 0);
        if by_user {
            report(this, &previous, true);
        }
        let (before, after) = neighbors(this);
        for page in previous.into_iter().chain(old_before).chain(old_after) {
            if !current.contains(&page) && !before.contains(&page) && !after.contains(&page) {
                abandon(this, page);
            }
        }
        arrange(this);
    } else {
        store(this, "viewControllers", &previous);
        store(this, "before", &old_before);
        store(this, "after", &old_after);
        arrange(this);
        if by_user {
            report(this, &previous, false);
        }
    }
    for key in ["curlPrevious", "curlBefore", "curlAfter", "curlAnimation"] {
        property_set_object(this, key, 0);
    }
    let kept = property_get(this, "completion").unwrap_or(0) as usize;
    if kept != 0 {
        property_set(this, "completion", 0);
        call_block_later(kept, [usize::from(completed), 0, 0]);
        mach::block_release(kept as *mut _);
    }
}

// ----- Turns by tap or program -----

/// Curls to the `coming` pages in one go; `completion` is the program's block, or 0.
pub(super) fn turn(this: Id, coming: &[Id], forward: bool, completion: usize, by_user: bool) {
    finish(this, true);
    property_set(this, "curlByUser", by_user.into());
    let kept = match completion {
        0 => 0,
        block => mach::block_copy(block as *mut _) as usize,
    };
    property_set(this, "completion", kept as u64);
    let animation = start(this, forward, TURN_SECONDS);
    put_in(this, coming, forward);
    if animation == 0 {
        return finish(this, true);
    }
    let run = property_get(this, "curlRun").unwrap_or(0);
    counted::retain(this);
    run_loop::post_after(
        TURN_SECONDS,
        Box::new(move || {
            if property_get(this, "curlRun").unwrap_or(0) == run {
                finish(this, true);
            }
            counted::release(this);
        }),
    );
}

extern "C" fn tapped(this: Id, _: Sel, tap: Id) {
    let view = runtime::send(this, "view", &[]);
    let size = frame_of(view).size;
    let place = location_of(tap, view);
    let (at, long) = if is_vertical(this) {
        (place.y, size.height)
    } else {
        (place.x, size.width)
    };
    if is_turning(this) || (at >= long * EDGE && at <= long * (1.0 - EDGE)) {
        return;
    }
    let forward = at > long / 2.0;
    let (before, after) = neighbors(this);
    let coming = if forward { after } else { before };
    if coming.is_empty() {
        return;
    }
    let list = collections::array_autoreleased(&coming);
    tell(get_id(this, "delegate"), WILL, &[this, list]);
    turn(this, &coming, forward, 0, true);
}

// ----- Turns by dragging -----

/// Holds the curl's animation at `share` of the way.
fn hold(this: Id, share: f64) {
    property_set(this, "curlShare", share.to_bits());
    let animation = get_id(this, "curlAnimation");
    if animation != 0 {
        send_struct(animation, "setStartProgress:", share as f32);
        send_struct(animation, "setEndProgress:", share as f32);
    }
}

fn begin_drag(this: Id, forward: bool) {
    let (before, after) = neighbors(this);
    let coming = if forward { after } else { before };
    if coming.is_empty() {
        return;
    }
    let list = collections::array_autoreleased(&coming);
    tell(get_id(this, "delegate"), WILL, &[this, list]);
    property_set(this, "curlByUser", 1);
    property_set(this, "curlForward", forward.into());
    property_set(this, "dragHeld", 1);
    start(this, forward, HELD_SECONDS);
    hold(this, 0.0);
    put_in(this, &coming, forward);
}

/// Runs a let-go curl frame by frame to `target`, then settles it.
fn run_to(this: Id, target: f64, run: u64) {
    if property_get(this, "curlRun").unwrap_or(0) != run || !is_turning(this) {
        counted::release(this);
        return;
    }
    let share = property_get(this, "curlShare").map_or(0.0, f64::from_bits);
    let step = FRAME_SECONDS / TURN_SECONDS;
    let next = if target > share {
        (share + step).min(target)
    } else {
        (share - step).max(target)
    };
    hold(this, next);
    if next == target {
        finish(this, target > 0.5);
        counted::release(this);
        return;
    }
    run_loop::post_after(FRAME_SECONDS, Box::new(move || run_to(this, target, run)));
}

extern "C" fn dragged(this: Id, _: Sel, pan: Id) {
    // `UIGestureRecognizerStateChanged`, `Ended` and `Cancelled`.
    let state = runtime::send(pan, "state", &[]);
    let view = runtime::send(this, "view", &[]);
    let size = frame_of(view).size;
    let vertical = is_vertical(this);
    let along = |name: &str| {
        let moved = motion_of(pan, name, view);
        if vertical {
            moved.y
        } else {
            moved.x
        }
    };
    let moved = along("translationInView:");
    let held = property_get(this, "dragHeld") == Some(1);
    if state == 2 && !held {
        if moved.abs() >= DRAG_START && !is_turning(this) {
            begin_drag(this, moved < 0.0);
        }
        return;
    }
    if !held {
        return;
    }
    let forward = property_get(this, "curlForward") == Some(1);
    let toward = if forward { -1.0 } else { 1.0 };
    let long = if vertical { size.height } else { size.width };
    let share = (toward * moved / long.max(1.0)).clamp(0.0, 1.0);
    if state == 2 {
        return hold(this, share);
    }
    if state == 3 || state == 4 {
        property_set(this, "dragHeld", 0);
        let flung = toward * along("velocityInView:") > FINISHING_SPEED;
        let completes = state == 3 && (share > FINISHING_SHARE || flung);
        hold(this, share);
        counted::retain(this);
        let run = property_get(this, "curlRun").unwrap_or(0);
        run_to(this, if completes { 1.0 } else { 0.0 }, run);
    }
}
