//! `UITableViewHeaderFooterView`: the view that shows the title above or below a section.
//!
//! Used by `super::sections`. Uses `crate::apple::screens::{controls, views}`,
//! `crate::apple::shared::{object, properties}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the looks, `register`, what `super::sections` asks for (`titled`, `dress`, `name`,
//! `is_heading`), and the methods of the class.

use super::sections::Edge;
use super::{frame_of, get_id, is_instance, new_view, set_frame, string, CELL_CLASS_INSTANCE_SIZE};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::{self, text_size};
use crate::apple::screens::views::{built_for_ios6, view_state};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "UITableViewHeaderFooterView";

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

/// Plain and grouped tables since iOS 7, then plain and grouped tables of iOS 6.
const LOOKS: [Look; 4] = [
    Look {
        bar: Some([0.97, 0.97, 0.97, 1.0]),
        color: [0.0, 0.0, 0.0, 1.0],
        size: 17.0,
        is_bold: true,
        left: 15.0,
        in_capitals: false,
    },
    Look {
        bar: None,
        color: [0.43, 0.43, 0.45, 1.0],
        size: 13.0,
        is_bold: false,
        left: 15.0,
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
    runtime::send(runtime::send(view, "textLabel", &[]), "setText:", &[title]);
    view
}

/// Gives a heading the look of its table, before the game hears that it will be shown.
///
/// A heading the game made itself (`is_ours` is false) keeps the letters and colors the game gave it.
pub(super) fn dress(view: Id, title: Id, grouped: bool, edge: Edge, is_ours: bool) {
    if !is_heading(view) {
        return;
    }
    let which = usize::from(built_for_ios6()) * 2 + usize::from(grouped);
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
    if is_ours || get_id(label, "font") == 0 {
        let traits = if look.is_bold { BOLD } else { 0 };
        runtime::send(label, "setFont:", &[controls::system_font(traits, look.size)]);
    }
    if is_ours || get_id(label, "textColor") == 0 {
        runtime::send(label, "setTextColor:", &[controls::color_of(look.color)]);
    }
}

extern "C" fn init_with_name(this: Id, _: Sel, identifier: Id) -> Id {
    let this = runtime::send(this, "init", &[]);
    if this != 0 && identifier != 0 {
        name(this, identifier);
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

extern "C" fn lay_out(this: Id, _: Sel) {
    controls::configurations::settle(this);
    let size = frame_of(this).size;
    let whole = Rect::new(0.0, 0.0, size.width, size.height);
    let background = get_id(this, "backgroundView");
    if background != 0 {
        if view_state(background).superview != this {
            runtime::send(this, "insertSubview:atIndex:", &[background, 0]);
        }
        set_frame(background, whole);
    }
    set_frame(runtime::send(this, "contentView", &[]), whole);
    let Some(which) = property_get(this, "headingLook").and_then(|which| which.checked_sub(1)) else {
        return;
    };
    let look = &LOOKS[which as usize];
    let width = (size.width - 2.0 * look.left).max(0.0);
    let label = get_id(this, "textLabel");
    if label == 0 {
        return;
    }
    let line = text_size("X", runtime::send(label, "font", &[]), f64::INFINITY, 1).height;
    let is_below = property_get(this, "headingBelow").unwrap_or(0) != 0;
    let place = match look.bar {
        Some(_) => Rect::new(look.left, 0.0, width, size.height),
        None if is_below => Rect::new(look.left, GROUPED_ROOM, width, (size.height - GROUPED_ROOM).max(line)),
        None => Rect::new(look.left, (size.height - line - GROUPED_ROOM).max(0.0), width, line),
    };
    set_frame(label, place);
    let detail = get_id(this, "detailTextLabel");
    if detail != 0 {
        // Below the title, as far as there is room.
        let top = (place.origin.y + place.size.height).min(size.height - line).max(0.0);
        set_frame(detail, Rect::new(look.left, top, width, line));
    }
}
