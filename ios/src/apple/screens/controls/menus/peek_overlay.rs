//! The peek-and-actions overlay view presented by `UIViewControllerPreviewing`.
//!
//! Used by sibling `peek` when a preview transition finishes or cancels. Uses `super::peek`
//! (`context_delegate`, `invoke_preview_action`), `controls::{control, fonts, helpers}`,
//! `screens::{traits, views}`, `core_data::{collections, string}`, `graphics::{geometry, layers}`,
//! `shared`, and `apple_objects::runtime`.
//!
//! Main parts, in order: overlay constants, registration, showing and hiding the overlay,
//! laying out the preview card and action list on resize, and tap handlers.

use super::peek::{context_delegate, invoke_preview_action};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::control::TOUCH_UP_INSIDE;
use crate::apple::screens::controls::fonts::{font, BOLD_FONT, SYSTEM_FONT};
use crate::apple::screens::controls::helpers::{colored, frame_of, get_id, new_view_named, tell, text_of, view_class};
use crate::apple::screens::traits::{shade_color, tint_blue, Shade};
use crate::apple::screens::views::{allows_cross_shape, key_window, place_upright, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const OVERLAY_CLASS: &str = "GameBridgePeekOverlayView";
/// `UIPreviewActionStyleDestructive`.
const STYLE_DESTRUCTIVE: isize = 2;
/// `UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight`.
const FILLS_PARENT: usize = 2 | 16;

const CARD_MARGIN: f64 = 16.0;
const CARD_GAP: f64 = 10.0;
const ROW_HEIGHT: f64 = 46.0;
const CORNER_RADIUS: f64 = 14.0;
const BUTTON_TEXT_SIZE: f64 = 16.0;

const CARD_FILL: Shade = ([0.97, 0.97, 0.98, 0.98], [0.16, 0.16, 0.18, 0.98]);
const TINT_COLOR: Shade = ([0.0, 0.478, 1.0, 1.0], [0.04, 0.518, 1.0, 1.0]);
const DESTRUCTIVE_COLOR: Shade = ([1.0, 0.231, 0.188, 1.0], [1.0, 0.271, 0.227, 1.0]);

struct PeekLayout {
    card: Rect,
    menu: Rect,
    preview_height: f64,
    actions_height: f64,
}

/// Registers the peek overlay view class and its action and layout methods.
pub(super) fn register_overlay() {
    let overlay = view_class(OVERLAY_CLASS, "UIView");
    methods(
        overlay,
        &[
            ("_peekCommit:", peek_commit_tapped as usize),
            ("_peekDismiss:", peek_dismiss_tapped as usize),
            ("_peekAction:", peek_action_tapped as usize),
            ("layoutSubviews", peek_layout_subviews as usize),
        ],
    );
}

/// Presents `preview_controller` and its preview actions inside a dimmed overlay over the key window.
pub(super) fn show_peek_overlay(context: Id, preview_controller: Id) {
    hide_peek_overlay(context);
    let window = key_window();
    if window == 0 {
        return;
    }
    let overlay = new_view_named(OVERLAY_CLASS, Rect::default());
    place_upright(window, overlay);
    let turns = allows_cross_shape();
    if turns {
        runtime::send(overlay, "setAutoresizingMask:", &[FILLS_PARENT]);
        property_set(overlay, "gamebridgeOverlay", 1);
    }
    property_set(overlay, "peekContext", context as u64);
    property_set_object(overlay, "peekController", preview_controller);
    let bounds = frame_of(overlay);

    let backdrop = new_view_named("UIControl", Rect::new(0.0, 0.0, bounds.size.width, bounds.size.height));
    runtime::send(backdrop, "setBackgroundColor:", &[colored([0.0, 0.0, 0.0, 0.45])]);
    runtime::send(
        backdrop,
        "addTarget:action:forControlEvents:",
        &[overlay, runtime::sel("_peekDismiss:"), TOUCH_UP_INSIDE],
    );
    runtime::send(overlay, "addSubview:", &[backdrop]);
    counted::release(backdrop);

    let items = flatten_preview_items(runtime::send(preview_controller, "previewActionItems", &[]));
    let kept_items = collections::array_from(&items);
    property_set_object(overlay, "peekItems", kept_items);
    counted::release(kept_items);

    let layout = compute_layout(bounds.size, items.len());

    let card = new_view_named("UIControl", layout.card);
    runtime::send(card, "setBackgroundColor:", &[shade_color(CARD_FILL)]);
    let card_layer = runtime::send(card, "layer", &[]);
    send_struct(card_layer, "setCornerRadius:", CORNER_RADIUS);
    runtime::send(card, "setClipsToBounds:", &[1]);
    runtime::send(
        card,
        "addTarget:action:forControlEvents:",
        &[overlay, runtime::sel("_peekCommit:"), TOUCH_UP_INSIDE],
    );
    let preview_view = runtime::send(preview_controller, "view", &[]);
    if preview_view != 0 {
        send_struct(
            preview_view,
            "setFrame:",
            Rect::new(0.0, 0.0, layout.card.size.width, layout.preview_height),
        );
        runtime::send(card, "addSubview:", &[preview_view]);
    }
    runtime::send(overlay, "addSubview:", &[card]);
    counted::release(card);

    if !items.is_empty() {
        let menu_box = new_view_named("UIView", layout.menu);
        runtime::send(menu_box, "setBackgroundColor:", &[shade_color(CARD_FILL)]);
        let menu_layer = runtime::send(menu_box, "layer", &[]);
        send_struct(menu_layer, "setCornerRadius:", CORNER_RADIUS);
        runtime::send(menu_box, "setClipsToBounds:", &[1]);
        let row_height = layout.actions_height / items.len() as f64;
        for (index, &item) in items.iter().enumerate() {
            let button = new_view_named(
                "UIButton",
                Rect::new(0.0, index as f64 * row_height, layout.menu.size.width, row_height),
            );
            let title = text_of(runtime::send(item, "title", &[]));
            let style = runtime::send(item, "style", &[]) as isize;
            let color = if style == STYLE_DESTRUCTIVE {
                DESTRUCTIVE_COLOR
            } else {
                tint_blue(TINT_COLOR)
            };
            runtime::send(button, "setTag:", &[index]);
            runtime::send(button, "setTitle:forState:", &[string::hand_out(&title), 0]);
            runtime::send(button, "setTitleColor:forState:", &[shade_color(color), 0]);
            let label = runtime::send(button, "titleLabel", &[]);
            if label != 0 {
                let weight = if style == 1 { BOLD_FONT } else { SYSTEM_FONT };
                runtime::send(label, "setFont:", &[font(weight, BUTTON_TEXT_SIZE)]);
            }
            runtime::send(
                button,
                "addTarget:action:forControlEvents:",
                &[overlay, runtime::sel("_peekAction:"), TOUCH_UP_INSIDE],
            );
            runtime::send(menu_box, "addSubview:", &[button]);
            counted::release(button);
        }
        runtime::send(overlay, "addSubview:", &[menu_box]);
        counted::release(menu_box);
    }

    if turns {
        property_set(overlay, "drawnWidth", bounds.size.width.to_bits());
        property_set(overlay, "drawnHeight", bounds.size.height.to_bits());
    }
    runtime::send(window, "addSubview:", &[overlay]);
    property_set_object(context, "peekOverlay", overlay);
    counted::release(overlay);
}

/// Removes any active peek overlay associated with `context`.
pub(super) fn hide_peek_overlay(context: Id) {
    let overlay = get_id(context, "peekOverlay");
    if overlay != 0 {
        property_set(overlay, "peekContext", 0);
        property_set_object(overlay, "peekController", 0);
        property_set_object(overlay, "peekItems", 0);
        runtime::send(overlay, "removeFromSuperview", &[]);
        property_set_object(context, "peekOverlay", 0);
    }
}

fn compute_layout(size: Size, items_count: usize) -> PeekLayout {
    let card_width = (size.width - CARD_MARGIN * 2.0).clamp(160.0, 380.0);
    let card_x = (size.width - card_width) * 0.5;
    let actions_height = if items_count == 0 {
        0.0
    } else {
        (items_count as f64 * ROW_HEIGHT).min(size.height * 0.35)
    };
    let preview_height = (size.height - CARD_MARGIN * 2.0 - actions_height - CARD_GAP)
        .min(size.height * 0.55)
        .max(120.0);
    let total_height = preview_height
        + if actions_height > 0.0 {
            CARD_GAP + actions_height
        } else {
            0.0
        };
    let start_y = ((size.height - total_height) * 0.5).max(CARD_MARGIN);
    let actions_y = start_y + preview_height + CARD_GAP;
    PeekLayout {
        card: Rect::new(card_x, start_y, card_width, preview_height),
        menu: Rect::new(card_x, actions_y, card_width, actions_height),
        preview_height,
        actions_height,
    }
}

extern "C" fn peek_layout_subviews(overlay: Id, _: Sel) {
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
    property_set(overlay, "drawnWidth", size.width.to_bits());
    property_set(overlay, "drawnHeight", size.height.to_bits());
    let parts = view_state(overlay).subviews.clone();
    if let Some(&backdrop) = parts.first() {
        send_struct(backdrop, "setFrame:", Rect::new(0.0, 0.0, size.width, size.height));
    }
    let items_count = collections::array_items(get_id(overlay, "peekItems")).len();
    let layout = compute_layout(size, items_count);
    if let Some(&card) = parts.get(1) {
        send_struct(card, "setFrame:", layout.card);
        let preview_controller = get_id(overlay, "peekController");
        let preview_view = if preview_controller != 0 {
            runtime::send(preview_controller, "view", &[])
        } else {
            0
        };
        if preview_view != 0 && view_state(preview_view).superview == card {
            send_struct(
                preview_view,
                "setFrame:",
                Rect::new(0.0, 0.0, layout.card.size.width, layout.preview_height),
            );
        }
    }
    if let Some(&menu_box) = parts.get(2) {
        if items_count > 0 {
            send_struct(menu_box, "setFrame:", layout.menu);
            let row_height = layout.actions_height / items_count as f64;
            for (index, button) in view_state(menu_box).subviews.clone().into_iter().enumerate() {
                send_struct(
                    button,
                    "setFrame:",
                    Rect::new(0.0, index as f64 * row_height, layout.menu.size.width, row_height),
                );
            }
        }
    }
}

fn flatten_preview_items(list: Id) -> Vec<Id> {
    let group_class = runtime::class_named("UIPreviewActionGroup");
    let mut actions = Vec::new();
    for item in collections::array_items(list) {
        if item == 0 {
            continue;
        }
        if runtime::is_kind_of(item, group_class) {
            actions.extend(collections::array_items(runtime::send(item, "actions", &[])));
        } else {
            actions.push(item);
        }
    }
    actions
}

extern "C" fn peek_dismiss_tapped(overlay: Id, _: Sel, _sender: Id) {
    let context = property_get(overlay, "peekContext").unwrap_or(0) as Id;
    if context != 0 {
        hide_peek_overlay(context);
    }
}

extern "C" fn peek_commit_tapped(overlay: Id, _: Sel, _sender: Id) {
    let context = property_get(overlay, "peekContext").unwrap_or(0) as Id;
    let preview_controller = get_id(overlay, "peekController");
    if context == 0 || preview_controller == 0 {
        return;
    }
    counted::retain(preview_controller);
    hide_peek_overlay(context);
    let delegate = context_delegate(context, 0);
    tell(
        delegate,
        "previewingContext:commitViewController:",
        &[context, preview_controller],
    );
    counted::release(preview_controller);
}

extern "C" fn peek_action_tapped(overlay: Id, _: Sel, button: Id) {
    let context = property_get(overlay, "peekContext").unwrap_or(0) as Id;
    let preview_controller = get_id(overlay, "peekController");
    let items = collections::array_items(get_id(overlay, "peekItems"));
    let index = runtime::send(button, "tag", &[]);
    let Some(&action) = items.get(index) else {
        return;
    };
    counted::retain(action);
    counted::retain(preview_controller);
    if context != 0 {
        hide_peek_overlay(context);
    }
    invoke_preview_action(action, preview_controller);
    counted::release(preview_controller);
    counted::release(action);
}
