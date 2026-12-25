//! Visual layout and managed subview builders for `UINavigationBar` and `UIToolbar`.
//!
//! Used by `super::bars` whenever a bar initializes, resizes, changes style/tint, or updates its
//! items so `bars.rs` stays concise and well below the file line limit.
//!
//! Uses `super::{fonts, helpers}`, `core_data::{collections, string}`, `graphics::geometry`,
//! `screens::views::view_state`, `shared::properties`, and `apple_objects::runtime`.
//!
//! Main parts, in order: bar styling constants, public `refresh_bar` and `apply_bar_background`,
//! system item label lookup, bar-button factory, and navigation/toolbar layout routines.

use super::button_layout::BUTTON_TITLE_FONT_SIZE;
use super::fonts;
use super::helpers::{class_is, colored, frame_of, get_flag, get_float, get_id, new_view_named, set_frame, text_of};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::views::view_state;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const BAR_HEIGHT: f64 = 44.0;
const BAR_HORIZONTAL_PADDING: f64 = 8.0;
const BUTTON_HEIGHT: f64 = 32.0;
const BUTTON_MIN_WIDTH: f64 = 48.0;
const BUTTON_MAX_WIDTH: f64 = 120.0;
const BUTTON_TEXT_PADDING: f64 = 16.0;
const TOUCH_UP_INSIDE: usize = 1 << 6;
const SYSTEM_FLEXIBLE_SPACE: isize = 5;
const SYSTEM_FIXED_SPACE: isize = 6;
const LIGHT_BAR_RGBA: [f64; 4] = [0.95, 0.95, 0.96, 0.96];
const DARK_BAR_RGBA: [f64; 4] = [0.12, 0.12, 0.14, 0.94];
const LIGHT_TEXT_RGBA: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
const DARK_TEXT_RGBA: [f64; 4] = [0.08, 0.08, 0.10, 1.0];
const TINT_BLUE_RGBA: [f64; 4] = [0.0, 0.48, 1.0, 1.0];

/// Rebuilds the managed label and button subviews for a `UINavigationBar` or `UIToolbar`.
pub(super) fn refresh_bar(bar: Id) {
    if bar == 0 {
        return;
    }
    apply_bar_background(bar);
    remove_managed_subviews(bar);
    if class_is(bar, "UINavigationBar") {
        layout_navigation_bar(bar);
    } else if class_is(bar, "UIToolbar") {
        layout_toolbar(bar);
    }
}

/// Applies explicit `barTintColor` or the default light/dark translucent fill matching `barStyle`.
pub(super) fn apply_bar_background(bar: Id) {
    let custom = get_id(bar, "barTintColor");
    if custom != 0 {
        property_set(bar, "background", custom as u64);
        return;
    }
    if get_id(bar, "background") == 0 || get_flag(bar, "defaultBarFill", false) {
        let rgba = if is_dark_bar(bar) {
            DARK_BAR_RGBA
        } else {
            LIGHT_BAR_RGBA
        };
        property_set(bar, "background", colored(rgba) as u64);
        property_set(bar, "defaultBarFill", 1);
    }
}

fn is_dark_bar(bar: Id) -> bool {
    property_get(bar, "barStyle").unwrap_or(0) as isize != 0
}

fn remove_managed_subviews(bar: Id) {
    for child in view_state(bar).subviews.clone() {
        if get_flag(child, "barManaged", false) {
            runtime::send(child, "removeFromSuperview", &[]);
        }
    }
}

fn system_item_label(system: isize) -> &'static str {
    match system {
        0 => "Done",
        1 => "Cancel",
        2 => "Edit",
        3 => "Save",
        4 => "+",
        7 => "Compose",
        8 => "Reply",
        9 => "Share",
        10 => "Organize",
        11 => "Bookmarks",
        12 => "Search",
        13 => "Refresh",
        14 => "Stop",
        15 => "Camera",
        16 => "Trash",
        17 => "Play",
        18 => "Pause",
        19 => "Rewind",
        20 => "Forward",
        21 => "Undo",
        22 => "Redo",
        _ => "",
    }
}

fn button_tint(item: Id, bar: Id) -> Id {
    if is_dark_bar(bar) {
        return colored(LIGHT_TEXT_RGBA);
    }
    for candidate in [get_id(item, "tintColor"), get_id(bar, "tintColor")] {
        if candidate != 0 {
            return candidate;
        }
    }
    colored(TINT_BLUE_RGBA)
}

fn make_bar_button(item: Id, bar: Id, fallback_title: &str) -> (Id, f64) {
    let custom = get_id(item, "customView");
    if custom != 0 {
        property_set(custom, "barManaged", 1);
        return (custom, frame_of(custom).size.width.max(BUTTON_MIN_WIDTH));
    }
    let label_text = {
        let explicit = text_of(get_id(item, "title"));
        if !explicit.is_empty() {
            explicit
        } else if let Some(system) = property_get(item, "systemItem") {
            system_item_label(system as isize).to_string()
        } else {
            fallback_title.to_string()
        }
    };
    let explicit_width = get_float(item, "width", 0.0);
    let measured = if label_text.is_empty() {
        BUTTON_MIN_WIDTH
    } else {
        fonts::text_size(&label_text, button_font(), 1000.0, 1).width + BUTTON_TEXT_PADDING
    };
    let width = if explicit_width > 0.0 {
        explicit_width
    } else {
        measured.clamp(BUTTON_MIN_WIDTH, BUTTON_MAX_WIDTH)
    };
    let button = new_view_named("UIButton", Rect::new(0.0, 0.0, width, BUTTON_HEIGHT));
    property_set(button, "barManaged", 1);
    if !label_text.is_empty() {
        runtime::send(button, "setTitle:forState:", &[string::make(&label_text), 0]);
    }
    let image = get_id(item, "image");
    if image != 0 {
        runtime::send(button, "setImage:forState:", &[image, 0]);
    }
    runtime::send(button, "setTitleColor:forState:", &[button_tint(item, bar), 0]);
    runtime::send(button, "setEnabled:", &[usize::from(get_flag(item, "enabled", true))]);
    let target = get_id(item, "target");
    let action = property_get(item, "action").unwrap_or(0) as Sel;
    if action != 0 {
        runtime::send(
            button,
            "addTarget:action:forControlEvents:",
            &[target, action, TOUCH_UP_INSIDE],
        );
    }
    (button, width)
}

/// The font a bar's buttons show their titles in.
fn button_font() -> Id {
    fonts::font(fonts::SYSTEM_FONT, BUTTON_TITLE_FONT_SIZE)
}

fn layout_navigation_bar(bar: Id) {
    let items = collections::array_items(get_id(bar, "items"));
    let Some(&top_item) = items.last() else {
        return;
    };
    property_set(top_item, "owningBar", bar as u64);
    let back_item = items.len().checked_sub(2).map(|index| items[index]).unwrap_or(0);
    let size = frame_of(bar).size;
    let height = if size.height > 0.0 { size.height } else { BAR_HEIGHT };
    let button_y = ((height - BUTTON_HEIGHT) * 0.5).max(0.0);

    let left_margin = place_left_control(bar, top_item, back_item, button_y);
    let right_margin = place_right_control(bar, top_item, size.width, left_margin, button_y);
    let title_inset = left_margin.max(right_margin);
    let title_width = (size.width - title_inset * 2.0).max(0.0);
    let title_view = get_id(top_item, "titleView");
    if title_view != 0 {
        property_set(title_view, "barManaged", 1);
        let target_width = frame_of(title_view).size.width.clamp(1.0, title_width.max(1.0));
        let target_height = frame_of(title_view).size.height.clamp(1.0, height);
        set_frame(
            title_view,
            Rect::new(
                (size.width - target_width) * 0.5,
                (height - target_height) * 0.5,
                target_width,
                target_height,
            ),
        );
        runtime::send(bar, "addSubview:", &[title_view]);
        return;
    }
    let title = text_of(get_id(top_item, "title"));
    if !title.is_empty() && title_width > 0.0 {
        let label = new_view_named("UILabel", Rect::new(title_inset, 0.0, title_width, height));
        property_set(label, "barManaged", 1);
        runtime::send(label, "setText:", &[string::make(&title)]);
        runtime::send(label, "setTextAlignment:", &[1]);
        runtime::send(label, "setFont:", &[fonts::font("Helvetica-Bold", 17.0)]);
        let rgba = if is_dark_bar(bar) {
            LIGHT_TEXT_RGBA
        } else {
            DARK_TEXT_RGBA
        };
        runtime::send(label, "setTextColor:", &[colored(rgba)]);
        runtime::send(bar, "addSubview:", &[label]);
    }
}

fn place_left_control(bar: Id, top_item: Id, back_item: Id, button_y: f64) -> f64 {
    let left_item = get_id(top_item, "leftBarButtonItem");
    if left_item != 0 {
        let (view, width) = make_bar_button(left_item, bar, "");
        set_frame(view, Rect::new(BAR_HORIZONTAL_PADDING, button_y, width, BUTTON_HEIGHT));
        runtime::send(bar, "addSubview:", &[view]);
        return BAR_HORIZONTAL_PADDING * 2.0 + width;
    }
    if back_item == 0 || get_flag(top_item, "hidesBackButton", false) {
        return BAR_HORIZONTAL_PADDING;
    }
    let custom_back = get_id(back_item, "backBarButtonItem");
    let custom_title = if custom_back != 0 {
        text_of(get_id(custom_back, "title"))
    } else {
        String::new()
    };
    let back_title = if !custom_title.is_empty() {
        format!("< {custom_title}")
    } else {
        let parent_title = text_of(get_id(back_item, "title"));
        if parent_title.is_empty() {
            "< Back".to_string()
        } else {
            format!("< {parent_title}")
        }
    };
    let width = (fonts::text_size(&back_title, button_font(), 1000.0, 1).width + BUTTON_TEXT_PADDING)
        .clamp(BUTTON_MIN_WIDTH, BUTTON_MAX_WIDTH);
    let button = new_view_named(
        "UIButton",
        Rect::new(BAR_HORIZONTAL_PADDING, button_y, width, BUTTON_HEIGHT),
    );
    property_set(button, "barManaged", 1);
    runtime::send(button, "setTitle:forState:", &[string::make(&back_title), 0]);
    let color = colored(if is_dark_bar(bar) {
        LIGHT_TEXT_RGBA
    } else {
        TINT_BLUE_RGBA
    });
    runtime::send(button, "setTitleColor:forState:", &[color, 0]);
    runtime::send(
        button,
        "addTarget:action:forControlEvents:",
        &[bar, runtime::sel("gamebridgeBackTapped:"), TOUCH_UP_INSIDE],
    );
    runtime::send(bar, "addSubview:", &[button]);
    BAR_HORIZONTAL_PADDING * 2.0 + width
}

fn place_right_control(bar: Id, top_item: Id, bar_width: f64, left_margin: f64, button_y: f64) -> f64 {
    let right_item = get_id(top_item, "rightBarButtonItem");
    if right_item == 0 {
        return BAR_HORIZONTAL_PADDING;
    }
    let (view, width) = make_bar_button(right_item, bar, "");
    let x = (bar_width - BAR_HORIZONTAL_PADDING - width).max(left_margin);
    set_frame(view, Rect::new(x, button_y, width, BUTTON_HEIGHT));
    runtime::send(bar, "addSubview:", &[view]);
    BAR_HORIZONTAL_PADDING * 2.0 + width
}

fn layout_toolbar(bar: Id) {
    let items = collections::array_items(get_id(bar, "items"));
    if items.is_empty() {
        return;
    }
    let size = frame_of(bar).size;
    let height = if size.height > 0.0 { size.height } else { BAR_HEIGHT };
    let button_y = ((height - BUTTON_HEIGHT) * 0.5).max(0.0);
    let mut parts: Vec<(Option<Id>, f64, bool)> = Vec::with_capacity(items.len());
    let mut fixed_total = BAR_HORIZONTAL_PADDING * 2.0;
    let mut flexible_count = 0usize;
    for item in items {
        match property_get(item, "systemItem").map(|raw| raw as isize) {
            Some(SYSTEM_FLEXIBLE_SPACE) => {
                parts.push((None, 0.0, true));
                flexible_count += 1;
            }
            Some(SYSTEM_FIXED_SPACE) => {
                let gap = get_float(item, "width", 12.0).max(0.0);
                parts.push((None, gap, false));
                fixed_total += gap;
            }
            _ => {
                let (view, width) = make_bar_button(item, bar, "");
                parts.push((Some(view), width, false));
                fixed_total += width + BAR_HORIZONTAL_PADDING;
            }
        }
    }
    let flex_width = if flexible_count > 0 {
        (size.width - fixed_total).max(0.0) / flexible_count as f64
    } else {
        0.0
    };
    let mut cursor = BAR_HORIZONTAL_PADDING;
    for (view, width, is_flexible) in parts {
        if is_flexible {
            cursor += flex_width;
        } else if let Some(control) = view {
            set_frame(control, Rect::new(cursor, button_y, width, BUTTON_HEIGHT));
            runtime::send(bar, "addSubview:", &[control]);
            cursor += width + BAR_HORIZONTAL_PADDING;
        } else {
            cursor += width;
        }
    }
}
