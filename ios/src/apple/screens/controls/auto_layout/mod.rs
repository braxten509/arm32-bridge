//! Automatic screen layout (Apple's Auto Layout): views placed by rules instead of by hand.
//!
//! Used by `super::register`, `super::stack_view`, controls whose own size can change,
//! `crate::apple::screens::views` (layout passes, joining and leaving the tree) and
//! `crate::apple::screens::storyboard`. Uses `super::helpers`, `crate::apple::{core_data, shared}`
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the submodules, `LayoutNotes` (what each view remembers), and `register`.
//!
//! - `rules`, `formats`, `anchors`, `guides`: what games write rules with.
//! - `holding`: which view holds a rule, and when things have to be worked out again.
//! - `places`, `own_sizes`, `stacks`, `gathering`: rules as sums of unknown numbers.
//! - `tableau`, `solve`: finding the numbers. `passes`, `fitting`: using them.

mod anchors;
mod conflict;
mod fitting;
mod formats;
mod gathering;
mod guides;
mod holding;
mod margins;
mod own_sizes;
mod passes;
mod places;
mod rules;
mod solve;
mod stacks;
mod tableau;
mod tracking;

use rustc_hash::FxHashSet;

pub(in crate::apple::screens) use fitting::{fitting_size, told_size};
pub(in crate::apple::screens) use guides::{bounds_of, keyboard_layout_changed};
pub(in crate::apple::screens) use holding::{adopt_rules, has_rules_in_subtree, layout_changed, place_by_rules};
pub(crate) use holding::{ended, geometry_changed, joined, leaving, offset_changed, own_size_changed};
pub(in crate::apple::screens) use margins::{
    controller_respects_changed, has_own_margins, has_usual_margins, margins_of, set_usual_margins,
    system_minimum_margins,
};
pub(in crate::apple::screens::controls) use own_sizes::picture_frame_size;
pub(in crate::apple::screens) use own_sizes::set_strengths;
pub(crate) use passes::{place_children, refresh, take_own_size};
pub(super) use tracking::padding_over as keyboard_dismiss_padding;

use crate::apple::graphics::geometry::Rect;
use crate::apple_objects::runtime::Id;

/// What a view remembers for automatic layout.
pub struct LayoutNotes {
    /// Rules place the view: `translatesAutoresizingMaskIntoConstraints` is off.
    pub(super) placed_by_rules: bool,
    /// The active rules the view holds, first to last (kept references).
    pub(super) rules: Vec<Id>,
    /// Where the rules put the view, in its superview.
    pub(super) place: Option<Rect>,
    /// The same before rounding to pixels: left, top, width, height.
    pub(super) numbers: [f64; 4],
    /// `-updateConstraints` has to be called before the next layout.
    pub(super) wants_update: bool,
    /// Some rule counts on this hand-placed view's frame.
    pub(super) frame_counts: bool,
    /// Some rule counts on how far this scroll view is scrolled.
    pub(super) offset_counts: bool,
    /// Its place is being given to it right now.
    pub(super) moving: bool,
    /// Only for a topmost view: something changed since its tree was last worked out.
    pub(super) stale: bool,
    /// Only for a topmost view: its tree is being worked out right now.
    pub(super) working: bool,
    /// Only for a topmost view: marks of the groups of rules worked out last time.
    pub(super) solved: FxHashSet<u64>,
}

impl LayoutNotes {
    pub(in crate::apple::screens) fn is_placed_by_rules(&self) -> bool {
        self.placed_by_rules
    }

    pub(in crate::apple::screens) fn has_rules(&self) -> bool {
        !self.rules.is_empty()
    }
}

impl Default for LayoutNotes {
    fn default() -> LayoutNotes {
        LayoutNotes {
            placed_by_rules: false,
            rules: Vec::new(),
            place: None,
            numbers: [0.0; 4],
            wants_update: true,
            frame_counts: false,
            offset_counts: false,
            moving: false,
            stale: false,
            working: false,
            solved: FxHashSet::default(),
        }
    }
}

/// Registers the rule, anchor and guide classes and the layout methods of views.
///
/// Every control has to be there already: some get sizes of their own.
pub(crate) fn register_layout() {
    rules::register();
    conflict::register();
    anchors::register();
    guides::register();
    tracking::register();
    holding::register();
    own_sizes::register();
    fitting::register();
}
