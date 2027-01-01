//! Compositing-scope helpers for GPU layers in the UIKit/Core Animation picture walk.
//!
//! Used by `super::walk` when deciding whether a full-screen GPU layer can stay on the direct
//! bottom-window fast path over a plain backdrop and when cutting covered UIKit pictures out of
//! the current compositing scope without corrupting enclosing or sibling group/clip boundaries.
//!
//! Uses `super::{resolve, types, walk}` and `crate::apple::graphics::geometry`.
//!
//! Main parts, in order: `is_scope_marker`, `outside`, `backdrop_is_plain_or_empty`, and
//! `cut_covered_in_scope`.

use super::resolve::COLOR_PREFIX;
use super::types::{
    Picture, CUT_MARK, END_MARK, GROUP_MARK, MASK_MARK, TRANSITION_END_MARK, TRANSITION_MARK, UNCUT_MARK,
};
use super::walk::{meet, screen_box};
use crate::apple::graphics::geometry::Rect;

fn is_scope_marker(path: &str) -> bool {
    path == GROUP_MARK
        || path == MASK_MARK
        || path == END_MARK
        || path == UNCUT_MARK
        || path == TRANSITION_END_MARK
        || path.starts_with(CUT_MARK)
        || path.starts_with(TRANSITION_MARK)
}

/// The parts of `area` outside `hole` (a part of it): the bands above and
/// below it, then left and right of it, the empty ones left out.
fn outside(area: Rect, hole: Rect) -> Vec<Rect> {
    let (left, top) = (area.origin.x, area.origin.y);
    let (right, bottom) = (left + area.size.width, top + area.size.height);
    let (hole_left, hole_top) = (hole.origin.x, hole.origin.y);
    let (hole_right, hole_bottom) = (hole_left + hole.size.width, hole_top + hole.size.height);
    [
        Rect::new(left, top, area.size.width, hole_top - top),
        Rect::new(left, hole_bottom, area.size.width, bottom - hole_bottom),
        Rect::new(left, hole_top, hole_left - left, hole.size.height),
        Rect::new(hole_right, hole_top, right - hole_right, hole.size.height),
    ]
    .into_iter()
    .filter(|band| band.size.width > 0.0 && band.size.height > 0.0)
    .collect()
}

/// Returns `true` when everything already emitted behind `covered` is empty or plain solid color fills.
pub(super) fn backdrop_is_plain_or_empty(out: &[Picture], covered: Rect) -> bool {
    let mut nested = 0usize;
    let mut seen_color: Option<&str> = None;
    for picture in out {
        if picture.path == GROUP_MARK || picture.path.starts_with(CUT_MARK) {
            nested += 1;
            continue;
        }
        if picture.path == END_MARK || picture.path == UNCUT_MARK {
            nested = nested.saturating_sub(1);
            continue;
        }
        if is_scope_marker(&picture.path) {
            continue;
        }
        let shown = meet(
            screen_box(picture.place, Rect::new(0.0, 0.0, picture.area.0, picture.area.1)),
            picture.clip,
        );
        let overlap = meet(shown, covered);
        if overlap.size.width <= 0.0 || overlap.size.height <= 0.0 {
            continue;
        }
        if nested > 0 || !picture.path.starts_with(COLOR_PREFIX) {
            return false;
        }
        if let Some(previous) = seen_color {
            let covers_all = (overlap.size.width - covered.size.width).abs() <= 0.5
                && (overlap.size.height - covered.size.height).abs() <= 0.5;
            if previous != picture.path.as_str() && !covers_all {
                return false;
            }
        }
        seen_color = Some(&picture.path);
    }
    true
}

/// Cuts `covered` out of earlier pictures in the current compositing scope without corrupting group boundaries.
pub(super) fn cut_covered_in_scope(out: &mut Vec<Picture>, covered: Rect, fullscreen_opaque: bool) {
    let mut open_scopes = Vec::new();
    for (index, picture) in out.iter().enumerate() {
        if picture.path == GROUP_MARK || picture.path.starts_with(CUT_MARK) {
            open_scopes.push(index + 1);
        } else if picture.path == END_MARK || picture.path == UNCUT_MARK {
            open_scopes.pop();
        }
    }
    let scope_start = open_scopes.last().copied().unwrap_or(0);
    let tail = out.split_off(scope_start);
    let mut nested = 0usize;
    for picture in tail {
        if picture.path == GROUP_MARK || picture.path.starts_with(CUT_MARK) {
            nested += 1;
            if !fullscreen_opaque {
                out.push(picture);
            }
            continue;
        }
        if picture.path == END_MARK || picture.path == UNCUT_MARK {
            nested = nested.saturating_sub(1);
            if !fullscreen_opaque {
                out.push(picture);
            }
            continue;
        }
        if picture.path.starts_with(TRANSITION_MARK) || picture.path == TRANSITION_END_MARK {
            out.push(picture);
            continue;
        }
        if nested > 0 {
            if !fullscreen_opaque {
                out.push(picture);
            }
            continue;
        }
        if is_scope_marker(&picture.path) {
            out.push(picture);
            continue;
        }
        let shown = meet(
            screen_box(picture.place, Rect::new(0.0, 0.0, picture.area.0, picture.area.1)),
            picture.clip,
        );
        let met = meet(shown, covered);
        if met.size.width <= 0.0 || met.size.height <= 0.0 {
            out.push(picture);
        } else {
            out.extend(outside(shown, met).into_iter().map(|piece| Picture {
                clip: piece,
                ..picture.clone()
            }));
        }
    }
}
