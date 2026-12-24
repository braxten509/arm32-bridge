//! `UIStackView`: lines its arranged views up in a row or column and sizes them.
//!
//! Used by `super::register`; `views::view` and `labels` ask a stack to lay out again when an
//! arranged view hides or its text changes. Uses `super::{helpers, stack_sizes}`,
//! `core_data::collections`, `graphics::geometry`, `screens::views`, `shared`, `loader`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, the arranged list, sizes of the arranged views,
//! layout, and the settings.
//!
//! There is no Auto Layout solver: the stack sets frames itself. A view's size comes from its
//! intrinsic or fitting size; a plain view counts as sizeless and keeps the frame it was added with
//! only where the distribution needs a number.

use super::helpers::{call_rect, get_float, get_id, set_float, view_class, Insets};
use super::stack_sizes::{placed, Distribution, Piece};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect, Size, IDENTITY};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::views::{image_points, view_state};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const VERTICAL: isize = 1;
const ALIGN_FILL: isize = 0;
const ALIGN_LEADING: isize = 1;
const ALIGN_FIRST_BASELINE: isize = 2;
const ALIGN_CENTER: isize = 3;
/// `layoutMargins` of a new view, on every side.
const DEFAULT_MARGIN: f64 = 8.0;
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
            ("layoutSubviews", layout as usize),
            ("systemLayoutSizeFittingSize:", fitting_size as usize),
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
            ("layoutMargins", margins as usize),
            ("setLayoutMargins:", set_margins as usize),
            ("directionalLayoutMargins", margins as usize),
            ("setDirectionalLayoutMargins:", set_margins as usize),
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
    if property_get(view, "stackedIn") != Some(this as u64) {
        // The size it arrived with stands in for a plain view's size.
        let size = view_state(view).frame.size;
        set_float(view, "stackedWidth", size.width);
        set_float(view, "stackedHeight", size.height);
    }
    if view_state(view).superview != this {
        runtime::send(this, "addSubview:", &[view]);
    }
    property_set(view, "stackedIn", this as u64);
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

/// Whether `view` only has `UIView`'s `sizeThatFits:`, so no size of its own.
fn is_plain(view: Id) -> bool {
    let selector = runtime::sel("sizeThatFits:");
    let own = runtime::imp_for(view, selector);
    let plain = runtime::class_named("UIView");
    let base = lock().lookup(plain, selector);
    own == base
}

fn is_stack(view: Id) -> bool {
    let class = lock().class_of(view);
    let stack = runtime::class_named("UIStackView");
    lock().is_subclass(class, stack)
}

fn is_image_view(view: Id) -> bool {
    let class = lock().class_of(view);
    let images = runtime::class_named("UIImageView");
    lock().is_subclass(class, images)
}

/// The size `view` asks for, and whether it has one of its own.
fn natural(view: Id) -> (Size, bool) {
    if is_stack(view) {
        return (fitted(view), true);
    }
    let remembered = Size {
        width: get_float(view, "stackedWidth", 0.0),
        height: get_float(view, "stackedHeight", 0.0),
    };
    let fitting = if is_image_view(view) {
        let image = runtime::send(view, "image", &[]);
        (image != 0).then(|| image_points(image))
    } else if is_plain(view) {
        None
    } else {
        Some(send_size(view, "sizeThatFits:"))
    };
    let intrinsic = intrinsic(view);
    let has_intrinsic = intrinsic.width >= 0.0 || intrinsic.height >= 0.0;
    let pick = |intrinsic: f64, fitting: Option<f64>, remembered: f64| {
        if intrinsic >= 0.0 {
            intrinsic
        } else {
            fitting.unwrap_or(remembered)
        }
    };
    let size = Size {
        width: pick(intrinsic.width, fitting.map(|size| size.width), remembered.width),
        height: pick(intrinsic.height, fitting.map(|size| size.height), remembered.height),
    };
    (size, has_intrinsic || fitting.is_some())
}

fn intrinsic(view: Id) -> Size {
    let selector = runtime::sel("intrinsicContentSize");
    match runtime::imp_for(view, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Id, Sel) -> Size = unsafe { std::mem::transmute(implementation) };
            function(view, selector)
        }
        None => Size {
            width: -1.0,
            height: -1.0,
        },
    }
}

/// Sends a size-taking, size-returning message with no limit on the size.
fn send_size(view: Id, name: &str) -> Size {
    let selector = runtime::sel(name);
    match runtime::imp_for(view, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Id, Sel, Size) -> Size = unsafe { std::mem::transmute(implementation) };
            function(view, selector, Size::default())
        }
        None => Size::default(),
    }
}

fn priority(view: Id, name: &str, axis: isize) -> f32 {
    let selector = runtime::sel(name);
    match runtime::imp_for(view, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Id, Sel, isize) -> f32 = unsafe { std::mem::transmute(implementation) };
            function(view, selector, axis)
        }
        None => 0.0,
    }
}

/// The arranged views that take room.
fn shown(this: Id) -> Vec<Id> {
    let mut views = arranged(this);
    views.retain(|&view| property_get(view, "hidden").unwrap_or(0) == 0);
    views
}

fn gap_after(this: Id, view: Id) -> f64 {
    match get_float(view, "stackSpacingAfter", SPACING_USE_DEFAULT) {
        SPACING_USE_DEFAULT => spacing(this, 0),
        SPACING_USE_SYSTEM => SYSTEM_SPACING,
        own => own,
    }
}

fn used_margins(this: Id) -> Insets {
    if margins_relative(this, 0) {
        margins(this, 0)
    } else {
        Insets::default()
    }
}

/// The size that holds every shown view at its natural size.
fn fitted(this: Id) -> Size {
    let vertical = axis(this, 0) == VERTICAL;
    let views = shown(this);
    let (mut along, mut across, mut longest) = (0.0, 0.0f64, 0.0f64);
    for (index, &view) in views.iter().enumerate() {
        let (size, _) = natural(view);
        let (length, breadth) = if vertical {
            (size.height, size.width)
        } else {
            (size.width, size.height)
        };
        along += length;
        longest = longest.max(length);
        across = across.max(breadth);
        if index + 1 < views.len() {
            along += gap_after(this, view);
        }
    }
    if Distribution::from_number(distribution(this, 0)) == Distribution::FillEqually && !views.is_empty() {
        let gaps: f64 = views[..views.len() - 1].iter().map(|&view| gap_after(this, view)).sum();
        along = longest * views.len() as f64 + gaps;
    }
    let edges = used_margins(this);
    let (width, height) = if vertical { (across, along) } else { (along, across) };
    if views.is_empty() {
        return Size::default();
    }
    Size {
        width: width + edges.left + edges.right,
        height: height + edges.top + edges.bottom,
    }
}

extern "C" fn fitting_size(this: Id, _: Sel, _target: Size) -> Size {
    fitted(this)
}

extern "C" fn layout(this: Id, _: Sel) {
    let vertical = axis(this, 0) == VERTICAL;
    let edges = used_margins(this);
    let bounds = view_state(this).frame.size;
    let area = Rect::new(
        edges.left,
        edges.top,
        (bounds.width - edges.left - edges.right).max(0.0),
        (bounds.height - edges.top - edges.bottom).max(0.0),
    );
    let views = shown(this);
    let sizes: Vec<(Size, bool)> = views.iter().map(|&view| natural(view)).collect();
    let along_axis = isize::from(vertical);
    let pieces: Vec<Piece> = views
        .iter()
        .zip(&sizes)
        .map(|(&view, &(size, sized))| Piece {
            natural: if vertical { size.height } else { size.width },
            sized,
            hugging: priority(view, "contentHuggingPriorityForAxis:", along_axis),
            compression: priority(view, "contentCompressionResistancePriorityForAxis:", along_axis),
            gap_after: gap_after(this, view),
        })
        .collect();
    let length = if vertical { area.size.height } else { area.size.width };
    let breadth = if vertical { area.size.width } else { area.size.height };
    let spots = placed(Distribution::from_number(distribution(this, 0)), &pieces, length);
    let across = alignment(this, 0);
    for ((&view, &(size, _)), &(offset, extent)) in views.iter().zip(&sizes).zip(&spots) {
        let own = if vertical { size.width } else { size.height };
        let (cross_offset, cross_extent) = match across {
            ALIGN_FILL => (0.0, breadth),
            // Baselines are taken as the top or bottom edge.
            ALIGN_LEADING | ALIGN_FIRST_BASELINE => (0.0, own),
            ALIGN_CENTER => ((breadth - own) / 2.0, own),
            _ => (breadth - own, own),
        };
        let frame = if vertical {
            Rect::new(
                area.origin.x + cross_offset,
                area.origin.y + offset,
                cross_extent,
                extent,
            )
        } else {
            Rect::new(
                area.origin.x + offset,
                area.origin.y + cross_offset,
                extent,
                cross_extent,
            )
        };
        set_placed(view, frame);
    }
}

/// Moves a view into its place; a transformed view gets bounds and centre, as `frame` would skew it.
fn set_placed(view: Id, frame: Rect) {
    if view_state(view).transform == IDENTITY {
        call_rect(view, "setFrame:", frame);
    } else {
        let origin = view_state(view).bounds_origin;
        call_rect(
            view,
            "setBounds:",
            Rect {
                origin,
                size: frame.size,
            },
        );
        send_struct(
            view,
            "setCenter:",
            Point {
                x: frame.origin.x + frame.size.width / 2.0,
                y: frame.origin.y + frame.size.height / 2.0,
            },
        );
    }
}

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

extern "C" fn margins(this: Id, _: Sel) -> Insets {
    Insets {
        top: get_float(this, "marginTop", DEFAULT_MARGIN),
        left: get_float(this, "marginLeft", DEFAULT_MARGIN),
        bottom: get_float(this, "marginBottom", DEFAULT_MARGIN),
        right: get_float(this, "marginRight", DEFAULT_MARGIN),
    }
}

extern "C" fn set_margins(this: Id, _: Sel, value: Insets) {
    set_float(this, "marginTop", value.top);
    set_float(this, "marginLeft", value.left);
    set_float(this, "marginBottom", value.bottom);
    set_float(this, "marginRight", value.right);
    relayout(this);
}
