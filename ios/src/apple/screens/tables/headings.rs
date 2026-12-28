//! `UITableViewHeaderFooterView`: the view that shows the title above or below a section.
//!
//! Used by `super::sections`. Uses `super::sizing`, `crate::apple::screens::{controls, views}`,
//! `crate::apple::shared::{object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the looks, `register`, what `super::sections` asks for (`titled`, `dress`,
//! `name`, `is_heading`, `measure_heading_view`), and the methods of the class.

use super::sections::Edge;
use super::sizing::{is_inset_grouped, modern_table_margins, round_pixel};
use super::{frame_of, get_id, is_instance, new_view, set_frame, string, CELL_CLASS_INSTANCE_SIZE};
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::{self, text_size};
use crate::apple::screens::views::{built_for_ios6, screen_points, view_state};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "UITableViewHeaderFooterView";
const REQUIRED_PRIORITY: f32 = 1000.0;
const FITTING_PRIORITY: f32 = 50.0;

/// How the headings of a kind of table look.
struct Look {
    /// The bar behind the title; `None` lets the table show through.
    bar: Option<[f64; 4]>,
    color: [f64; 4],
    size: f64,
    is_bold: bool,
    left: f64,
    in_capitals: bool,
}

/// Where the newer heading stands in `LOOKS`.
const NEWER_GROUPED_HEADER: usize = 4;

/// Plain and grouped tables since iOS 7, then plain and grouped tables of iOS 6, then the heading over a
/// group with the looks of iOS 26.
const LOOKS: [Look; 5] = [
    Look {
        bar: Some([0.97, 0.97, 0.97, 1.0]),
        color: [0.0, 0.0, 0.0, 1.0],
        size: 17.0,
        is_bold: true,
        left: 16.0,
        in_capitals: false,
    },
    Look {
        bar: None,
        color: [0.43, 0.43, 0.45, 1.0],
        size: 13.0,
        is_bold: false,
        left: 16.0,
        in_capitals: true,
    },
    Look {
        bar: Some([0.64, 0.69, 0.73, 0.95]),
        color: [1.0, 1.0, 1.0, 1.0],
        size: 18.0,
        is_bold: true,
        left: 12.0,
        in_capitals: false,
    },
    Look {
        bar: None,
        color: [0.3, 0.34, 0.42, 1.0],
        size: 17.0,
        is_bold: true,
        left: 19.0,
        in_capitals: false,
    },
    // Larger, bold, and not in capitals.
    Look {
        bar: None,
        color: [60.0 / 255.0, 60.0 / 255.0, 67.0 / 255.0, 0.6],
        size: 17.0,
        is_bold: true,
        left: 16.0,
        in_capitals: false,
    },
];
/// `UIFontDescriptorTraitBold`.
const BOLD: isize = 2;
/// The room between a grouped table's title and its rows.
const GROUPED_ROOM: f64 = 7.0;

pub(super) fn register() {
    define_class(CLASS, "UIView", CELL_CLASS_INSTANCE_SIZE);
    let class = runtime::class_named(CLASS);
    methods(class, &controls::heading_parts());
    methods(
        class,
        &[
            ("initWithReuseIdentifier:", init_with_name as usize),
            ("detailTextLabel", detail_label as usize),
            ("layoutSubviews", lay_out as usize),
            ("prepareForReuse", prepare as usize),
            ("systemLayoutSizeFittingSize:", heading_fitting as usize),
            (
                "systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:",
                heading_fitting_with as usize,
            ),
        ],
    );
}

pub(super) fn is_heading(view: Id) -> bool {
    is_instance(view, CLASS)
}

/// Gives a heading the name it is asked for by.
pub(super) fn name(view: Id, identifier: Id) {
    property_set_object(view, "reuseIdentifier", identifier);
}

/// A new heading that shows `title`.
pub(super) fn titled(title: Id) -> Id {
    let view = new_view(CLASS, Rect::default());
    enable_margin_preservation(view);
    runtime::send(runtime::send(view, "textLabel", &[]), "setText:", &[title]);
    view
}

/// Measures a custom section header or footer view at `width` points.
pub(super) fn measure_heading_view(view: Id, width: f64) -> f64 {
    let current = frame_of(view);
    if (current.size.width - width).abs() > 1e-4 {
        set_frame(
            view,
            Rect::new(current.origin.x, current.origin.y, width, current.size.height),
        );
    }
    let selector = runtime::sel("systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:");
    if let Some(implementation) = runtime::imp_for(view, selector) {
        let function: extern "C" fn(Id, Sel, Size, f32, f32) -> Size = unsafe { std::mem::transmute(implementation) };
        let fitted = function(
            view,
            selector,
            Size { width, height: 0.0 },
            REQUIRED_PRIORITY,
            FITTING_PRIORITY,
        );
        if fitted.height.is_finite() && fitted.height > 0.0 {
            return fitted.height;
        }
    }
    frame_of(view).size.height
}

/// Gives a heading the look of its table, before the game hears that it will be shown.
///
/// A heading the game made itself (`is_ours` is false) keeps the letters and colors the game gave it.
pub(super) fn dress(view: Id, title: Id, grouped: bool, edge: Edge, is_ours: bool) {
    if !is_heading(view) {
        return;
    }
    enable_margin_preservation(view);
    let which = if grouped && edge == Edge::Header && newer_looks() {
        NEWER_GROUPED_HEADER
    } else {
        usize::from(built_for_ios6()) * 2 + usize::from(grouped)
    };
    let look = &LOOKS[which];
    property_set(view, "headingLook", which as u64 + 1);
    property_set(view, "headingBelow", u64::from(edge == Edge::Footer));
    if let (Some(bar), true) = (
        look.bar,
        get_id(view, "backgroundView") == 0 && get_id(view, "background") == 0,
    ) {
        runtime::send(view, "setBackgroundColor:", &[controls::color_of(bar)]);
    }
    runtime::send(view, "setNeedsLayout", &[]);
    if title == 0 && get_id(view, "textLabel") == 0 {
        return;
    }
    let label = runtime::send(view, "textLabel", &[]);
    if title != 0 && (is_ours || get_id(label, "text") == 0) {
        runtime::send(label, "setText:", &[title]);
    }
    let text = get_id(label, "text");
    if text != 0 && look.in_capitals && edge == Edge::Header {
        let capitals = string::get(text).to_uppercase();
        runtime::send(label, "setText:", &[string::make(&capitals)]);
    }
    if grouped && !built_for_ios6() && is_ours {
        runtime::send(label, "setNumberOfLines:", &[0]);
    }
    if is_ours || get_id(label, "font") == 0 {
        let traits = if look.is_bold { BOLD } else { 0 };
        runtime::send(label, "setFont:", &[controls::system_font(traits, look.size)]);
    }
    if is_ours || get_id(label, "textColor") == 0 {
        runtime::send(label, "setTextColor:", &[controls::color_of(look.color)]);
    }
}

fn enable_margin_preservation(view: Id) {
    if !modern_table_margins() {
        return;
    }
    if property_get(view, "preservesSuperviewLayoutMargins").is_none() {
        property_set(view, "preservesSuperviewLayoutMargins", 1);
    }
    let content = get_id(view, "contentView");
    if content != 0 && property_get(content, "preservesSuperviewLayoutMargins").is_none() {
        property_set(content, "preservesSuperviewLayoutMargins", 1);
    }
}

fn enclosing_table(view: Id) -> Id {
    let mut parent = view_state(view).superview;
    while parent != 0 && !is_instance(parent, "UITableView") {
        parent = view_state(parent).superview;
    }
    parent
}

extern "C" fn init_with_name(this: Id, _: Sel, identifier: Id) -> Id {
    let this = runtime::send(this, "init", &[]);
    if this != 0 {
        enable_margin_preservation(this);
        if identifier != 0 {
            name(this, identifier);
        }
    }
    this
}

extern "C" fn prepare(_this: Id, _: Sel) {}

extern "C" fn detail_label(this: Id, _: Sel) -> Id {
    match get_id(this, "detailTextLabel") {
        0 => {
            let label = new_view("UILabel", Rect::default());
            property_set(this, "detailTextLabel", label as u64);
            runtime::send(runtime::send(this, "contentView", &[]), "addSubview:", &[label]);
            label
        }
        label => label,
    }
}

extern "C" fn heading_fitting(this: Id, selector: Sel, wanted: Size) -> Size {
    heading_fitting_with(this, selector, wanted, FITTING_PRIORITY, FITTING_PRIORITY)
}

extern "C" fn heading_fitting_with(this: Id, _: Sel, wanted: Size, across: f32, down: f32) -> Size {
    controls::configurations::settle(this);
    let content = runtime::send(this, "contentView", &[]);
    let content_width = content_rect_for(this, wanted.width, 0.0).size.width;
    if content != 0 {
        let current = frame_of(content);
        if (current.size.width - content_width).abs() > 1e-4 {
            set_frame(
                content,
                Rect::new(current.origin.x, current.origin.y, content_width, current.size.height),
            );
        }
        if get_id(this, "contentConfiguration") != 0 {
            let selector =
                runtime::sel("systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:");
            if let Some(implementation) = runtime::imp_for(content, selector) {
                let fit: extern "C" fn(Id, Sel, Size, f32, f32) -> Size =
                    unsafe { std::mem::transmute(implementation) };
                let inner = fit(
                    content,
                    selector,
                    Size {
                        width: content_width,
                        height: wanted.height,
                    },
                    across,
                    down,
                );
                return Size {
                    width: if across >= REQUIRED_PRIORITY {
                        wanted.width
                    } else {
                        inner.width
                    },
                    height: if down >= REQUIRED_PRIORITY {
                        wanted.height
                    } else {
                        round_pixel(inner.height)
                    },
                };
            }
        }
        if controls::has_rules_in_subtree(content) {
            let inner = controls::fitting_size(
                content,
                Size {
                    width: content_width,
                    height: wanted.height,
                },
                [f64::from(across), f64::from(down)],
            );
            return Size {
                width: if across >= REQUIRED_PRIORITY {
                    wanted.width
                } else {
                    inner.width
                },
                height: if down >= REQUIRED_PRIORITY {
                    wanted.height
                } else {
                    round_pixel(inner.height)
                },
            };
        }
    }
    controls::fitting_size(this, wanted, [f64::from(across), f64::from(down)])
}

fn content_rect_for(heading: Id, width: f64, height: f64) -> Rect {
    let table = enclosing_table(heading);
    if !built_for_ios6() && is_inset_grouped(table) {
        let margins = controls::margins_of(table);
        return Rect::new(
            margins.left,
            0.0,
            (width - margins.left - margins.right).max(0.0),
            height,
        );
    }
    Rect::new(0.0, 0.0, width, height)
}

extern "C" fn lay_out(this: Id, _: Sel) {
    controls::configurations::settle(this);
    enable_margin_preservation(this);
    let size = frame_of(this).size;
    let whole = Rect::new(0.0, 0.0, size.width, size.height);
    let background = get_id(this, "backgroundView");
    if background != 0 {
        if view_state(background).superview != this {
            runtime::send(this, "insertSubview:atIndex:", &[background, 0]);
        }
        set_frame(background, whole);
    }
    let content = runtime::send(this, "contentView", &[]);
    let content_rect = content_rect_for(this, size.width, size.height);
    set_frame(content, content_rect);
    let Some(which) = property_get(this, "headingLook").and_then(|which| which.checked_sub(1)) else {
        return;
    };
    let look = &LOOKS[which as usize];
    let margins = controls::margins_of(content);
    let (left, right) = if !modern_table_margins() {
        (look.left, look.left)
    } else {
        (margins.left, margins.right)
    };
    let width = (content_rect.size.width - left - right).max(0.0);
    let label = get_id(this, "textLabel");
    if label == 0 {
        return;
    }
    let font = runtime::send(label, "font", &[]);
    let text = get_id(label, "text");
    let lines = property_get(label, "numberOfLines").map_or(1, |value| value as usize);
    let measured = if text == 0 {
        text_size("X", font, f64::INFINITY, 1).height
    } else {
        let scale = screen_points().2.max(1.0);
        let raw = text_size(&string::get(text), font, width.max(1.0), lines).height;
        (raw * scale).ceil() / scale
    };
    let is_below = property_get(this, "headingBelow").unwrap_or(0) != 0;
    let place = match look.bar {
        Some(_) => Rect::new(left, 0.0, width, size.height),
        None if is_below => Rect::new(left, GROUPED_ROOM, width, measured.max(size.height - GROUPED_ROOM)),
        None => Rect::new(left, (size.height - measured - GROUPED_ROOM).max(0.0), width, measured),
    };
    set_frame(label, place);
    let detail = get_id(this, "detailTextLabel");
    if detail != 0 {
        let line = text_size("X", runtime::send(detail, "font", &[]), f64::INFINITY, 1).height;
        let top = (place.origin.y + place.size.height).min(size.height - line).max(0.0);
        set_frame(detail, Rect::new(left, top, width, line));
    }
}
