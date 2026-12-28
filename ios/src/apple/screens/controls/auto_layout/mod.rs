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

pub(in crate::apple::screens) use fitting::{fitting_size, told_size};
pub(in crate::apple::screens) use guides::{bounds_of, keyboard_layout_changed};
pub(in crate::apple::screens) use holding::{adopt_rules, has_rules_in_subtree, layout_changed, place_by_rules};
pub use holding::{ended, geometry_changed, joined, leaving, offset_changed, own_size_changed};
pub(in crate::apple::screens) use margins::{
    controller_respects_changed, has_own_margins, has_usual_margins, margins_of, set_usual_margins,
    system_minimum_margins,
};
pub(in crate::apple::screens::controls) use own_sizes::picture_frame_size;
pub(in crate::apple::screens) use own_sizes::set_strengths;
pub use passes::{place_children, refresh, take_own_size};
pub(super) use tracking::padding_over as keyboard_dismiss_padding;

pub use crate::apple::screens::views::state::LayoutNotes;

/// Registers the rule, anchor and guide classes and the layout methods of views.
///
/// Every control has to be there already: some get sizes of their own.
pub fn register_layout() {
    rules::register();
    conflict::register();
    anchors::register();
    guides::register();
    tracking::register();
    holding::register();
    own_sizes::register();
    fitting::register();
}
