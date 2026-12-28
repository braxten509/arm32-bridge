//! Works out a tree of views from its rules and remembers where each view goes.
//!
//! Used by `super::{passes, fitting}`. Uses `super::{gathering, guides, own_sizes, places, rules}`,
//! `super::tableau`, `crate::apple::screens::views`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Found` (the numbers), `work_out`, splitting rules into groups that do
//! not touch each other, one group's numbers, and `remember`.
//!
//! A group whose rules are the same as last time keeps its numbers, so a small change in a large
//! screen costs little.

use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};

use rustc_hash::{FxHashMap, FxHashSet, FxHasher};

use super::super::helpers::get_float;
use super::gathering::{Gathering, Line, Source, Tie};
use super::holding;
use super::own_sizes;
use super::places::Part;
use super::rules::MUST;
use super::tableau::{Relation, Sum, Tableau};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::views::{screen_points, set_needs_layout, view_state, view_state_raw};
use crate::apple_objects::runtime::{self, Id};

/// How much more an equally strong wish counts than its neighbour, to decide who gives way.
const TIE_STEP: f64 = 1e-6;
/// How much less than wanted a text's width has to be before its lines are broken again.
const NARROWER: f64 = 0.01;
/// How often a group is worked out again to keep sizes from going below zero.
const MOST_ROUNDS: usize = 4;
/// Room for rounding errors when a size is compared with zero.
const BELOW_ZERO: f64 = -1e-6;

/// After this many rules that cannot hold, no more are written to the log.
const MOST_CONFLICTS_LOGGED: usize = 20;

static CONFLICTS: AtomicUsize = AtomicUsize::new(0);

/// The numbers found for one tree.
pub(super) struct Found {
    gathering: Gathering,
    values: Vec<f64>,
    /// The unknowns some rule is about.
    named: FxHashSet<usize>,
}

impl Found {
    /// The number a sum comes to.
    fn total(&self, sum: &Sum) -> f64 {
        let parts = sum.shares.iter().map(|&(unknown, share)| self.values[unknown] * share);
        sum.constant + parts.sum::<f64>()
    }

    pub(super) fn size_of(&mut self, view: Id) -> Size {
        let length = self.gathering.places.of(view).length;
        Size {
            width: self.total(&length[0]),
            height: self.total(&length[1]),
        }
    }

    /// Whether any rule is about one of these numbers.
    fn any_named(&self, sums: &[Sum]) -> bool {
        let mut shares = sums.iter().flat_map(|sum| &sum.shares);
        shares.any(|(unknown, _)| self.named.contains(unknown))
    }
}

/// Finds every number of the tree under `top`. `fitted` is a view whose size is free (or 0),
/// `more` adds rules of its own, and `known` holds the groups that need no new look.
pub(super) fn work_out(top: Id, fitted: Id, more: impl Fn(&mut Gathering), known: &mut FxHashSet<u64>) -> Found {
    let mut seen = FxHashSet::default();
    let mut gathering = Gathering::whole_tree(top, fitted, FxHashMap::default());
    more(&mut gathering);
    let mut values = values_of(&gathering, known, &mut seen);
    // Text that got less width than it asked for takes more lines, which changes its height.
    let wrapped = wrapped_text(&gathering, &values);
    if !wrapped.is_empty() {
        gathering = Gathering::whole_tree(top, fitted, wrapped);
        more(&mut gathering);
        // Only the numbers found now are remembered.
        seen.clear();
        values = values_of(&gathering, known, &mut seen);
    }
    *known = seen;
    let named = gathering.lines.iter().flat_map(|line| &line.sum.shares);
    let named = named.map(|&(unknown, _)| unknown).collect();
    Found {
        gathering,
        values,
        named,
    }
}

/// Labels with several lines that are narrower than their text on one line, with that width.
fn wrapped_text(gathering: &Gathering, values: &[f64]) -> FxHashMap<Id, f64> {
    let unknowns = gathering.places.unknowns.iter().zip(values);
    unknowns
        .filter(|&(&(item, part), &width)| {
            part == Part::Length(0) && own_sizes::wraps(item) && width + NARROWER < own_sizes::own_size(item).width
        })
        .map(|(&(item, _), &width)| (item, width))
        .collect()
}

/// The number an unknown had last time.
fn remembered((item, part): (Id, Part)) -> f64 {
    let numbers = if holding::view_of(item) == item {
        view_state(item).automatic.numbers
    } else {
        super::guides::own_numbers(item)
    };
    match part {
        Part::Start(axis) => numbers[axis],
        Part::Length(axis) => numbers[2 + axis],
        Part::Content(axis) => get_float(item, ["contentSize.w", "contentSize.h"][axis], 0.0),
    }
}

// ----- Groups -----

/// Finds the group of an unknown, shortening the way for the next search.
fn group(groups: &mut [usize], unknown: usize) -> usize {
    let mut root = unknown;
    while groups[root] != root {
        groups[root] = groups[groups[root]];
        root = groups[root];
    }
    root
}

fn values_of(gathering: &Gathering, known: &FxHashSet<u64>, seen: &mut FxHashSet<u64>) -> Vec<f64> {
    let count = gathering.places.unknowns.len();
    let mut groups: Vec<usize> = (0..count).collect();
    for line in &gathering.lines {
        for pair in line.sum.shares.windows(2) {
            let (left, right) = (group(&mut groups, pair[0].0), group(&mut groups, pair[1].0));
            groups[left.max(right)] = left.min(right);
        }
    }
    let mut lines: Vec<Vec<&Line>> = (0..count).map(|_| Vec::new()).collect();
    for line in &gathering.lines {
        if let Some(&(unknown, _)) = line.sum.shares.first() {
            lines[group(&mut groups, unknown)].push(line);
        }
    }
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); count];
    for unknown in 0..count {
        members[group(&mut groups, unknown)].push(unknown);
    }
    let mut values = vec![0.0; count];
    for (lines, members) in lines.iter().zip(&members).filter(|(_, members)| !members.is_empty()) {
        let mark = mark_of(gathering, lines, members);
        seen.insert(mark);
        let found = if known.contains(&mark) {
            members
                .iter()
                .map(|&member| remembered(gathering.places.unknowns[member]))
                .collect()
        } else {
            numbers(gathering, lines, members)
        };
        for (&unknown, value) in members.iter().zip(found) {
            values[unknown] = value;
        }
    }
    values
}

/// A number that is the same as long as the rules and the views of a group are.
fn mark_of(gathering: &Gathering, lines: &[&Line], members: &[usize]) -> u64 {
    let mut hasher = FxHasher::default();
    for &member in members {
        gathering.places.unknowns[member].hash(&mut hasher);
    }
    for line in lines {
        (
            line.relation,
            line.tie,
            line.source,
            line.strength.to_bits(),
            line.sum.constant.to_bits(),
        )
            .hash(&mut hasher);
        for &(unknown, share) in &line.sum.shares {
            (gathering.places.unknowns[unknown], share.to_bits()).hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// The numbers of one group, in the order of `members`.
fn numbers(gathering: &Gathering, lines: &[&Line], members: &[usize]) -> Vec<f64> {
    let own: FxHashMap<usize, usize> = members
        .iter()
        .enumerate()
        .map(|(index, &member)| (member, index))
        .collect();
    let sums: Vec<Sum> = lines
        .iter()
        .map(|line| Sum {
            constant: line.sum.constant,
            shares: line
                .sum
                .shares
                .iter()
                .map(|&(unknown, share)| (own[&unknown], share))
                .collect(),
        })
        .collect();
    let mut strengths: Vec<f64> = lines
        .iter()
        .map(|line| line.strength)
        .filter(|&strength| strength < MUST)
        .collect();
    strengths.sort_by(|left, right| right.total_cmp(left));
    strengths.dedup();
    let weights = weights(lines, &sums);
    let is_length = |member: usize| !matches!(gathering.places.unknowns[member].1, Part::Start(_));
    // Of rules that cannot all hold, those of the outer views stay.
    let mut firm: Vec<(&&Line, &Sum)> = lines
        .iter()
        .zip(&sums)
        .filter(|(line, _)| line.strength >= MUST)
        .collect();
    firm.sort_by_key(|(line, _)| line.holder);
    let mut kept_up: Vec<usize> = Vec::new();
    let mut values = Vec::new();
    for _ in 0..MOST_ROUNDS {
        let mut tableau = Tableau::new(members.len(), strengths.len());
        for &(line, sum) in &firm {
            if !tableau.must(sum, line.relation) && CONFLICTS.fetch_add(1, Ordering::Relaxed) < MOST_CONFLICTS_LOGGED {
                crate::log!("automatic layout: a rule cannot hold beside the others and is left out");
            }
        }
        for &length in &kept_up {
            tableau.must(&Sum::unknown(length), Relation::AtLeast);
        }
        for ((line, sum), &weight) in lines.iter().zip(&sums).zip(&weights) {
            if line.strength < MUST {
                let level = strengths.partition_point(|&stronger| stronger > line.strength);
                tableau.wish(sum, line.relation, level, weight);
            }
        }
        tableau.settle();
        values = (0..members.len()).map(|unknown| tableau.value(unknown)).collect();
        let below: Vec<usize> = (0..members.len())
            .filter(|&unknown| {
                values[unknown] < BELOW_ZERO && is_length(members[unknown]) && !kept_up.contains(&unknown)
            })
            .collect();
        if below.is_empty() {
            break;
        }
        kept_up.extend(below);
    }
    values
}

/// How much each wish counts among those of its strength: nearly the same, so only ties differ.
fn weights(lines: &[&Line], sums: &[Sum]) -> Vec<f64> {
    let count = lines.len() as f64;
    // Several plain numbers wished for one length: the first of them counts most.
    let mut numbers_for: FxHashMap<usize, (usize, usize)> = FxHashMap::default();
    lines
        .iter()
        .zip(sums)
        .enumerate()
        .map(|(index, (line, sum))| {
            let mut place = match line.tie {
                Tie::FirstYields => index as f64,
                Tie::LastYields => count - index as f64,
            };
            if let ([(unknown, _)], Source::PlainNumber) = (sum.shares.as_slice(), line.source) {
                let (first, already) = numbers_for.entry(*unknown).or_insert((index, 0));
                *already += 1;
                place = *first as f64 - (*already - 1) as f64 / count;
            }
            1.0 + TIE_STEP * place
        })
        .collect()
}

// ----- Remembering -----

const HALF_ERROR: f64 = 1e-6;

/// Rounds a side to the nearest screen pixel, as an iPhone does with every side.
fn to_pixel(value: f64, scale: f64) -> f64 {
    if !value.is_finite() || !scale.is_finite() || scale <= 0.0 {
        return 0.0;
    }
    let pixels = value * scale;
    // A half that arithmetic left a hair short still counts as a half.
    (pixels + HALF_ERROR.copysign(pixels)).round() / scale + 0.0
}

/// Stores what was found on the views and guides, and has what moved laid out.
pub(super) fn remember(found: &mut Found) {
    let scale = screen_points().2.max(1.0);
    let items = found.gathering.places.unknowns.clone();
    for (item, part) in items {
        match part {
            Part::Start(0) => remember_place(found, item, scale),
            Part::Content(0) => remember_content(found, item, scale),
            Part::Length(0) if holding::view_of(item) == item && view_state(item).superview == 0 => {
                remember_size(found, item, scale);
            }
            _ => {}
        }
    }
}

fn remember_place(found: &mut Found, item: Id, scale: f64) {
    let place = found.gathering.places.of(item);
    // A view that no rule or size says anything about stays where it is.
    if !found.any_named(&place.start) && !found.any_named(&place.length) {
        return;
    }
    let numbers = [&place.start[0], &place.start[1], &place.length[0], &place.length[1]].map(|sum| found.total(sum));
    let is_guide = holding::view_of(item) != item;
    let raw_frame = if is_guide {
        numbers
    } else {
        let insets = own_sizes::alignment_insets_of(item);
        [
            numbers[0] - insets.left,
            numbers[1] - insets.top,
            numbers[2] + insets.left + insets.right,
            numbers[3] + insets.top + insets.bottom,
        ]
    };
    let [across, down] = [0, 1].map(|axis| {
        let near = to_pixel(raw_frame[axis], scale);
        (
            near,
            (to_pixel(raw_frame[axis] + raw_frame[2 + axis], scale) - near).max(0.0),
        )
    });
    let frame = Rect::new(across.0, down.0, across.1, down.1);
    if is_guide {
        super::guides::set_own_place(item, numbers, frame);
        return;
    }
    let notes = &mut view_state_raw(item).automatic;
    notes.numbers = numbers;
    notes.place = Some(frame);
    if !super::passes::is_in_place(item) {
        set_needs_layout(view_state(item).superview);
    }
}

/// Stores the size of a view that stands in no other. Its middle stays where it is.
fn remember_size(found: &mut Found, view: Id, scale: f64) {
    let length = found.gathering.places.of(view).length;
    if !found.any_named(&length) {
        return;
    }
    let insets = own_sizes::alignment_insets_of(view);
    let align_width = found.total(&length[0]);
    let align_height = found.total(&length[1]);
    let [width, height] = [
        to_pixel(align_width + insets.left + insets.right, scale).max(0.0),
        to_pixel(align_height + insets.top + insets.bottom, scale).max(0.0),
    ];
    let frame = view_state(view).frame;
    let (left, top) = (
        frame.origin.x + (frame.size.width - width) / 2.0,
        frame.origin.y + (frame.size.height - height) / 2.0,
    );
    let notes = &mut view_state_raw(view).automatic;
    notes.numbers = [left + insets.left, top + insets.top, align_width, align_height];
    notes.place = Some(Rect::new(left, top, width, height));
}

/// Gives a scroll view the size of what its rules put inside it.
fn remember_content(found: &mut Found, scroll: Id, scale: f64) {
    let content = found.gathering.places.content_of(scroll);
    let before = ["contentSize.w", "contentSize.h"].map(|key| get_float(scroll, key, 0.0));
    // Without a rule about either direction, the size the game gave stays.
    if !found.any_named(&content) {
        return;
    }
    let [width, height] = [0, 1].map(|axis| match found.any_named(&content[axis..=axis]) {
        true => to_pixel(found.total(&content[axis]), scale).max(0.0),
        false => 0.0,
    });
    if [width, height] != before {
        send_struct(scroll, "setContentSize:", Size { width, height });
        runtime::send(scroll, "setNeedsLayout", &[]);
    }
}
