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

    /// The shares of one row of the box, or `None` when all of it may be drawn on.
    pub(super) fn shares_of_row(&self, y: usize) -> Option<&[f32]> {
        let start = y.checked_sub(self.up.start)? * self.across.len();
        self.shares.as_ref()?.get(start..start + self.across.len())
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

    /// Intersects the active clip with a full-canvas `mask` (`width * height`, rows from the bottom).
    pub(in crate::apple::graphics::drawing) fn clip_to_full_mask(&mut self, mask: &[f32]) {
        let (across, up) = self.limits();
        if across.is_empty() || up.is_empty() || mask.len() != self.width * self.height {
            self.state.clip = Some(Clip::default());
            return;
        }
        let mut shares = Vec::with_capacity(across.len() * up.len());
        for y in up.clone() {
            let row = y * self.width;
            for x in across.clone() {
                let current = self.state.clip.as_ref().map_or(1.0, |clip| clip.share(x, y));
                shares.push(mask[row + x] * current);
            }
        }
        self.state.clip = Some(Clip::from_shares(across, up, shares));
    }

    /// Replaces the active clip with a full-canvas `mask` and returns the previous clip.
    pub(in crate::apple::graphics::drawing) fn replace_clip_with_full_mask(&mut self, mask: Vec<f32>) -> Option<Clip> {
        let next = if mask.len() == self.width * self.height {
            Clip::from_shares(0..self.width, 0..self.height, mask)
        } else {
            Clip::default()
        };
        self.state.clip.replace(next)
    }
}
