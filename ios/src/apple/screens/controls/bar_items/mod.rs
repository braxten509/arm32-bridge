//! What iOS 7 and later added to bars: badges, item groups, item settings, titles with menus, and large titles.
//!
//! Used by `controls::register`, `controls::bar_layout` and `controls::navigation`. Uses `controls`, `core_data`,
//! `shared` and `apple_objects::runtime`.
//!
//! `badges`, `groups` and `item_settings` are the items'; `decorations` draws them. `navigation_settings`,
//! `title`, `renaming` and `documents` are a navigation item's, `large_titles` the bar's height.
//!
//! Main parts, in order: the parts, `register`, and drawing bars again after a change.

mod badges;
mod commands;
pub(in crate::apple::screens::controls) mod decorations;
mod document_properties;
pub(in crate::apple::screens::controls) mod groups;
mod item_settings;
pub(in crate::apple::screens::controls) mod large_titles;
mod navigation_settings;
mod renaming;
pub(in crate::apple::screens::controls) mod title;

use std::sync::atomic::{AtomicBool, Ordering};

use super::helpers::{class_is, frame_of, get_float, later, set_float};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::asking::ask;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Where a bar's own `customView` remembers which axes the bar measured, so later layouts re-measure them.
const BAR_MEASURED_AXES: &str = "barMeasuredAxes";
const BAR_MEASURED_WIDTH: &str = "barMeasuredWidth";
const BAR_MEASURED_HEIGHT: &str = "barMeasuredHeight";
const AXIS_WIDTH: u64 = 1;
const AXIS_HEIGHT: u64 = 2;

/// Registers the classes and methods of bar items and navigation items; after `bars` and `navigation`.
pub(super) fn register() {
    badges::register();
    groups::register();
    item_settings::register();
    navigation_settings::register();
    renaming::register();
    document_properties::register();
    large_titles::register();
    for bar in ["UINavigationBar", "UIToolbar"] {
        methods(
            runtime::class_named(bar),
            &[("gamebridgeToggleSelection:", decorations::toggle_selection as usize)],
        );
    }
}

/// Registers `_UIBarCommand` once `modern::actions` has defined `UIAction`.
pub(super) fn register_commands() {
    commands::register();
}

/// Every view in the app's windows.
pub(in crate::apple::screens::controls) fn views_on_screen() -> Vec<Id> {
    let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    let mut waiting = collections::array_items(runtime::send(application, "windows", &[]));
    let mut found = Vec::new();
    while let Some(view) = waiting.pop() {
        found.push(view);
        waiting.extend(collections::array_items(runtime::send(view, "subviews", &[])));
    }
    found
}

/// Computes the layout size of a `UIBarButtonItem`'s `customView`, re-measuring axes assigned by the bar.
pub(in crate::apple::screens::controls) fn custom_view_layout_size(
    custom: Id,
    item: Id,
    usable_width: f64,
    row_height: f64,
) -> Size {
    let frame_size = frame_of(custom).size;
    let axes = property_get(custom, BAR_MEASURED_AXES).unwrap_or(0);
    let was_bar_width =
        axes & AXIS_WIDTH != 0 && (frame_size.width - get_float(custom, BAR_MEASURED_WIDTH, -1.0)).abs() < 0.01;
    let was_bar_height =
        axes & AXIS_HEIGHT != 0 && (frame_size.height - get_float(custom, BAR_MEASURED_HEIGHT, -1.0)).abs() < 0.01;
    let mut width = if was_bar_width { 0.0 } else { frame_size.width };
    let mut height = if was_bar_height { 0.0 } else { frame_size.height };
    let mut new_axes = 0;
    if width <= 0.0 || height <= 0.0 {
        let room = Size {
            width: usable_width,
            height: row_height,
        };
        let fit = custom_view_size(custom, room);
        if width <= 0.0 {
            let explicit_width = get_float(item, "width", 0.0);
            width = if explicit_width > 0.0 {
                explicit_width
            } else {
                fit.width.max(1.0)
            };
            new_axes |= AXIS_WIDTH;
        }
        if height <= 0.0 && fit.height > 0.0 {
            height = fit.height;
            new_axes |= AXIS_HEIGHT;
        }
    }
    property_set(custom, BAR_MEASURED_AXES, new_axes);
    if new_axes & AXIS_WIDTH != 0 {
        set_float(custom, BAR_MEASURED_WIDTH, width);
    }
    if new_axes & AXIS_HEIGHT != 0 {
        set_float(custom, BAR_MEASURED_HEIGHT, height);
    }
    Size { width, height }
}

/// Draws the bars again at the end of this turn: an item or a navigation item was changed.
///
/// Items do not know which bars show them, so every bar on screen is drawn.
pub(in crate::apple::screens::controls) fn changed() {
    static WAITS: AtomicBool = AtomicBool::new(false);
    if WAITS.swap(true, Ordering::Relaxed) {
        return;
    }
    later(|| {
        WAITS.store(false, Ordering::Relaxed);
        for view in views_on_screen() {
            if class_is(view, "UINavigationBar") {
                large_titles::fit(view);
                super::bars::refresh_bar(view);
            } else if class_is(view, "UIToolbar") {
                super::bars::refresh_bar(view);
            }
        }
    });
}

/// Measures a `UIBarButtonItem`'s `customView` via `sizeThatFits:` and `intrinsicContentSize`, capped to `room.width`.
fn custom_view_size(view: Id, room: Size) -> Size {
    let fill = |base: &mut Size, found: Size| {
        if base.width <= 0.0 && found.width.is_finite() && found.width > 0.0 {
            base.width = found.width;
        }
        if base.height <= 0.0 && found.height.is_finite() && found.height > 0.0 {
            base.height = found.height;
        }
    };
    let mut measured = Size::default();
    let fit_selector = runtime::sel("sizeThatFits:");
    if let Some(implementation) = runtime::imp_to_tell(view, fit_selector) {
        let call: extern "C" fn(Id, Sel, Size) -> Size = unsafe { std::mem::transmute(implementation) };
        fill(&mut measured, call(view, fit_selector, room));
    }
    if measured.width <= 0.0 || measured.height <= 0.0 {
        fill(&mut measured, ask(view, "intrinsicContentSize"));
    }
    if room.width > 0.0 {
        measured.width = measured.width.min(room.width);
    }
    measured
}
