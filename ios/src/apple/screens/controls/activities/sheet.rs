//! `UIActivityViewController`: interactive bottom share sheet running custom and built-in activities.
//!
//! Used by `super::register` and `super::activity_did_finish`. Uses `super::{copy_activity, providers}`,
//! `super::super::{control, fonts, helpers}`, `screens::{traits, views}`, `core_data::{collections,
//! run_loop, string}`, `graphics::{geometry, layers}`, `shared`, `apple_objects::runtime`, and
//! `apple_system::mach`.
//!
//! Main parts, in order: constants and active-activity tracking, `register`, controller properties,
//! building and showing the sheet overlay, running a chosen activity, and completing or cancelling.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::{copy_activity, phone, providers};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::control::TOUCH_UP_INSIDE;
use crate::apple::screens::controls::fonts::{font, BOLD_FONT, SYSTEM_FONT};
use crate::apple::screens::controls::helpers::{
    colored, get_id, new_view_named, text_of, view_class, OBJECT_INSTANCE_SIZE,
};
use crate::apple::screens::traits::{shade_color, tint_blue, Shade};
use crate::apple::screens::views::{allows_cross_shape, key_window, place_upright, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const COMPLETION_BLOCK: &str = "activityCompletionHandler";
const ITEMS_COMPLETION_BLOCK: &str = "activityCompletionWithItemsHandler";
const OVERLAY_CLASS: &str = "GameBridgeActivitySheetView";

const SHEET_MARGIN: f64 = 12.0;
const SHEET_GAP: f64 = 8.0;
const SHEET_MAX_WIDTH: f64 = 400.0;
const ROW_HEIGHT: f64 = 48.0;
const CORNER_RADIUS: f64 = 13.0;
const BUTTON_TEXT_SIZE: f64 = 17.0;
/// `UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight`.
const FILLS_WINDOW: usize = 2 | 16;

const CARD_FILL: Shade = ([0.97, 0.97, 0.98, 0.98], [0.16, 0.16, 0.18, 0.98]);
const TINT_COLOR: Shade = ([0.0, 0.478, 1.0, 1.0], [0.04, 0.518, 1.0, 1.0]);
const DIVIDER_COLOR: Shade = ([0.82, 0.82, 0.84, 1.0], [0.30, 0.30, 0.32, 1.0]);

/// Links a running `UIActivity` to the `UIActivityViewController` waiting for `activityDidFinish:`.
static ACTIVE_ACTIVITIES: Mutex<Option<HashMap<Id, Id>>> = Mutex::new(None);

fn active_activities() -> MutexGuard<'static, Option<HashMap<Id, Id>>> {
    ACTIVE_ACTIVITIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Registers `UIActivityViewController` and its sheet overlay view.
pub(super) fn register() {
    runtime::on_object_finished(forget);
    let controller = define_class("UIActivityViewController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        controller,
        &[
            ("initWithActivityItems:applicationActivities:", init as usize),
            ("initWithActivityItemsConfiguration:", init_with_configuration as usize),
            ("excludedActivityTypes", excluded as usize),
            ("setExcludedActivityTypes:", set_excluded as usize),
            ("completionHandler", completion as usize),
            ("setCompletionHandler:", set_completion as usize),
            ("completionWithItemsHandler", items_completion as usize),
            ("setCompletionWithItemsHandler:", set_items_completion as usize),
            ("allowsProminentActivity", allows_prominent as usize),
            ("setAllowsProminentActivity:", set_allows_prominent as usize),
            ("popoverPresentationController", no_popover as usize),
            ("gamebridgeShowOverlay", show_overlay as usize),
            ("gamebridgeHideOverlay", hide_overlay as usize),
        ],
    );
    let overlay = view_class(OVERLAY_CLASS, "UIView");
    methods(
        overlay,
        &[
            ("_activityChosen:", activity_chosen as usize),
            ("_activityCancel:", cancel_tapped as usize),
            ("layoutSubviews", overlay_layout_subviews as usize),
        ],
    );
}

/// Called by `-[UIActivity activityDidFinish:]` when an activity completes.
pub(super) fn activity_finished(activity: Id, completed: bool) {
    let controller = active_activities()
        .as_mut()
        .and_then(|table| table.remove(&activity))
        .unwrap_or(0);
    if controller == 0 {
        return;
    }
    let presented_custom = get_id(controller, "runningActivityController");
    if presented_custom != 0 {
        property_set_object(controller, "runningActivityController", 0);
        runtime::send(presented_custom, "dismissViewControllerAnimated:completion:", &[0, 0]);
    }
    let activity_type = runtime::send(activity, "activityType", &[]);
    // An action extension hands items back.
    let returned = get_id(activity, "gamebridgeReturnedItems");
    finish_controller(controller, activity_type, completed, returned);
    counted::release(controller);
}

// ----- Initializers and properties -----

extern "C" fn init(this: Id, _: Sel, items: Id, activities: Id) -> Id {
    let item_list = collections::array_from(&collections::array_items(items));
    property_set_object(this, "activityItems", item_list);
    counted::release(item_list);

    let activity_list = collections::array_from(&collections::array_items(activities));
    property_set_object(this, "applicationActivities", activity_list);
    counted::release(activity_list);
    this
}

extern "C" fn init_with_configuration(this: Id, _: Sel, configuration: Id) -> Id {
    let items = providers::configuration_items(configuration);
    let activities = providers::configuration_activities(configuration);
    let item_list = collections::array_from(&items);
    property_set_object(this, "activityItems", item_list);
    counted::release(item_list);
    let activity_list = collections::array_from(&activities);
    property_set_object(this, "applicationActivities", activity_list);
    counted::release(activity_list);
    property_set_object(this, "activityItemsConfiguration", configuration);
    this
}

extern "C" fn excluded(this: Id, _: Sel) -> Id {
    get_id(this, "excludedActivityTypes")
}

extern "C" fn set_excluded(this: Id, _: Sel, types: Id) {
    let copy = if types == 0 {
        0
    } else {
        collections::array_from(&collections::array_items(types))
    };
    property_set_object(this, "excludedActivityTypes", copy);
    if copy != 0 {
        counted::release(copy);
    }
}

extern "C" fn completion(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, COMPLETION_BLOCK)
}

extern "C" fn set_completion(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, COMPLETION_BLOCK, block);
}

extern "C" fn items_completion(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, ITEMS_COMPLETION_BLOCK)
}

extern "C" fn set_items_completion(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, ITEMS_COMPLETION_BLOCK, block);
}

extern "C" fn allows_prominent(this: Id, _: Sel) -> bool {
    property_get(this, "disallowsProminentActivity").unwrap_or(0) == 0
}

extern "C" fn set_allows_prominent(this: Id, _: Sel, value: u8) {
    property_set(this, "disallowsProminentActivity", u64::from(value & 1 == 0));
}

extern "C" fn no_popover(_this: Id, _: Sel) -> Id {
    0
}

// ----- Overlay sheet -----

fn placeholder_items(controller: Id) -> Id {
    let raw = collections::array_items(get_id(controller, "activityItems"));
    let mut placeholders = Vec::with_capacity(raw.len());
    for item in raw {
        if item == 0 {
            continue;
        }
        let resolved = if runtime::responds(item, "activityViewControllerPlaceholderItem:") {
            runtime::send(item, "activityViewControllerPlaceholderItem:", &[controller])
        } else {
            item
        };
        if resolved != 0 {
            placeholders.push(resolved);
        }
    }
    collections::array_autoreleased(&placeholders)
}

fn items_for_activity(controller: Id, activity_type: Id) -> Id {
    let raw = collections::array_items(get_id(controller, "activityItems"));
    let mut resolved_items = Vec::with_capacity(raw.len());
    for item in raw {
        if item == 0 {
            continue;
        }
        let resolved = if runtime::responds(item, "activityViewController:itemForActivityType:") {
            runtime::send(
                item,
                "activityViewController:itemForActivityType:",
                &[controller, activity_type],
            )
        } else {
            item
        };
        if resolved != 0 {
            resolved_items.push(resolved);
        }
    }
    collections::array_autoreleased(&resolved_items)
}

fn eligible_activities(controller: Id) -> Vec<Id> {
    let placeholders = placeholder_items(controller);
    let excluded_names: Vec<String> = collections::array_items(get_id(controller, "excludedActivityTypes"))
        .into_iter()
        .map(text_of)
        .collect();
    let mut candidates = collections::array_items(get_id(controller, "applicationActivities"));
    candidates.push(copy_activity());
    candidates.extend(crate::doors::screens::extension_activities());
    candidates.extend(phone::activity());

    let mut allowed = Vec::new();
    for activity in candidates {
        if activity == 0 {
            continue;
        }
        let type_name = text_of(runtime::send(activity, "activityType", &[]));
        if !type_name.is_empty() && excluded_names.iter().any(|name| name == &type_name) {
            continue;
        }
        if runtime::send(activity, "canPerformWithActivityItems:", &[placeholders]) & 0xFF != 0 {
            allowed.push(activity);
        }
    }
    allowed
}

extern "C" fn show_overlay(this: Id, _: Sel) {
    property_set(this, "overlayShown", 1);
    property_set(this, "sheetFinished", 0);
    let window = key_window();
    if window == 0 {
        // Headless or before any window exists: cancel asynchronously so callers do not stall.
        counted::retain(this);
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            finish_controller(this, 0, false, 0);
            counted::release(this);
        })));
        return;
    }
    let activities = eligible_activities(this);
    let kept_activities = collections::array_from(&activities);
    property_set_object(this, "shownActivities", kept_activities);
    counted::release(kept_activities);

    let overlay = new_view_named(OVERLAY_CLASS, Rect::default());
    place_upright(window, overlay);
    if allows_cross_shape() {
        runtime::send(overlay, "setAutoresizingMask:", &[FILLS_WINDOW]);
        property_set(overlay, "gamebridgeOverlay", 1);
    }
    property_set(overlay, "sheetOwner", this as u64);
    populate_overlay(overlay, &activities);

    runtime::send(window, "addSubview:", &[overlay]);
    property_set_object(this, "sheetOverlay", overlay);
    counted::release(overlay);
}

fn populate_overlay(overlay: Id, activities: &[Id]) {
    for child in view_state(overlay).subviews.clone() {
        runtime::send(child, "removeFromSuperview", &[]);
    }
    let size = view_state(overlay).frame.size;
    if allows_cross_shape() {
        property_set(overlay, "drawnWidth", size.width.to_bits());
        property_set(overlay, "drawnHeight", size.height.to_bits());
    }

    let backdrop = new_view_named("UIControl", Rect::new(0.0, 0.0, size.width, size.height));
    runtime::send(backdrop, "setBackgroundColor:", &[colored([0.0, 0.0, 0.0, 0.4])]);
    runtime::send(
        backdrop,
        "addTarget:action:forControlEvents:",
        &[overlay, runtime::sel("_activityCancel:"), TOUCH_UP_INSIDE],
    );
    runtime::send(overlay, "addSubview:", &[backdrop]);
    counted::release(backdrop);

    let card_width = (size.width - SHEET_MARGIN * 2.0).clamp(120.0, SHEET_MAX_WIDTH);
    let card_x = (size.width - card_width) * 0.5;
    let cancel_y = (size.height - SHEET_MARGIN - ROW_HEIGHT).max(SHEET_MARGIN);

    let cancel_button = make_sheet_button(
        Rect::new(card_x, cancel_y, card_width, ROW_HEIGHT),
        "Cancel",
        0,
        true,
        overlay,
        "_activityCancel:",
        0,
    );
    style_card_view(cancel_button);
    runtime::send(overlay, "addSubview:", &[cancel_button]);
    counted::release(cancel_button);

    if !activities.is_empty() {
        let total_height =
            (activities.len() as f64 * ROW_HEIGHT).min((cancel_y - SHEET_GAP - SHEET_MARGIN).max(ROW_HEIGHT));
        let card_y = (cancel_y - SHEET_GAP - total_height).max(SHEET_MARGIN);
        let card = new_view_named("UIView", Rect::new(card_x, card_y, card_width, total_height));
        style_card_view(card);
        let row_height = total_height / activities.len() as f64;
        for (index, &activity) in activities.iter().enumerate() {
            let title = text_of(runtime::send(activity, "activityTitle", &[]));
            let shown_title = if title.is_empty() { "Share" } else { &title };
            let image = runtime::send(activity, "activityImage", &[]);
            let row = make_sheet_button(
                Rect::new(0.0, index as f64 * row_height, card_width, row_height),
                shown_title,
                image,
                false,
                overlay,
                "_activityChosen:",
                index,
            );
            runtime::send(card, "addSubview:", &[row]);
            counted::release(row);
            if index + 1 < activities.len() {
                let divider = new_view_named(
                    "UIView",
                    Rect::new(0.0, (index + 1) as f64 * row_height - 0.5, card_width, 0.5),
                );
                runtime::send(divider, "setBackgroundColor:", &[shade_color(DIVIDER_COLOR)]);
                runtime::send(card, "addSubview:", &[divider]);
                counted::release(divider);
            }
        }
        runtime::send(overlay, "addSubview:", &[card]);
        counted::release(card);
    }
}

extern "C" fn overlay_layout_subviews(overlay: Id, _: Sel) {
    crate::apple::screens::controls::refresh(overlay);
    crate::apple::screens::controls::place_children(overlay);
    if !allows_cross_shape() || view_state(overlay).superview == 0 {
        return;
    }
    let size = view_state(overlay).frame.size;
    let (Some(wide), Some(high)) = (
        property_get(overlay, "drawnWidth"),
        property_get(overlay, "drawnHeight"),
    ) else {
        return;
    };
    if size.width <= 0.0
        || size.height <= 0.0
        || ((size.width - f64::from_bits(wide)).abs() <= 0.5 && (size.height - f64::from_bits(high)).abs() <= 0.5)
    {
        return;
    }
    let owner = property_get(overlay, "sheetOwner").unwrap_or(0) as Id;
    if owner != 0 && property_get(owner, "overlayShown") == Some(1) {
        let activities = collections::array_items(get_id(owner, "shownActivities"));
        populate_overlay(overlay, &activities);
    }
}

fn style_card_view(view: Id) {
    runtime::send(view, "setBackgroundColor:", &[shade_color(CARD_FILL)]);
    let layer = runtime::send(view, "layer", &[]);
    send_struct(layer, "setCornerRadius:", CORNER_RADIUS);
    runtime::send(view, "setClipsToBounds:", &[1]);
}

fn make_sheet_button(frame: Rect, title: &str, image: Id, bold: bool, target: Id, action: &str, tag: usize) -> Id {
    let button = new_view_named("UIButton", frame);
    runtime::send(button, "setTag:", &[tag]);
    runtime::send(button, "setTitle:forState:", &[string::hand_out(title), 0]);
    runtime::send(
        button,
        "setTitleColor:forState:",
        &[shade_color(tint_blue(TINT_COLOR)), 0],
    );
    if image != 0 {
        runtime::send(button, "setImage:forState:", &[image, 0]);
    }
    let label = runtime::send(button, "titleLabel", &[]);
    if label != 0 {
        let weight = if bold { BOLD_FONT } else { SYSTEM_FONT };
        runtime::send(label, "setFont:", &[font(weight, BUTTON_TEXT_SIZE)]);
    }
    runtime::send(
        button,
        "addTarget:action:forControlEvents:",
        &[target, runtime::sel(action), TOUCH_UP_INSIDE],
    );
    button
}

extern "C" fn hide_overlay(this: Id, _: Sel) {
    property_set(this, "overlayShown", 0);
    let overlay = get_id(this, "sheetOverlay");
    if overlay != 0 {
        runtime::send(overlay, "removeFromSuperview", &[]);
        property_set_object(this, "sheetOverlay", 0);
    }
}

// ----- Running and finishing -----

extern "C" fn activity_chosen(overlay: Id, _: Sel, button: Id) {
    let controller = property_get(overlay, "sheetOwner").unwrap_or(0) as Id;
    if controller == 0 || property_get(controller, "sheetFinished").unwrap_or(0) != 0 {
        return;
    }
    let index = runtime::send(button, "tag", &[]);
    let activities = collections::array_items(get_id(controller, "shownActivities"));
    let Some(&activity) = activities.get(index) else {
        return;
    };
    let activity_type = runtime::send(activity, "activityType", &[]);
    let resolved = items_for_activity(controller, activity_type);

    counted::retain(controller);
    active_activities()
        .get_or_insert_with(HashMap::new)
        .insert(activity, controller);

    runtime::send(activity, "prepareWithActivityItems:", &[resolved]);
    let custom_controller = runtime::send(activity, "activityViewController", &[]);
    if custom_controller != 0 {
        let presenter = property_get(controller, "presenting").unwrap_or(0) as Id;
        if presenter != 0 {
            runtime::send(controller, "dismissViewControllerAnimated:completion:", &[0, 0]);
        } else {
            hide_overlay(controller, 0);
        }
        property_set_object(controller, "runningActivityController", custom_controller);
        let host = if presenter != 0 { presenter } else { controller };
        runtime::send(
            host,
            "presentViewController:animated:completion:",
            &[custom_controller, 1, 0],
        );
        if property_get(custom_controller, "presenting").unwrap_or(0) == 0 {
            property_set_object(controller, "runningActivityController", 0);
            activity_finished(activity, false);
        }
    } else {
        runtime::send(activity, "performActivity", &[]);
    }
}

extern "C" fn cancel_tapped(overlay: Id, _: Sel, _sender: Id) {
    let controller = property_get(overlay, "sheetOwner").unwrap_or(0) as Id;
    if controller != 0 {
        finish_controller(controller, 0, false, 0);
    }
}

fn finish_controller(controller: Id, activity_type: Id, completed: bool, returned: Id) {
    if property_get(controller, "sheetFinished").unwrap_or(0) != 0 {
        return;
    }
    property_set(controller, "sheetFinished", 1);
    counted::retain(controller);
    if activity_type != 0 {
        counted::retain(activity_type);
    }
    if returned != 0 {
        counted::retain(returned);
    }
    runtime::send(controller, "dismissViewControllerAnimated:completion:", &[0, 0]);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let items_block = handler_blocks::take(controller, ITEMS_COMPLETION_BLOCK);
        if items_block != 0 {
            let header = items_block as *const BlockHeader;
            let invoke: extern "C" fn(usize, Id, u8, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
            invoke(items_block, activity_type, u8::from(completed), returned, 0);
            handler_blocks::release(items_block);
        }
        let plain_block = handler_blocks::take(controller, COMPLETION_BLOCK);
        if plain_block != 0 {
            let header = plain_block as *const BlockHeader;
            let invoke: extern "C" fn(usize, Id, u8) = unsafe { std::mem::transmute((*header).invoke) };
            invoke(plain_block, activity_type, u8::from(completed));
            handler_blocks::release(plain_block);
        }
        if activity_type != 0 {
            counted::release(activity_type);
        }
        if returned != 0 {
            counted::release(returned);
        }
        counted::release(controller);
    })));
}

fn forget(object: Id) {
    if let Some(table) = active_activities().as_mut() {
        table.remove(&object);
        table.retain(|_, &mut owner| owner != object);
    }
    handler_blocks::set(object, COMPLETION_BLOCK, 0);
    handler_blocks::set(object, ITEMS_COMPLETION_BLOCK, 0);
}
