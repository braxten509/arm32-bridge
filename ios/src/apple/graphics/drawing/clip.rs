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
    shares: Option<Shares>,
}

/// The shares of a box, which may be a part of the box they were worked out for.
#[derive(Clone)]
struct Shares {
    values: Arc<Vec<f32>>,
    /// Where the box's lowest row starts, and how far apart its rows are.
    start: usize,
    stride: usize,
}

impl Shares {
    fn of_rows(values: Vec<f32>, stride: usize) -> Option<Shares> {
        let is_box = values.iter().all(|share| *share == 1.0);
        (!is_box).then(|| Shares {
            values: Arc::new(values),
            start: 0,
            stride,
        })
    }
}

impl Clip {
    /// Everything within a box.
    pub(super) fn of_box((across, up): (Range<usize>, Range<usize>)) -> Clip {
        let shares = None;
        Clip { across, up, shares }
    }

    pub(super) fn is_box(&self) -> bool {
        self.shares.is_none()
    }

    pub(super) fn share(&self, x: usize, y: usize) -> f32 {
        if !self.across.contains(&x) || !self.up.contains(&y) {
            return 0.0;
        }
        match &self.shares {
            Some(shares) => shares.values[shares.start + (y - self.up.start) * shares.stride + x - self.across.start],
            None => 1.0,
        }
    }

    /// The shares of one row of the box, or `None` when all of it may be drawn on.
    pub(super) fn shares_of_row(&self, y: usize) -> Option<&[f32]> {
        let shares = self.shares.as_ref()?;
        let start = shares.start + y.checked_sub(self.up.start)? * shares.stride;
        shares.values.get(start..start + self.across.len())
    }

    /// What is left of the clip in a box of whole pixels.
    pub(super) fn cut_to(&self, (across, up): &(Range<usize>, Range<usize>)) -> Clip {
        let (across, up) = (meet(across, &self.across), meet(up, &self.up));
        if across.is_empty() || up.is_empty() {
            return Clip::default();
        }
        let shares = self.shares.as_ref().map(|shares| Shares {
            values: shares.values.clone(),
            start: shares.start + (up.start - self.up.start) * shares.stride + across.start - self.across.start,
            stride: shares.stride,
        });
        Clip { across, up, shares }
    }

    /// The clip with each pixel's share made smaller by `mask`, which holds the rows of `across` and `up`.
    ///
    /// Nothing outside the mask's box is left.
    pub(super) fn masked(&self, across: &Range<usize>, up: &Range<usize>, mask: &[f32]) -> Clip {
        let (columns, rows) = (meet(across, &self.across), meet(up, &self.up));
        if columns.is_empty() || rows.is_empty() || mask.len() != across.len() * up.len() {
            return Clip::default();
        }
        let mut shares = Vec::with_capacity(columns.len() * rows.len());
        for y in rows.clone() {
            let start = (y - up.start) * across.len();
            let row = &mask[start + columns.start - across.start..start + columns.end - across.start];
            match self.shares_of_row(y) {
                Some(old) => {
                    let old = &old[columns.start - self.across.start..];
                    shares.extend(row.iter().zip(old).map(|(share, old)| share * old));
                }
                None => shares.extend_from_slice(row),
            }
        }
        Clip::from_shares(columns, rows, shares)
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
        let mut shares = Vec::with_capacity(across.len() * up.len());
        for y in up.clone() {
            let row = (y - cover.bottom) * cover.width;
            let row = &cover.shares[row + across.start - cover.left..row + across.end - cover.left];
            match old.and_then(|old| Some(&old.shares_of_row(y)?[across.start - old.across.start..])) {
                Some(old) => shares.extend(row.iter().zip(old).map(|(share, old)| share.min(1.0) * old)),
                None => shares.extend(row.iter().map(|share| share.min(1.0))),
            }
        }
        Clip::from_shares(across, up, shares)
    }

    /// Builds a clip directly from an owned share buffer covering `(across, up)` without copying.
    pub(super) fn from_shares(across: Range<usize>, up: Range<usize>, shares: Vec<f32>) -> Clip {
        if across.is_empty() || up.is_empty() {
            return Clip::default();
        }
        let shares = Shares::of_rows(shares, across.len());
        Clip { across, up, shares }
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

    /// Makes the active clip smaller by `mask`, which holds the shares of a box, its lowest row first.
    pub(in crate::apple::graphics::drawing) fn clip_to_mask(
        &mut self,
        (across, up): &(Range<usize>, Range<usize>),
        mask: &[f32],
    ) {
        let whole = Clip::of_box((0..self.width, 0..self.height));
        let clip = self.state.clip.as_ref().unwrap_or(&whole);
        self.state.clip = Some(clip.masked(across, up, mask));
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
