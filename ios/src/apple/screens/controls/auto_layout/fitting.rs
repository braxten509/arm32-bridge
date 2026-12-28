//! `systemLayoutSizeFittingSize:`: how large a view has to be for what is in it.
//!
//! Used by `super::register`. Uses
//! `super::{gathering, holding, own_sizes, passes, solve, tableau}`, `super::super::helpers`,
//! `crate::apple::{graphics::geometry, screens::views, shared}` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `fitting_size`, and the methods.

use std::cell::Cell;

use rustc_hash::FxHashSet;

use super::super::helpers::class_is;
use super::gathering::{Gathering, Source, Tie};
use super::own_sizes::{alignment_insets_of, layout_own_size, size_that_fits};
use super::places::Part;
use super::tableau::{Relation, Sum};
use super::{passes, solve};
use crate::apple::graphics::geometry::Size;
use crate::apple::screens::views::{screen_points, view_state};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UILayoutPriorityFittingSizeLevel`: weaker than any wish of the views inside.
const FITTING: f64 = 50.0;
/// The classes that ask for a size of their own.
const SIZES_ITSELF: [&str; 9] = [
    "UILabel",
    "UIControl",
    "UIImageView",
    "UIProgressView",
    "UIActivityIndicatorView",
    "UISearchBar",
    "UIToolbar",
    "UITabBar",
    "UIPickerView",
];
/// Rounding errors smaller than this do not count as another pixel.
const PIXEL_ERROR: f64 = 1e-3;

/// Gives `UIView` the methods that ask for a fitting size.
pub(super) fn register() {
    methods(
        runtime::class_named("UIView"),
        &[
            ("systemLayoutSizeFittingSize:", fitting as usize),
            (
                "systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:",
                fitting_with as usize,
            ),
        ],
    );
}

/// The size `view` takes when it is wished to be `wanted`, with a strength for each direction.
pub(in crate::apple::screens) fn fitting_size(view: Id, wanted: Size, strengths: [f64; 2]) -> Size {
    match worked_out(view, wanted, strengths) {
        (size, true) => size,
        (size, false) => size_without_rules(view, wanted, size),
    }
}

/// As `fitting_size`, but nothing when no rule says anything of the view's own width or height.
pub(in crate::apple::screens) fn told_size(view: Id, wanted: Size, strengths: [f64; 2]) -> Option<Size> {
    let (size, is_told) = worked_out(view, wanted, strengths);
    is_told.then_some(size)
}

/// The size the rules and the view's own size lead to, and whether a rule names its width or height.
fn worked_out(view: Id, wanted: Size, strengths: [f64; 2]) -> (Size, bool) {
    passes::update_rules(view, 0);
    let insets = alignment_insets_of(view);
    // As Apple's: the wish is for what the insets leave, so a view asked to be 100 wide becomes wider by them.
    let target = [wanted.width, wanted.height];
    let is_told = Cell::new(false);
    let wish = |gathering: &mut Gathering| {
        let sizes = gathering.places.of(view).length;
        let rules = gathering.lines.iter().filter(|line| line.source != Source::OwnSize);
        let named = rules.flat_map(|line| &line.sum.shares);
        let mut parts = named.map(|&(unknown, _)| gathering.places.unknowns[unknown]);
        is_told.set(parts.any(|(item, part)| item == view && matches!(part, Part::Length(_))));
        for ((size, wanted), strength) in sizes.into_iter().zip(target).zip(strengths) {
            let sum = size.plus(&Sum::number(wanted), -1.0);
            gathering.line(sum, Relation::Equal, strength, Tie::FirstYields);
        }
    };
    let mut found = solve::work_out(view, view, wish, &mut FxHashSet::default());
    let scale = screen_points().2.max(1.0);
    let whole = |value: f64| ((value * scale - PIXEL_ERROR).ceil() / scale).max(0.0);
    let size = found.size_of(view);
    let size = Size {
        width: whole(size.width + insets.left + insets.right),
        height: whole(size.height + insets.top + insets.bottom),
    };
    (size, is_told.get())
}

/// Without rules that name its size: what a view says fits, or what its own size leads to once rules place it.
fn size_without_rules(view: Id, wanted: Size, worked_out: Size) -> Size {
    if class_is(view, "UINavigationBar") {
        return Size::default();
    }
    if class_is(view, "UIStackView") {
        return worked_out;
    }
    if !view_state(view).automatic.placed_by_rules {
        return size_that_fits(view, wanted);
    }
    let sizes_itself = SIZES_ITSELF.iter().any(|class| class_is(view, class));
    if !sizes_itself {
        return view_state(view).frame.size;
    }
    let own = layout_own_size(view);
    if own.width >= 0.0 || own.height >= 0.0 {
        return worked_out;
    }
    size_that_fits(view, wanted)
}

extern "C" fn fitting(this: Id, _: Sel, wanted: Size) -> Size {
    fitting_size(this, wanted, [FITTING; 2])
}

extern "C" fn fitting_with(this: Id, _: Sel, wanted: Size, across: f32, down: f32) -> Size {
    fitting_size(this, wanted, [across, down].map(f64::from))
}
