//! Collects everything that decides the layout of one tree of views, as sums that relate to zero.
//!
//! Used by `super::{solve, stacks}`. Uses `super::{holding, own_sizes, places, rules, stacks}`,
//! `super::tableau`, `crate::apple::screens::views` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Tie` (who gives way among equals), `Source` and `Line` (one rule), and
//! `Gathering` with `whole_tree`.

use rustc_hash::FxHashMap;

use super::super::helpers::class_is;
use super::holding;
use super::own_sizes::{layout_own_size, strength, wrapped_height, Strength};
use super::places::{Part, Place, Places};
use super::rules::{self, MUST};
use super::stacks;
use super::tableau::{Relation, Sum};
use crate::apple::graphics::geometry::Size;
use crate::apple::screens::views::view_state;
use crate::apple_objects::runtime::Id;

/// The most views inside one another that are looked at.
const DEEPEST: usize = 256;

/// Which of several equally strong wishes gives way when they cannot all come true.
///
/// Measured on an iPhone: it depends on the kind of wish.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Tie {
    /// The one told first gives way.
    FirstYields,
    /// The one told last gives way.
    LastYields,
}

/// Where a rule comes from.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Source {
    /// The game wants one side to be a plain number.
    PlainNumber,
    /// The size a view asks for itself.
    OwnSize,
    /// Any other rule: between two sides, or from a stack view.
    Other,
}

/// One rule: `sum` relates to zero.
pub(super) struct Line {
    pub(super) sum: Sum,
    pub(super) relation: Relation,
    /// `MUST` or more must hold; anything less is a wish.
    pub(super) strength: f64,
    pub(super) tie: Tie,
    pub(super) source: Source,
    /// Which view holds the rule, counted from the outermost.
    pub(super) holder: usize,
}

/// The rules of one tree and the numbers they are about.
#[derive(Default)]
pub(super) struct Gathering {
    pub(super) places: Places,
    pub(super) lines: Vec<Line>,
    /// How wide text with several lines came out last time, which decides its height.
    pub(super) wrapped: FxHashMap<Id, f64>,
    /// The `holder` of the rules now added.
    holder: usize,
}

impl Gathering {
    pub(super) fn line(&mut self, sum: Sum, relation: Relation, strength: f64, tie: Tie) {
        self.line_from(Source::Other, sum, relation, strength, tie);
    }

    fn line_from(&mut self, source: Source, sum: Sum, relation: Relation, strength: f64, tie: Tie) {
        self.lines.push(Line {
            sum,
            relation,
            strength,
            tie,
            source,
            holder: self.holder,
        });
    }

    /// Adds a rule that must hold.
    pub(super) fn must(&mut self, sum: Sum, relation: Relation) {
        self.line(sum, relation, MUST, Tie::FirstYields);
    }

    /// Collects the rules in the tree under `top`.
    pub(super) fn whole_tree(top: Id, fitted: Id, wrapped: FxHashMap<Id, f64>) -> Gathering {
        let mut gathering = Gathering {
            wrapped,
            ..Gathering::default()
        };
        gathering.places.fitted = fitted;
        let mut views = Vec::new();
        list_tree(top, 0, &mut views);
        // In the order the game turned them on, whichever view holds them.
        let mut rules: Vec<(u64, usize, Id)> = Vec::new();
        for (holder, &view) in views.iter().enumerate() {
            let held = view_state(view).automatic.rules.iter();
            rules.extend(held.map(|&rule| (holding::turn_of(rule), holder, rule)));
        }
        rules.sort_unstable();
        for (_, holder, rule) in rules {
            gathering.holder = holder;
            gathering.told(rule);
        }
        gathering.holder = views.len();
        for &view in &views {
            if class_is(view, "UIStackView") {
                stacks::add_rules(&mut gathering, view);
            }
        }
        views.retain(|&view| view == fitted || view_state(view).automatic.placed_by_rules);
        gathering.own_sizes(&views);
        gathering
    }

    /// Adds a rule the game told.
    fn told(&mut self, rule: Id) {
        let told = rules::read(rule);
        let (first, second) = (told.ends.first, told.ends.second);
        let around = holding::shared_parent(first.0, second.0);
        if first.0 == 0 || around == 0 {
            return;
        }
        let mut sum = self.places.side(first.0, first.1, around);
        sum.constant -= told.constant;
        let is_number = second.0 == 0 || second.1 == rules::NONE;
        if !is_number {
            let other = self.places.side(second.0, second.1, around);
            sum.add(&other, -told.multiplier);
        }
        let relation = match told.ends.relation {
            0 => Relation::Equal,
            less if less < 0 => Relation::AtMost,
            _ => Relation::AtLeast,
        };
        let source = if is_number { Source::PlainNumber } else { Source::Other };
        self.line_from(source, sum, relation, told.strength, Tie::FirstYields);
    }

    /// Adds the sizes views ask for themselves: no larger, and more strongly no smaller.
    ///
    /// The view that a rule names first comes first, which decides who gives way.
    fn own_sizes(&mut self, views: &[Id]) {
        let mut named: FxHashMap<(Id, usize), usize> = FxHashMap::default();
        for line in &self.lines {
            for &(unknown, _) in &line.sum.shares {
                let (item, part) = self.places.unknowns[unknown];
                if let Part::Start(axis) | Part::Length(axis) = part {
                    let next = named.len();
                    named.entry((item, axis)).or_insert(next);
                }
            }
        }
        let mut sizes: Vec<(usize, Id, usize, f64)> = Vec::new();
        for &view in views {
            let Size { width, mut height } = layout_own_size(view);
            if let Some(&wrapped) = self.wrapped.get(&view) {
                height = wrapped_height(view, wrapped);
            }
            for (axis, wanted) in [width, height]
                .into_iter()
                .enumerate()
                .filter(|&(_, wanted)| wanted >= 0.0)
            {
                let turn = named.get(&(view, axis)).copied().unwrap_or(usize::MAX);
                sizes.push((turn, view, axis, wanted));
            }
        }
        sizes.sort_by_key(|&(turn, ..)| turn);
        for (_, view, axis, wanted) in sizes {
            let Place { length, .. } = self.places.of(view);
            let sum = length[axis].clone().plus(&Sum::number(wanted), -1.0);
            let squeezed = if stacks::arranges(view) {
                Tie::FirstYields
            } else {
                Tie::LastYields
            };
            let hugs = strength(view, Strength::Hugging, axis);
            let resists = strength(view, Strength::Compression, axis);
            self.line_from(Source::OwnSize, sum.clone(), Relation::AtMost, hugs, Tie::FirstYields);
            self.line_from(Source::OwnSize, sum, Relation::AtLeast, resists, squeezed);
        }
    }
}

/// `view` and everything in it, outermost first.
fn list_tree(view: Id, depth: usize, list: &mut Vec<Id>) {
    if depth > DEEPEST {
        return;
    }
    list.push(view);
    for &child in &view_state(view).subviews {
        list_tree(child, depth + 1, list);
    }
}
