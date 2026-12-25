//! `UIStackView`: lines its arranged views up in a row or column and sizes them.
//!
//! Used by `super::register`; `views::view` asks a stack to lay out again when an arranged view
//! hides, and `super::auto_layout` turns its settings into layout rules. Uses
//! `super::{auto_layout, helpers}`, `core_data::collections`, `graphics::geometry`,
//! `screens::views`, `shared`, `loader`, and `apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, the arranged list, `Arrangement` (what the layout
//! rules need to know), and the settings.

use super::auto_layout::{layout_changed, margins_of, place_by_rules};
use super::helpers::{get_float, get_id, set_float, view_class, Insets};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::views::view_state;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const VERTICAL: isize = 1;
const ALIGN_FILL: isize = 0;
const ALIGN_LEADING: isize = 1;
const ALIGN_FIRST_BASELINE: isize = 2;
const ALIGN_CENTER: isize = 3;
const ALIGN_LAST_BASELINE: isize = 5;
/// `UIStackViewSpacingUseDefault` and `UIStackViewSpacingUseSystem`.
const SPACING_USE_DEFAULT: f64 = f32::MAX as f64;
const SPACING_USE_SYSTEM: f64 = f32::MIN_POSITIVE as f64;
const SYSTEM_SPACING: f64 = 8.0;

/// Registers `UIStackView` and its two spacing constants.
pub(super) fn register(registry: &mut Registry) {
    registry.data(
        "UIStackViewSpacingUseDefault",
        leak(SPACING_USE_DEFAULT) as *const f64 as usize,
    );
    registry.data(
        "UIStackViewSpacingUseSystem",
        leak(SPACING_USE_SYSTEM) as *const f64 as usize,
    );
    let class = view_class("UIStackView", "UIView");
    methods(
        class,
        &[
            ("initWithArrangedSubviews:", init_with_views as usize),
            ("arrangedSubviews", arranged_subviews as usize),
            ("addArrangedSubview:", add_arranged as usize),
            ("insertArrangedSubview:atIndex:", insert_arranged as usize),
            ("removeArrangedSubview:", remove_arranged as usize),
            ("willRemoveSubview:", will_remove as usize),
            ("axis", axis as usize),
            ("setAxis:", set_axis as usize),
            ("distribution", distribution as usize),
            ("setDistribution:", set_distribution as usize),
            ("alignment", alignment as usize),
            ("setAlignment:", set_alignment as usize),
            ("spacing", spacing as usize),
            ("setSpacing:", set_spacing as usize),
            ("setCustomSpacing:afterView:", set_custom_spacing as usize),
            ("customSpacingAfterView:", custom_spacing as usize),
            ("isBaselineRelativeArrangement", baseline_relative as usize),
            ("setBaselineRelativeArrangement:", set_baseline_relative as usize),
            ("isLayoutMarginsRelativeArrangement", margins_relative as usize),
            ("setLayoutMarginsRelativeArrangement:", set_margins_relative as usize),
        ],
    );
}

/// The arranged views, first to last.
fn arranged(this: Id) -> Vec<Id> {
    collections::array_items(get_id(this, "arranged"))
}

fn keep_arranged(this: Id, views: &[Id]) {
    property_set_object(this, "arranged", collections::array_from(views));
    relayout(this);
}

fn relayout(this: Id) {
    layout_changed(this);
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn arranged_subviews(this: Id, _: Sel) -> Id {
    collections::array_from(&arranged(this))
}

/// Puts `view` at `index` among the arranged views, moving it if it is one already.
fn place(this: Id, view: Id, index: usize) {
    let mut views = arranged(this);
    views.retain(|&other| other != view);
    views.insert(index.min(views.len()), view);
    if view_state(view).superview != this {
        runtime::send(this, "addSubview:", &[view]);
    }
    property_set(view, "stackedIn", this as u64);
    place_by_rules(view);
    keep_arranged(this, &views);
}

extern "C" fn add_arranged(this: Id, _: Sel, view: Id) {
    if view != 0 && !arranged(this).contains(&view) {
        place(this, view, usize::MAX);
    }
}

extern "C" fn insert_arranged(this: Id, _: Sel, view: Id, index: usize) {
    if view != 0 {
        place(this, view, index);
    }
}

/// Stops arranging `view`; it stays a subview, as on an iPhone.
extern "C" fn remove_arranged(this: Id, _: Sel, view: Id) {
    let mut views = arranged(this);
    if views.contains(&view) {
        property_set(view, "stackedIn", 0);
        views.retain(|&other| other != view);
        keep_arranged(this, &views);
    }
}

extern "C" fn will_remove(this: Id, selector: Sel, view: Id) {
    remove_arranged(this, selector, view);
}

extern "C" fn init_with_views(this: Id, _: Sel, list: Id) -> Id {
    let this = super::control_parts::view_init(this, Rect::default());
    for view in collections::array_items(list) {
        add_arranged(this, 0, view);
    }
    this
}

// ----- What the rules need to know -----

/// `UIStackViewDistribution`: how a stack shares its length out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Distribution {
    Fill,
    FillEqually,
    FillProportionally,
    EqualSpacing,
    EqualCentering,
}

/// `UIStackViewAlignment`: where the views stand across the stack.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Align {
    Fill,
    Near,
    Middle,
    Far,
    FirstBaseline,
    LastBaseline,
}

pub(super) struct ArrangedView {
    pub(super) id: Id,
    pub(super) hidden: bool,
    pub(super) gap_after: f64,
}

/// A stack view as `super::auto_layout` sees it. Directions are 0 across and 1 down.
pub(super) struct Arrangement {
    pub(super) id: Id,
    pub(super) axis: usize,
    pub(super) distribution: Distribution,
    pub(super) align: Align,
    pub(super) views: Vec<ArrangedView>,
    /// The room kept free at the start and at the end of each direction.
    pub(super) near: [f64; 2],
    pub(super) far: [f64; 2],
}

pub(super) fn arrangement(this: Id) -> Arrangement {
    let vertical = axis(this, 0) == VERTICAL;
    let edges = if margins_relative(this, 0) {
        margins_of(this)
    } else {
        Insets::default()
    };
    let views = arranged(this).into_iter().map(|view| ArrangedView {
        id: view,
        hidden: property_get(view, "hidden").unwrap_or(0) != 0,
        gap_after: gap_after(this, view),
    });
    Arrangement {
        id: this,
        axis: usize::from(vertical),
        distribution: match distribution(this, 0) {
            1 => Distribution::FillEqually,
            2 => Distribution::FillProportionally,
            3 => Distribution::EqualSpacing,
            4 => Distribution::EqualCentering,
            _ => Distribution::Fill,
        },
        align: match alignment(this, 0) {
            ALIGN_FILL => Align::Fill,
            ALIGN_LEADING => Align::Near,
            ALIGN_CENTER => Align::Middle,
            // Lines of text only stand beside each other in a row.
            ALIGN_FIRST_BASELINE if !vertical => Align::FirstBaseline,
            ALIGN_LAST_BASELINE if !vertical => Align::LastBaseline,
            _ => Align::Far,
        },
        views: views.collect(),
        near: [edges.left, edges.top],
        far: [edges.right, edges.bottom],
    }
}

fn gap_after(this: Id, view: Id) -> f64 {
    match get_float(view, "stackSpacingAfter", SPACING_USE_DEFAULT) {
        SPACING_USE_DEFAULT => spacing(this, 0),
        SPACING_USE_SYSTEM => SYSTEM_SPACING,
        own => own,
    }
}

// ----- Settings -----

extern "C" fn axis(this: Id, _: Sel) -> isize {
    property_get(this, "stackAxis").unwrap_or(0) as isize
}

extern "C" fn set_axis(this: Id, _: Sel, value: isize) {
    property_set(this, "stackAxis", value as u64);
    relayout(this);
}

extern "C" fn distribution(this: Id, _: Sel) -> isize {
    property_get(this, "stackDistribution").unwrap_or(0) as isize
}

extern "C" fn set_distribution(this: Id, _: Sel, value: isize) {
    property_set(this, "stackDistribution", value as u64);
    relayout(this);
}

extern "C" fn alignment(this: Id, _: Sel) -> isize {
    property_get(this, "stackAlignment").unwrap_or(0) as isize
}

extern "C" fn set_alignment(this: Id, _: Sel, value: isize) {
    property_set(this, "stackAlignment", value as u64);
    relayout(this);
}

extern "C" fn spacing(this: Id, _: Sel) -> f64 {
    get_float(this, "stackSpacing", 0.0)
}

extern "C" fn set_spacing(this: Id, _: Sel, value: f64) {
    set_float(this, "stackSpacing", value);
    relayout(this);
}

extern "C" fn set_custom_spacing(this: Id, _: Sel, value: f64, view: Id) {
    set_float(view, "stackSpacingAfter", value);
    relayout(this);
}

extern "C" fn custom_spacing(_this: Id, _: Sel, view: Id) -> f64 {
    get_float(view, "stackSpacingAfter", SPACING_USE_DEFAULT)
}

extern "C" fn baseline_relative(this: Id, _: Sel) -> bool {
    property_get(this, "baselineRelative").unwrap_or(0) != 0
}

extern "C" fn set_baseline_relative(this: Id, _: Sel, on: u8) {
    property_set(this, "baselineRelative", u64::from(on != 0));
}

extern "C" fn margins_relative(this: Id, _: Sel) -> bool {
    property_get(this, "marginsRelative").unwrap_or(0) != 0
}

extern "C" fn set_margins_relative(this: Id, _: Sel, on: u8) {
    property_set(this, "marginsRelative", u64::from(on != 0));
    relayout(this);
}
