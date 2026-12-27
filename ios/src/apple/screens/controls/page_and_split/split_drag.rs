//! The swipe that brings a `UISplitViewController`'s side columns in and puts them away, under the finger.
//!
//! Used by `super::split`. Uses `super::{motion_of, split, split_layout}`, `controls::helpers`,
//! `apple_system::mach`, `screens::views`, `graphics`, `shared` and `apple_objects::runtime`.
//!
//! The columns follow the drag. Letting go far enough, or quickly, finishes the move; otherwise they go back.
//!
//! Main parts, in order: what is being dragged, showing a share of the columns, the gesture, and settling.

use super::motion_of;
use super::split::{
    choose_mode, is_collapsed, side_mode, style, ONE_BESIDE, PRIMARY, SECONDARY, SECONDARY_ONLY, SUPPLEMENTARY, TRIPLE,
    TWO_BESIDE,
};
use super::split_layout::{
    behavior, column_width, lay_out, mode, place, side_columns, size_of_screen, strip, DIM_ALPHA, LINE, TILE,
};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::reads_leftwards;
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

/// How far in from the leading edge a swipe that brings a column in may start.
const EDGE: f64 = 60.0;
const START: f64 = 8.0;
/// The share dragged, or the speed in points a second, that finishes the move.
const FINISHING_SHARE: f64 = 0.35;
const FINISHING_SPEED: f64 = 500.0;
const SECONDS: f64 = 0.25;

/// What `dragKind` says is under way.
const BRINGING: u64 = 1;
const PUTTING_AWAY: u64 = 2;

// ----- What is being dragged -----

/// The columns a drag moves.
fn moving(split: Id) -> Vec<usize> {
    if property_get(split, "dragKind") == Some(PUTTING_AWAY) {
        return side_columns(split);
    }
    vec![if style(split, 0) == TRIPLE {
        SUPPLEMENTARY
    } else {
        PRIMARY
    }]
}

/// Whether the secondary column makes room, rather than being covered.
fn is_tiled(split: Id) -> bool {
    if property_get(split, "dragKind") == Some(PUTTING_AWAY) {
        matches!(mode(split), ONE_BESIDE | TWO_BESIDE)
    } else {
        behavior(split) == TILE
    }
}

/// Whether the columns sit at the right edge of the screen.
fn is_mirrored(split: Id) -> bool {
    let trailing = runtime::send(split, "primaryEdge", &[]) == 1;
    trailing != reads_leftwards(runtime::send(split, "view", &[]))
}

// ----- Showing a share of the columns -----

/// Puts the columns `share` of the way in, from 0 (away) to 1 (in place).
fn preview(split: Id, share: f64) {
    let size = size_of_screen(split).size;
    let columns = moving(split);
    let widths: Vec<f64> = columns.iter().map(|&column| column_width(split, column)).collect();
    let total: f64 = widths.iter().sum();
    let tiled = is_tiled(split);
    let taken = if tiled { total * share } else { 0.0 };
    place(
        split,
        SECONDARY,
        Rect::new(taken, 0.0, (size.width - taken).max(0.0), size.height),
    );
    if !tiled {
        let dim = strip(
            split,
            "dimming",
            "blackColor",
            Rect::new(0.0, 0.0, size.width, size.height),
        );
        send_struct(dim, "setAlpha:", DIM_ALPHA * share);
    }
    let mut left = -total * (1.0 - share);
    let mirrored = is_mirrored(split);
    for (index, (&column, &width)) in columns.iter().zip(&widths).enumerate() {
        place(split, column, Rect::new(left, 0.0, width, size.height));
        left += width;
        let line = if mirrored { size.width - left } else { left - LINE };
        let key = if index == 0 { "firstLine" } else { "secondLine" };
        strip(split, key, "separatorColor", Rect::new(line, 0.0, LINE, size.height));
    }
}

// ----- The gesture -----

/// Decides what a drag that has begun to move is for.
fn begin(split: Id, moved: f64, started_at: f64) {
    let hidden = side_columns(split).is_empty();
    let kind = if moved > 0.0 && hidden && started_at < EDGE {
        BRINGING
    } else if moved < 0.0 && !hidden {
        PUTTING_AWAY
    } else {
        return;
    };
    property_set(split, "dragKind", kind);
}

/// The share of the columns in view after dragging `moved` points toward the trailing edge.
fn share_of(split: Id, moved: f64) -> f64 {
    let total: f64 = moving(split).iter().map(|&column| column_width(split, column)).sum();
    let share = moved / total.max(1.0);
    if property_get(split, "dragKind") == Some(PUTTING_AWAY) {
        (1.0 + share).clamp(0.0, 1.0)
    } else {
        share.clamp(0.0, 1.0)
    }
}

/// A swipe from the leading edge brings a column in; a swipe back the other way puts it away.
pub(super) extern "C" fn panned(this: Id, _: Sel, pan: Id) {
    // `UIGestureRecognizerStateChanged`, `Ended` and `Cancelled`.
    let state = runtime::send(pan, "state", &[]);
    if runtime::send(this, "presentsWithGesture", &[]) == 0 || is_collapsed(this, 0) {
        return;
    }
    let view = runtime::send(this, "view", &[]);
    let toward = if is_mirrored(this) { -1.0 } else { 1.0 };
    let translation = motion_of(pan, "translationInView:", view).x;
    let moved = toward * translation;
    if property_get(this, "dragKind").unwrap_or(0) == 0 {
        if state == 2 && moved.abs() >= START {
            let at = motion_of(pan, "locationInView:", view).x - translation;
            let from_edge = if toward < 0.0 {
                size_of_screen(this).size.width - at
            } else {
                at
            };
            begin(this, moved, from_edge);
        }
        return;
    }
    let share = share_of(this, moved);
    if state == 2 {
        return preview(this, share);
    }
    if state == 3 || state == 4 {
        let speed = toward * motion_of(pan, "velocityInView:", view).x;
        let bringing = property_get(this, "dragKind") == Some(BRINGING);
        let finishes = state == 3
            && if bringing {
                share > FINISHING_SHARE || speed > FINISHING_SPEED
            } else {
                share < 1.0 - FINISHING_SHARE || speed < -FINISHING_SPEED
            };
        settle(this, bringing == finishes, finishes);
    }
}

// ----- Settling -----

/// Slides the columns to where they end up, then lays the screen out as it now is.
fn settle(split: Id, ends_shown: bool, changes: bool) {
    let change = answer_block(Box::new(move |_| {
        preview(split, if ends_shown { 1.0 } else { 0.0 });
    }));
    let done = answer_block(Box::new(move |_| {
        property_set(split, "dragKind", 0);
        if !changes {
            lay_out(split);
        } else if ends_shown {
            choose_mode(split, side_mode(split, 1));
        } else {
            choose_mode(split, SECONDARY_ONLY);
        }
    }));
    let views = runtime::class_named("UIView");
    let selector = runtime::sel("animateWithDuration:animations:completion:");
    if let Some(imp) = runtime::imp_for(views, selector) {
        // SAFETY: `+[UIView animateWithDuration:animations:completion:]`.
        let animate: extern "C" fn(Id, Sel, f64, usize, usize) = unsafe { std::mem::transmute(imp) };
        animate(views, selector, SECONDS, change, done);
    }
    mach::block_release(change as *mut _);
    mach::block_release(done as *mut _);
}
