//! Where a canvas may be drawn on: a box of whole pixels, and a share for each of them if the clip's edge needs it.
//!
//! Used by `super::{canvas_state, canvas_paint, canvas_bitmap, context_extras}` and `shapes`. Uses
//! `shapes::Cover` only.
//!
//! Most programs clip to upright boxes, which cost nothing beyond looking at fewer pixels.
//!
//! Main parts, in order: `Clip`, and a canvas's limits.

use std::ops::Range;
use std::sync::Arc;

use super::shapes::Cover;
use super::Canvas;

/// Rows are counted from the bottom.
#[derive(Clone, Default)]
pub(super) struct Clip {
    pub(super) across: Range<usize>,
    pub(super) up: Range<usize>,
    /// How much of each pixel of the box may be drawn on; everything if there are none.
    shares: Option<Arc<Vec<f32>>>,
}

impl Clip {
    pub(super) fn is_box(&self) -> bool {
        self.shares.is_none()
    }

    pub(super) fn share(&self, x: usize, y: usize) -> f32 {
        if !self.across.contains(&x) || !self.up.contains(&y) {
            return 0.0;
        }
        match &self.shares {
            Some(shares) => shares[(y - self.up.start) * self.across.len() + x - self.across.start],
            None => 1.0,
        }
    }

    /// The part of a shape that `old`, if there is one, lets be drawn on.
    pub(super) fn of_cover(cover: &Cover, old: Option<&Clip>) -> Clip {
        let shape = Clip {
            across: cover.left..cover.left + cover.width,
            up: cover.bottom..cover.bottom + cover.height(),
            shares: None,
        };
        let (across, up) = match old {
            Some(old) => (meet(&shape.across, &old.across), meet(&shape.up, &old.up)),
            None => (shape.across, shape.up),
        };
        if across.is_empty() || up.is_empty() {
            return Clip::default();
        }
        let old = old.filter(|old| !old.is_box());
        let mut shares = Vec::with_capacity(across.len() * up.len());
        for y in up.clone() {
            let row = (y - cover.bottom) * cover.width;
            let row = &cover.shares[row + across.start - cover.left..row + across.end - cover.left];
            match old {
                Some(old) => shares.extend(
                    across
                        .clone()
                        .zip(row)
                        .map(|(x, share)| share.min(1.0) * old.share(x, y)),
                ),
                None => shares.extend(row.iter().map(|share| share.min(1.0))),
            }
        }
        let is_box = shares.iter().all(|share| *share == 1.0);
        Clip {
            across,
            up,
            shares: (!is_box).then(|| Arc::new(shares)),
        }
    }
    /// Builds a clip directly from an owned share buffer covering `(across, up)` without copying.
    pub(super) fn from_shares(across: Range<usize>, up: Range<usize>, shares: Vec<f32>) -> Clip {
        if across.is_empty() || up.is_empty() {
            return Clip::default();
        }
        let is_box = shares.iter().all(|share| *share == 1.0);
        Clip {
            across,
            up,
            shares: (!is_box).then(|| Arc::new(shares)),
        }
    }
}

fn meet(one: &Range<usize>, other: &Range<usize>) -> Range<usize> {
    one.start.max(other.start)..one.end.min(other.end)
}

impl Canvas {
    /// The columns, and the rows from the bottom, that may be drawn on at all.
    pub(super) fn limits(&self) -> (Range<usize>, Range<usize>) {
        match &self.state.clip {
            Some(clip) => (meet(&clip.across, &(0..self.width)), meet(&clip.up, &(0..self.height))),
            None => (0..self.width, 0..self.height),
        }
    }

    /// Whether every pixel within the limits may be drawn on fully.
    pub(super) fn is_clipped_to_box(&self) -> bool {
        self.state.clip.as_ref().is_none_or(Clip::is_box)
    }
}
