//! The iOS 26 look of `UIAlertView`, `UIAlertController` and `UIActionSheet`: a wide glass box.
//!
//! Used by sibling `alert_drawing` (`alert_draw`) for apps told the newer looks, and by
//! `alert_controller` (`fill_preferred`). Uses that sibling's shared parts, `super::{alerts,
//! control_parts, fonts, helpers, surfaces::glass}`, `graphics::geometry` and `screens::traits`.
//!
//! Main parts, in order: the measures and fills, `draw`, `fill_preferred`, and the parts of the box.
//! The measures are iOS 27.3's (`differences/apple-27/newer_looks.txt`): a 320-point box with corners of
//! 34, words 30 points in, and capsule buttons 48 high, 16 from the edges and 8 apart.

use super::alert_drawing::{add_content, add_view, finish_alert_attach, keep_on_screen, wire_alert_field};
use super::alert_room::restore_scroll_offsets;
use super::alerts::with_buttons;
use super::control::TOUCH_UP_INSIDE;
use super::control_parts::round;
use super::fonts::{font, text_size, BOLD_FONT, SYSTEM_FONT};
use super::helpers::{colored, get_id, set_frame, text_of};
use super::surfaces::glass;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::traits::{shade, shade_color, system_blue, Shade};
use crate::apple_objects::runtime::{self, Id};

const BOX_WIDTH: f64 = 320.0;
/// The room kept beside a box on a screen too narrow for it.
const BOX_SIDE: f64 = 8.0;
const BOX_RADIUS: f64 = 34.0;
const TEXT_SIDE: f64 = 30.0;
const TITLE_TOP: f64 = 22.0;
const TITLE_GAP: f64 = 8.0;
const TEXT_END: f64 = 4.0;
const TITLE_SIZE: f64 = 17.0;
const MESSAGE_SIZE: f64 = 15.0;
const BUTTON_TEXT_SIZE: f64 = 17.0;
const BUTTON_HEIGHT: f64 = 48.0;
const BUTTON_SIDE: f64 = 16.0;
const BUTTON_GAP: f64 = 8.0;
/// Above the text fields, and the room each takes.
const FIELDS_TOP: f64 = 12.0;
const FIELD_SLOT: f64 = 52.0;
const FIELD_HEIGHT: f64 = 44.0;
const FIELD_TEXT_SIDE: f64 = 14.0;
/// How much of its buttons a box higher than the screen always shows.
const LEAST_BUTTONS: f64 = 1.5 * BUTTON_HEIGHT;

/// Apple's tertiary system fill, the ground of a button or text field on glass.
const FILL: Shade = ([0.463, 0.463, 0.502, 0.12], [0.463, 0.463, 0.502, 0.24]);
const TEXT: Shade = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
pub(super) const NEWER_DESTRUCTIVE: Shade = ([1.0, 0.22, 0.235, 1.0], [1.0, 0.259, 0.271, 1.0]);
const DISABLED_TITLE: [f64; 4] = [0.6, 0.6, 0.6, 1.0];
const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
const BACKDROP: [f64; 4] = [0.0, 0.0, 0.0, 0.2];

/// Builds the box in the middle of `area`. Parameters are those of `alert_draw`.
///
/// An action sheet shows no cancel button, as Apple's does not: a touch beside the box cancels.
pub(super) fn draw(
    this: Id,
    sheet: bool,
    window: Id,
    area: Size,
    is_relayout: bool,
    old_children: &[Id],
    saved_offsets: &[Point],
) {
    runtime::send(this, "setBackgroundColor:", &[colored(BACKDROP)]);
    let width = BOX_WIDTH.min(area.width - 2.0 * BOX_SIDE);
    let buttons = with_buttons(this, |buttons| buttons.clone());
    // A cancel number that names no button cancels nothing.
    let named = usize::try_from(buttons.cancel).is_ok_and(|index| index < buttons.titles.len());
    let hidden = if sheet && named && buttons.titles.len() > 1 {
        buttons.cancel
    } else {
        -1
    };
    if hidden >= 0 {
        add_outside(this, area, hidden);
    }
    let panel = add_view(this, "UIView", Rect::default(), None);
    let mut y = add_words(this, panel, width);
    let fields = collections::array_items(get_id(this, "textFields"));
    add_fields(this, panel, &fields, &mut y, width, is_relayout);
    y += add_content(this, panel, y, width);

    let shown = buttons.titles.len() - usize::from(hidden >= 0);
    let side_by_side = !sheet && shown == 2;
    let rows = if side_by_side { 1 } else { shown };
    let top = if y > 0.0 { y + BUTTON_SIDE } else { BUTTON_SIDE };
    let across = width - 2.0 * BUTTON_SIDE;
    let mut made = Vec::new();
    let mut place = 0;
    for (index, title) in buttons.titles.iter().enumerate() {
        let signed_index = index as isize;
        let frame = if side_by_side {
            let each = (across - BUTTON_GAP) / 2.0;
            let x = BUTTON_SIDE + place as f64 * (each + BUTTON_GAP);
            Rect::new(x, top, each, BUTTON_HEIGHT)
        } else {
            let down = top + place as f64 * (BUTTON_HEIGHT + BUTTON_GAP);
            Rect::new(BUTTON_SIDE, down, across, BUTTON_HEIGHT)
        };
        let color = if signed_index == buttons.destructive {
            NEWER_DESTRUCTIVE
        } else {
            TEXT
        };
        let button = add_button(this, title, frame, signed_index, color);
        runtime::send(panel, "addSubview:", &[button]);
        if signed_index == hidden {
            runtime::send(button, "setHidden:", &[1]);
        } else {
            place += 1;
        }
        made.push(button);
    }
    let buttons_height = match rows {
        0 => 0.0,
        rows => rows as f64 * (BUTTON_HEIGHT + BUTTON_GAP) - BUTTON_GAP + 2.0 * BUTTON_SIDE,
    };
    let whole = y + buttons_height;
    let [_, height] = keep_on_screen(panel, width, [y, whole], area.height, LEAST_BUTTONS);
    restore_scroll_offsets(panel, saved_offsets);
    let frame = Rect::new(
        ((area.width - width) / 2.0).round(),
        ((area.height - height) / 2.0).max(0.0).round(),
        width,
        height,
    );
    set_frame(panel, frame);
    round(panel, BOX_RADIUS);
    let bounds = Rect::new(0.0, 0.0, width, height);
    glass::keep_panel(panel, "alertGlass", bounds, BOX_RADIUS);
    finish_alert_attach(this, window, sheet, &made, &fields, is_relayout, old_children);
}

/// Shows the preferred action's button filled with the tint, its words white.
pub(super) fn fill_preferred(button: Id) {
    runtime::send(button, "setBackgroundColor:", &[shade_color(system_blue())]);
    runtime::send(button, "setTitleColor:forState:", &[colored(WHITE), 0]);
}

/// Adds the title and the message, leading edge aligned, and returns where they end.
fn add_words(this: Id, panel: Id, width: f64) -> f64 {
    let title = text_of(get_id(this, "title"));
    let message = text_of(get_id(this, "message"));
    if title.is_empty() && message.is_empty() {
        return 0.0;
    }
    let inner = width - 2.0 * TEXT_SIDE;
    let mut y = TITLE_TOP;
    let words = [
        (&title, font(BOLD_FONT, TITLE_SIZE)),
        (&message, font(SYSTEM_FONT, MESSAGE_SIZE)),
    ];
    for (text, text_font) in words {
        if text.is_empty() {
            continue;
        }
        if y > TITLE_TOP {
            y += TITLE_GAP;
        }
        let height = text_size(text, text_font, inner, 0).height;
        let frame = Rect::new(TEXT_SIDE, y, inner, height);
        let label = add_view(panel, "UILabel", frame, None);
        runtime::send(label, "setText:", &[string::make(text)]);
        runtime::send(label, "setFont:", &[text_font]);
        runtime::send(label, "setTextColor:", &[colored(shade(TEXT))]);
        runtime::send(label, "setNumberOfLines:", &[0]);
        y += height;
    }
    y + TEXT_END
}

/// Puts the text fields under the words, each on a capsule of its own.
fn add_fields(this: Id, panel: Id, fields: &[Id], y: &mut f64, width: f64, is_relayout: bool) {
    if !fields.is_empty() {
        *y += FIELDS_TOP;
    }
    for &field in fields {
        let top = *y + (FIELD_SLOT - FIELD_HEIGHT) / 2.0;
        let ground = Rect::new(BUTTON_SIDE, top, width - 2.0 * BUTTON_SIDE, FIELD_HEIGHT);
        let back = add_view(panel, "UIView", ground, Some(shade(FILL)));
        round(back, FIELD_HEIGHT / 2.0);
        let inner = ground.size.width - 2.0 * FIELD_TEXT_SIDE;
        set_frame(
            field,
            Rect::new(BUTTON_SIDE + FIELD_TEXT_SIDE, top, inner, FIELD_HEIGHT),
        );
        runtime::send(field, "setBackgroundColor:", &[0]);
        runtime::send(field, "setBorderStyle:", &[0]);
        if get_id(field, "font") == 0 {
            runtime::send(field, "setFont:", &[font(SYSTEM_FONT, BUTTON_TEXT_SIZE)]);
        }
        runtime::send(panel, "addSubview:", &[field]);
        if !is_relayout {
            wire_alert_field(this, field);
        }
        *y += FIELD_SLOT;
    }
}

/// One capsule button that tells the alert its number.
fn add_button(this: Id, title: &str, frame: Rect, index: isize, color: Shade) -> Id {
    let button = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[0]);
    set_frame(button, frame);
    runtime::send(button, "setBackgroundColor:", &[shade_color(FILL)]);
    round(button, frame.size.height / 2.0);
    runtime::send(button, "setTitle:forState:", &[string::make(title), 0]);
    runtime::send(button, "setTitleColor:forState:", &[colored(shade(color)), 0]);
    runtime::send(button, "setTitleColor:forState:", &[colored(DISABLED_TITLE), 2]);
    runtime::send(
        runtime::send(button, "titleLabel", &[]),
        "setFont:",
        &[font(SYSTEM_FONT, BUTTON_TEXT_SIZE)],
    );
    tap(button, this, index);
    button
}

/// Covers the screen behind the box with a clear button that presses the cancel button's number.
fn add_outside(this: Id, area: Size, cancel: isize) {
    let outside = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[0]);
    set_frame(outside, Rect::new(0.0, 0.0, area.width, area.height));
    tap(outside, this, cancel);
    runtime::send(this, "addSubview:", &[outside]);
}

fn tap(button: Id, this: Id, index: isize) {
    runtime::send(button, "setTag:", &[index as usize]);
    runtime::send(
        button,
        "addTarget:action:forControlEvents:",
        &[this, runtime::sel("gamebridgeAlertButton:"), TOUCH_UP_INSIDE],
    );
}
