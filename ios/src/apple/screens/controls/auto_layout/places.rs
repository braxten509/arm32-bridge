//! Where views and guides are, as sums of numbers that are known and numbers still to be found.
//!
//! Used by `super::{gathering, stacks, solve, holding}`. Uses `super::{guides, holding, rules}`,
//! `super::own_sizes`, `super::tableau::Sum`, `super::super::helpers`,
//! `crate::apple::screens::views` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Unknown`, `Place`, `Places` (all places of one tree), and
//! `Places::side`, which reads one side of an item in the numbers of a view around it.
//!
//! A place is told in its superview's numbers, as frames are. A side seen from a view further out
//! adds up the places in between.

use rustc_hash::FxHashMap;

use super::super::helpers::class_is;
use super::super::tabs::covered_below;
use super::guides::{self, GuideKind};
use super::holding::view_of;
use super::own_sizes;
use super::rules::*;
use super::tableau::Sum;
use crate::apple::screens::views::{view_state, view_state_raw};
use crate::apple_objects::runtime::Id;

/// The most superviews followed, against views that hold each other.
const MOST_PARENTS: usize = 256;
const HALF: f64 = 0.5;

/// Which number of an item is to be found: a frame's four, or a scroll view's content size.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Part {
    Start(usize),
    Length(usize),
    Content(usize),
}

/// A start and a length for each direction: across (0) and down (1).
#[derive(Clone)]
pub(super) struct Place {
    pub(super) start: [Sum; 2],
    pub(super) length: [Sum; 2],
}

impl Place {
    fn known(start: [f64; 2], length: [f64; 2]) -> Place {
        Place {
            start: start.map(Sum::number),
            length: length.map(Sum::number),
        }
    }
}

/// The direction a side or size belongs to: 0 across, 1 down.
pub(super) fn axis_of(attribute: isize) -> usize {
    usize::from(matches!(
        attribute,
        TOP | BOTTOM
            | HEIGHT
            | CENTER_Y
            | LAST_BASELINE
            | FIRST_BASELINE
            | TOP_MARGIN
            | BOTTOM_MARGIN
            | CENTER_Y_IN_MARGINS
    ))
}

/// The places of every item of one tree of views.
#[derive(Default)]
pub(super) struct Places {
    /// What each unknown number of the sums stands for.
    pub(super) unknowns: Vec<(Id, Part)>,
    places: FxHashMap<Id, Place>,
    contents: FxHashMap<Id, [Sum; 2]>,
    /// A view whose size is to be found whatever placed it (see `super::fitting`).
    pub(super) fitted: Id,
}

impl Places {
    fn unknown(&mut self, item: Id, part: Part) -> Sum {
        self.unknowns.push((item, part));
        Sum::unknown(self.unknowns.len() - 1)
    }

    fn all_unknown(&mut self, item: Id) -> Place {
        let start = [0, 1].map(|axis| self.unknown(item, Part::Start(axis)));
        let length = [0, 1].map(|axis| self.unknown(item, Part::Length(axis)));
        Place { start, length }
    }

    /// The place of a view or guide in the view around it.
    pub(super) fn of(&mut self, item: Id) -> Place {
        if let Some(place) = self.places.get(&item) {
            return place.clone();
        }
        let place = if class_is(item, "UILayoutGuide") {
            self.of_guide(item)
        } else {
            self.of_view(item)
        };
        self.places.insert(item, place.clone());
        place
    }

    fn of_view(&mut self, view: Id) -> Place {
        let state = view_state(view);
        if view == self.fitted {
            let length = [0, 1].map(|axis| self.unknown(view, Part::Length(axis)));
            return Place {
                start: [0.0, 0.0].map(Sum::number),
                length,
            };
        }
        let frame = state.frame;
        if state.automatic.placed_by_rules && state.superview != 0 {
            return self.all_unknown(view);
        }
        let insets = own_sizes::alignment_insets_of(view);
        if state.automatic.placed_by_rules {
            // In no other view, only its size is to be found.
            return Place {
                start: [frame.origin.x + insets.left, frame.origin.y + insets.top].map(Sum::number),
                length: [0, 1].map(|axis| self.unknown(view, Part::Length(axis))),
            };
        }
        view_state_raw(view).automatic.frame_counts = true;
        Place::known(
            [frame.origin.x + insets.left, frame.origin.y + insets.top],
            [
                frame.size.width - insets.left - insets.right,
                frame.size.height - insets.top - insets.bottom,
            ],
        )
    }

    fn of_guide(&mut self, guide: Id) -> Place {
        let owner = view_of(guide);
        let inside = |places: &mut Places, near: [f64; 2], far: [f64; 2]| {
            let whole = places.of(owner);
            Place {
                start: near.map(Sum::number),
                length: [0, 1].map(|axis| {
                    whole.length[axis]
                        .clone()
                        .plus(&Sum::number(near[axis] + far[axis]), -1.0)
                }),
            }
        };
        match guides::kind(guide) {
            _ if owner == 0 => Place::known([0.0; 2], [0.0; 2]),
            GuideKind::Own => self.all_unknown(guide),
            GuideKind::Whole => inside(self, [0.0; 2], [0.0, covered_below(owner)]),
            GuideKind::Margins => {
                let margins = super::margins::margins_of(owner);
                inside(self, [margins.left, margins.top], [margins.right, margins.bottom])
            }
            GuideKind::Top | GuideKind::Bottom => {
                let whole = self.of(owner);
                // The bottom guide is as long as what a floating tab bar covers.
                let covered = match guides::kind(guide) {
                    GuideKind::Bottom => covered_below(owner),
                    _ => 0.0,
                };
                let down = match guides::kind(guide) {
                    GuideKind::Bottom => whole.length[1].clone().plus(&Sum::number(covered), -1.0),
                    _ => Sum::default(),
                };
                Place {
                    start: [Sum::default(), down],
                    length: [whole.length[0].clone(), Sum::number(covered)],
                }
            }
            GuideKind::Keyboard => {
                let bounds = guides::bounds_of(owner);
                let overlap = guides::keyboard_overlap(owner, bounds);
                let left = overlap.origin.x - bounds.origin.x;
                let bottom = bounds.origin.y + bounds.size.height - overlap.origin.y - overlap.size.height;
                let mut place = inside(self, [left, 0.0], [bounds.size.width - left - overlap.size.width, 0.0]);
                place.start[1] = place.length[1]
                    .clone()
                    .plus(&Sum::number(bottom + overlap.size.height), -1.0);
                place.length[1] = Sum::number(overlap.size.height);
                place
            }
            GuideKind::ScrollContent => Place {
                start: [0.0; 2].map(Sum::number),
                length: self.content_of(owner),
            },
            GuideKind::ScrollFrame => {
                let mut place = inside(self, [0.0; 2], [0.0; 2]);
                let offset = self.offset_of(owner);
                place.start = offset.map(Sum::number);
                place
            }
        }
    }

    /// The size of what a scroll view scrolls over, found from the rules inside it.
    pub(super) fn content_of(&mut self, scroll: Id) -> [Sum; 2] {
        if let Some(content) = self.contents.get(&scroll) {
            return content.clone();
        }
        let content = [0, 1].map(|axis| self.unknown(scroll, Part::Content(axis)));
        self.contents.insert(scroll, content.clone());
        content
    }

    fn offset_of(&mut self, scroll: Id) -> [f64; 2] {
        view_state_raw(scroll).automatic.offset_counts = true;
        let origin = view_state(scroll).bounds_origin;
        [origin.x, origin.y]
    }

    /// Where `item` starts and how long it is along `axis`, in the numbers of `around`.
    fn span(&mut self, item: Id, axis: usize, around: Id) -> (Sum, Sum) {
        let is_guide = class_is(item, "UILayoutGuide");
        if item == around && !is_guide {
            // The view itself: its inside starts at its alignment inset. A scroll view means what it scrolls over.
            if class_is(item, "UIScrollView") {
                return (Sum::default(), self.content_of(item)[axis].clone());
            }
            let insets = own_sizes::alignment_insets_of(item);
            let near = if axis == 0 { insets.left } else { insets.top };
            return (Sum::number(near), self.of(item).length[axis].clone());
        }
        let place = self.of(item);
        let mut start = place.start[axis].clone();
        let mut parent = if is_guide {
            view_of(item)
        } else {
            view_state(item).superview
        };
        for _ in 0..MOST_PARENTS {
            if parent == around || parent == 0 {
                break;
            }
            let parent_insets = own_sizes::alignment_insets_of(parent);
            let near = if axis == 0 {
                parent_insets.left
            } else {
                parent_insets.top
            };
            start.add(&self.of(parent).start[axis], 1.0);
            start.constant -= near;
            if class_is(parent, "UIScrollView") {
                start.constant -= self.offset_of(parent)[axis];
            }
            parent = view_state(parent).superview;
        }
        (start, place.length[axis].clone())
    }

    /// One side, center line or size of `item`, in the numbers of `around`.
    pub(super) fn side(&mut self, item: Id, attribute: isize, around: Id) -> Sum {
        let axis = axis_of(attribute);
        if matches!(attribute, WIDTH | HEIGHT) {
            return self.of(item).length[axis].clone();
        }
        if matches!(attribute, FIRST_BASELINE | LAST_BASELINE) {
            let shown = own_sizes::line_view(item, attribute == LAST_BASELINE);
            if shown != 0 {
                return self.side(shown, attribute, around);
            }
        }
        let (start, length) = self.span(item, axis, around);
        let margins = super::margins::margins_of(view_of(item));
        let (near, far) = match axis {
            0 => (margins.left, margins.right),
            _ => (margins.top, margins.bottom),
        };
        let (share, more) = match attribute {
            RIGHT | TRAILING | BOTTOM => (1.0, 0.0),
            CENTER_X | CENTER_Y => (HALF, 0.0),
            LEFT_MARGIN | LEADING_MARGIN | TOP_MARGIN => (0.0, near),
            RIGHT_MARGIN | TRAILING_MARGIN | BOTTOM_MARGIN => (1.0, -far),
            CENTER_X_IN_MARGINS | CENTER_Y_IN_MARGINS => (HALF, (near - far) * HALF),
            FIRST_BASELINE => own_sizes::baseline(item, false),
            LAST_BASELINE => own_sizes::baseline(item, true),
            _ => (0.0, 0.0),
        };
        let mut side = start.plus(&length, share);
        side.constant += more;
        side
    }
}
