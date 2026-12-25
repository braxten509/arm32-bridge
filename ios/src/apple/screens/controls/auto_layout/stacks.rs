//! The rules a `UIStackView` makes for the views it arranges.
//!
//! Used by `super::gathering`. Uses `super::{gathering, places, own_sizes, rules, tableau}`,
//! `super::super::stack_view` for its settings, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `add_rules`, the rules along the stack for each of its five ways to share
//! out room, and the rules across it.
//!
//! The rules were worked out from how an iPhone places views in our own test stacks.

use super::super::helpers::get_id;
use super::super::stack_view::{arrangement, Align, Arrangement, Distribution};
use super::gathering::{Gathering, Tie};
use super::own_sizes::own_size;
use super::places::Place;
use super::rules::{FIRST_BASELINE, LAST_BASELINE};
use super::tableau::{Relation, Sum};
use crate::apple_objects::runtime::Id;

/// Just below "must": a stack's own sharing out, which a rule of the game may overrule.
const NEARLY_MUST: f64 = 999.0;
/// Weaker than any wish of a view: a stack is no longer than it has to be.
const SNUG: f64 = 49.0;
/// Just above it: a view without a size of its own is no longer than it has to be.
const EMPTY: f64 = 49.5;
/// The weakest wish, for what is left open otherwise.
const FAINT: f64 = 1.0;
const HALF: f64 = 0.5;

/// Whether a stack view arranges `view`.
pub(super) fn arranges(view: Id) -> bool {
    get_id(view, "stackedIn") != 0
}

fn end(place: &Place, axis: usize) -> Sum {
    place.start[axis].clone().plus(&place.length[axis], 1.0)
}

fn middle(place: &Place, axis: usize) -> Sum {
    place.start[axis].clone().plus(&place.length[axis], HALF)
}

/// Adds the rules of the stack view `stack`.
pub(super) fn add_rules(gathering: &mut Gathering, stack: Id) {
    let arranged = arrangement(stack);
    let whole = gathering.places.of(stack);
    along(gathering, &arranged, &whole);
    across(gathering, &arranged, &whole);
}

/// Places the views one after another.
fn along(gathering: &mut Gathering, stack: &Arrangement, whole: &Place) {
    let axis = stack.axis;
    let near = Sum::number(stack.near[axis]);
    let mut shown: Vec<(Id, Place, f64)> = Vec::new();
    for view in &stack.views {
        let place = gathering.places.of(view.id);
        if view.hidden {
            // A hidden view takes no room; it waits in the middle of the gap.
            let before = shown.last().map_or(near.clone(), |(_, last, gap)| {
                end(last, axis).plus(&Sum::number(gap * HALF), 1.0)
            });
            gathering.must(place.length[axis].clone(), Relation::Equal);
            gathering.must(place.start[axis].clone().plus(&before, -1.0), Relation::Equal);
        } else {
            shown.push((view.id, place, view.gap_after));
        }
    }
    let (Some(first), Some(last)) = (shown.first(), shown.last()) else {
        for length in &whole.length {
            gathering.line(length.clone(), Relation::Equal, SNUG, Tie::FirstYields);
        }
        return;
    };
    gathering.must(first.1.start[axis].clone().plus(&near, -1.0), Relation::Equal);
    let mut first_gap: Option<Sum> = None;
    let mut first_step: Option<Sum> = None;
    for pair in shown.windows(2) {
        let (before, after) = (&pair[0], &pair[1]);
        let gap = after.1.start[axis].clone().plus(&end(&before.1, axis), -1.0);
        let more = gap.clone().plus(&Sum::number(before.2), -1.0);
        match stack.distribution {
            Distribution::EqualSpacing => {
                gathering.must(more.clone(), Relation::AtLeast);
                gathering.line(more, Relation::AtMost, SNUG, Tie::FirstYields);
                match &first_gap {
                    Some(first) => gathering.must(gap.plus(first, -1.0), Relation::Equal),
                    None => first_gap = Some(gap),
                }
            }
            Distribution::EqualCentering => {
                gathering.must(more.clone(), Relation::AtLeast);
                gathering.line(more, Relation::AtMost, SNUG, Tie::FirstYields);
                let step = middle(&after.1, axis).plus(&middle(&before.1, axis), -1.0);
                match &first_step {
                    Some(first) => {
                        let uneven = step.plus(first, -1.0);
                        gathering.line(uneven, Relation::Equal, NEARLY_MUST, Tie::FirstYields);
                    }
                    None => first_step = Some(step),
                }
            }
            _ => gathering.must(more, Relation::Equal),
        }
    }
    let far = whole.length[axis].clone().plus(&Sum::number(stack.far[axis]), -1.0);
    gathering.must(end(&last.1, axis).plus(&far, -1.0), Relation::Equal);
    share_out(gathering, stack, &shown, far.plus(&near, -1.0));
}

/// Says how long the views are next to each other. `room` is the length between the margins.
fn share_out(gathering: &mut Gathering, stack: &Arrangement, shown: &[(Id, Place, f64)], room: Sum) {
    let axis = stack.axis;
    let wanted = |view: Id| {
        let size = own_size(view);
        [size.width, size.height][axis].max(0.0)
    };
    let equal = |gathering: &mut Gathering, strength| {
        for (_, place, _) in &shown[1..] {
            let uneven = place.length[axis].clone().plus(&shown[0].1.length[axis], -1.0);
            gathering.line(uneven, Relation::Equal, strength, Tie::LastYields);
        }
    };
    match stack.distribution {
        Distribution::Fill => {}
        Distribution::FillEqually => equal(gathering, super::rules::MUST),
        Distribution::FillProportionally => {
            let lengths: Vec<f64> = shown.iter().map(|&(view, ..)| wanted(view)).collect();
            let gaps: f64 = shown[..shown.len() - 1].iter().map(|(_, _, gap)| gap).sum();
            let total = lengths.iter().sum::<f64>() + gaps;
            if total <= 0.0 || lengths.iter().all(|&length| length == 0.0) {
                equal(gathering, NEARLY_MUST);
                return;
            }
            for ((_, place, _), length) in shown.iter().zip(lengths) {
                if length > 0.0 {
                    let off = place.length[axis].clone().plus(&room, -length / total);
                    gathering.line(off, Relation::Equal, NEARLY_MUST, Tie::LastYields);
                }
            }
        }
        // Views without a size of their own leave the room to the gaps.
        Distribution::EqualSpacing | Distribution::EqualCentering => {
            for (view, place, _) in shown {
                if wanted(*view) == 0.0 {
                    let length = place.length[axis].clone();
                    gathering.line(length, Relation::Equal, EMPTY, Tie::FirstYields);
                }
            }
        }
    }
}

/// Lines the views up across the stack.
fn across(gathering: &mut Gathering, stack: &Arrangement, whole: &Place) {
    let axis = 1 - stack.axis;
    let near = Sum::number(stack.near[axis]);
    let far = whole.length[axis].clone().plus(&Sum::number(stack.far[axis]), -1.0);
    let mut first_baseline: Option<Sum> = None;
    for view in &stack.views {
        let place = gathering.places.of(view.id);
        let start = place.start[axis].clone().plus(&near, -1.0);
        let rest = end(&place, axis).plus(&far, -1.0);
        match stack.align {
            Align::Fill => {
                gathering.must(start, Relation::Equal);
                gathering.must(rest, Relation::Equal);
                continue;
            }
            Align::Near => {
                gathering.must(start, Relation::Equal);
                gathering.must(rest, Relation::AtMost);
            }
            Align::Far => {
                gathering.must(rest, Relation::Equal);
                gathering.must(start, Relation::AtLeast);
            }
            Align::Middle => {
                gathering.must(start.clone().plus(&rest, 1.0), Relation::Equal);
                gathering.must(start, Relation::AtLeast);
                let size = own_size(view.id);
                if [size.width, size.height][axis] <= 0.0 {
                    gathering.line(place.length[axis].clone(), Relation::Equal, EMPTY, Tie::FirstYields);
                }
            }
            Align::FirstBaseline | Align::LastBaseline => {
                let first = stack.align == Align::FirstBaseline;
                let attribute = if first { FIRST_BASELINE } else { LAST_BASELINE };
                let line = gathering.places.side(view.id, attribute, stack.id);
                match &first_baseline {
                    Some(other) => gathering.must(line.plus(other, -1.0), Relation::Equal),
                    None => first_baseline = Some(line),
                }
                gathering.must(start.clone(), Relation::AtLeast);
                gathering.must(rest.clone(), Relation::AtMost);
                let loose = if first { rest } else { start };
                gathering.line(loose, Relation::Equal, FAINT, Tie::FirstYields);
            }
        }
    }
    if stack.align != Align::Fill {
        gathering.line(whole.length[axis].clone(), Relation::AtMost, SNUG, Tie::FirstYields);
    }
}
