//! Preview and action-menu overlay views presented by `UIDocumentInteractionController`.
//!
//! Used by sibling `document_interaction` to build Quick Look previews, build options and open-in
//! menus, and lay out menu cards when a cross-shape screen turns. Uses `super::{control, fonts,
//! helpers}`, `core_data::string`, `graphics::{geometry, layers}`, `screens::{traits, views}`,
//! `shared`, and `apple_objects::runtime`.
//!
//! Main parts, in order: overlay layout constants, `PreviewPayload`, preview and menu overlay
//! builders, card/button helpers, and `overlay_layout_subviews`.

use super::control::TOUCH_UP_INSIDE;
use super::fonts::{font, BOLD_FONT, SYSTEM_FONT};
use super::helpers::{colored, frame_of, new_view_named};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::traits::{shade_color, tint_blue, Shade};
use crate::apple::screens::views::{allows_cross_shape, place_upright, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const OVERLAY_CLASS: &str = "GameBridgeDocumentOverlayView";

const HEADER_HEIGHT: f64 = 52.0;
const SHEET_MARGIN: f64 = 12.0;
const SHEET_GAP: f64 = 8.0;
const SHEET_MAX_WIDTH: f64 = 400.0;
const ROW_HEIGHT: f64 = 48.0;
const CORNER_RADIUS: f64 = 13.0;
const BUTTON_TEXT_SIZE: f64 = 17.0;

/// `UIViewAutoresizing` masks used when resizing overlays across orientations.
const PIN_RIGHT: usize = 1;
const STRETCH_WIDTH: usize = 2;
const FILLS_PARENT: usize = 2 | 16;

const SURFACE_FILL: Shade = ([0.97, 0.97, 0.98, 0.98], [0.14, 0.14, 0.16, 0.98]);
const TEXT_COLOR: Shade = ([0.08, 0.08, 0.10, 1.0], [0.95, 0.95, 0.97, 1.0]);
const TINT_COLOR: Shade = ([0.0, 0.478, 1.0, 1.0], [0.04, 0.518, 1.0, 1.0]);

pub(super) enum PreviewPayload {
    Image(Id),
    Text(String),
}

/// Builds and returns a retained Quick Look preview overlay sized for `window`.
pub(super) fn build_preview_overlay(owner: Id, window: Id, title_text: &str, payload: PreviewPayload) -> Id {
    let overlay = new_view_named(OVERLAY_CLASS, Rect::default());
    place_upright(window, overlay);
    let turns = allows_cross_shape();
    if turns {
        property_set(overlay, "gamebridgeOverlay", 1);
    }
    runtime::send(overlay, "setBackgroundColor:", &[shade_color(SURFACE_FILL)]);
    property_set(overlay, "documentOwner", owner as u64);
    let bounds = frame_of(overlay);

    let title_label = new_view_named(
        "UILabel",
        Rect::new(80.0, 8.0, (bounds.size.width - 160.0).max(40.0), HEADER_HEIGHT - 16.0),
    );
    runtime::send(title_label, "setText:", &[string::hand_out(title_text)]);
    runtime::send(title_label, "setFont:", &[font(BOLD_FONT, BUTTON_TEXT_SIZE)]);
    runtime::send(title_label, "setTextColor:", &[shade_color(TEXT_COLOR)]);
    runtime::send(title_label, "setTextAlignment:", &[1]);
    runtime::send(overlay, "addSubview:", &[title_label]);

    let done_button = new_view_named(
        "UIButton",
        Rect::new(bounds.size.width - 76.0, 4.0, 68.0, HEADER_HEIGHT - 8.0),
    );
    runtime::send(done_button, "setTitle:forState:", &[string::hand_out("Done"), 0]);
    runtime::send(
        done_button,
        "setTitleColor:forState:",
        &[shade_color(tint_blue(TINT_COLOR)), 0],
    );
    runtime::send(
        done_button,
        "addTarget:action:forControlEvents:",
        &[overlay, runtime::sel("_documentClosePreview:"), TOUCH_UP_INSIDE],
    );
    runtime::send(overlay, "addSubview:", &[done_button]);

    let body_frame = Rect::new(
        0.0,
        HEADER_HEIGHT,
        bounds.size.width,
        (bounds.size.height - HEADER_HEIGHT).max(40.0),
    );
    let body_view = match payload {
        PreviewPayload::Image(image) => {
            let image_view = new_view_named("UIImageView", body_frame);
            runtime::send(image_view, "setImage:", &[image]);
            runtime::send(image_view, "setContentMode:", &[1]);
            image_view
        }
        PreviewPayload::Text(text) => {
            let text_view = new_view_named("UITextView", body_frame);
            runtime::send(text_view, "setEditable:", &[0]);
            runtime::send(text_view, "setText:", &[string::hand_out(&text)]);
            text_view
        }
    };
    runtime::send(overlay, "addSubview:", &[body_view]);
    if turns {
        for (view, mask) in [
            (overlay, FILLS_PARENT),
            (title_label, STRETCH_WIDTH),
            (done_button, PIN_RIGHT),
            (body_view, FILLS_PARENT),
        ] {
            runtime::send(view, "setAutoresizingMask:", &[mask]);
        }
    }
    counted::release(title_label);
    counted::release(done_button);
    counted::release(body_view);
    overlay
}

/// Builds and returns a retained options or open-in menu overlay sized for `window`.
pub(super) fn build_menu_overlay(owner: Id, window: Id, rows: &[(&str, &str)]) -> Id {
    let overlay = new_view_named(OVERLAY_CLASS, Rect::default());
    place_upright(window, overlay);
    let turns = allows_cross_shape();
    if turns {
        runtime::send(overlay, "setAutoresizingMask:", &[FILLS_PARENT]);
        property_set(overlay, "gamebridgeOverlay", 1);
        property_set(overlay, "documentIsMenu", 1);
    }
    property_set(overlay, "documentOwner", owner as u64);
    let bounds = frame_of(overlay);
    if turns {
        property_set(overlay, "drawnWidth", bounds.size.width.to_bits());
        property_set(overlay, "drawnHeight", bounds.size.height.to_bits());
    }

    let backdrop = new_view_named("UIControl", Rect::new(0.0, 0.0, bounds.size.width, bounds.size.height));
    runtime::send(backdrop, "setBackgroundColor:", &[colored([0.0, 0.0, 0.0, 0.4])]);
    runtime::send(
        backdrop,
        "addTarget:action:forControlEvents:",
        &[overlay, runtime::sel("_documentCancelMenu:"), TOUCH_UP_INSIDE],
    );
    runtime::send(overlay, "addSubview:", &[backdrop]);
    counted::release(backdrop);

    let (card_width, card_x, cancel_y) = menu_metrics(bounds.size);
    let cancel_button = make_menu_button(
        Rect::new(card_x, cancel_y, card_width, ROW_HEIGHT),
        "Cancel",
        true,
        overlay,
        "_documentCancelMenu:",
    );
    style_card(cancel_button);
    runtime::send(overlay, "addSubview:", &[cancel_button]);
    counted::release(cancel_button);

    let card_height = rows.len() as f64 * ROW_HEIGHT;
    let card_y = (cancel_y - SHEET_GAP - card_height).max(SHEET_MARGIN);
    let card = new_view_named("UIView", Rect::new(card_x, card_y, card_width, card_height));
    style_card(card);
    for (index, &(label, action)) in rows.iter().enumerate() {
        let button = make_menu_button(
            Rect::new(0.0, index as f64 * ROW_HEIGHT, card_width, ROW_HEIGHT),
            label,
            false,
            overlay,
            action,
        );
        runtime::send(card, "addSubview:", &[button]);
        counted::release(button);
    }
    runtime::send(overlay, "addSubview:", &[card]);
    counted::release(card);
    overlay
}

fn menu_metrics(size: Size) -> (f64, f64, f64) {
    let card_width = (size.width - SHEET_MARGIN * 2.0).clamp(140.0, SHEET_MAX_WIDTH);
    let card_x = (size.width - card_width) * 0.5;
    let cancel_y = (size.height - SHEET_MARGIN - ROW_HEIGHT).max(SHEET_MARGIN);
    (card_width, card_x, cancel_y)
}

fn style_card(view: Id) {
    runtime::send(view, "setBackgroundColor:", &[shade_color(SURFACE_FILL)]);
    let layer = runtime::send(view, "layer", &[]);
    send_struct(layer, "setCornerRadius:", CORNER_RADIUS);
    runtime::send(view, "setClipsToBounds:", &[1]);
}

fn make_menu_button(frame: Rect, title: &str, bold: bool, target: Id, action: &str) -> Id {
    let button = new_view_named("UIButton", frame);
    runtime::send(button, "setTitle:forState:", &[string::hand_out(title), 0]);
    runtime::send(
        button,
        "setTitleColor:forState:",
        &[shade_color(tint_blue(TINT_COLOR)), 0],
    );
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

/// Re-computes menu backdrop, card, row buttons, and cancel button frames when resized after a turn.
pub(super) extern "C" fn overlay_layout_subviews(overlay: Id, _: Sel) {
    super::refresh(overlay);
    super::place_children(overlay);
    if !allows_cross_shape() || view_state(overlay).superview == 0 || property_get(overlay, "documentIsMenu") != Some(1)
    {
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
    let (card_width, card_x, cancel_y) = menu_metrics(size);
    if let Some(&cancel_button) = parts.get(1) {
        send_struct(
            cancel_button,
            "setFrame:",
            Rect::new(card_x, cancel_y, card_width, ROW_HEIGHT),
        );
    }
    if let Some(&card) = parts.get(2) {
        let rows = view_state(card).subviews.clone();
        if !rows.is_empty() {
            let total_height =
                (rows.len() as f64 * ROW_HEIGHT).min((cancel_y - SHEET_GAP - SHEET_MARGIN).max(ROW_HEIGHT));
            let card_y = (cancel_y - SHEET_GAP - total_height).max(SHEET_MARGIN);
            send_struct(card, "setFrame:", Rect::new(card_x, card_y, card_width, total_height));
            let row_height = total_height / rows.len() as f64;
            for (index, button) in rows.into_iter().enumerate() {
                send_struct(
                    button,
                    "setFrame:",
                    Rect::new(0.0, index as f64 * row_height, card_width, row_height),
                );
            }
        }
    }
}
