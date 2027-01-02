//! Visual view hierarchy builders for `UIAlertView` and `UIActionSheet` in iOS 7 and iOS 6 styles.
//!
//! Used by sibling `alerts` (`alert_draw`) when presenting an alert or action sheet over the key
//! window, and by `alerts_tests` (`set_ios6_look`) to test legacy iOS 6 glossy rendering. The iOS 26
//! look is sibling `alert_looks`, which shares the box's parts from here.
//!
//! Uses `super::{alerts, control, fonts, helpers}`, `core_data::{collections, string}`,
//! `graphics::{drawing, geometry}`, `screens::views`, `shared::properties`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: iOS 7 and iOS 6 appearance constants, test look override, `alert_draw`,
//! `keep_on_screen`,
//! shared view/label builders, and iOS 6 glossy button and box rendering.

use super::alert_looks;
use super::alert_room;
use super::alerts::{alert_update_first_other, with_buttons};
use super::control::TOUCH_UP_INSIDE;
use super::fonts::{font, text_size, BOLD_FONT, SYSTEM_FONT};
use super::helpers::{colored, get_id, new_view_named, set_frame, text_of};
use super::scroll::scroll_resize_content;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{glossy_image, Gloss};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::traits::{shade, shade_color, tint_blue, Look, Shade};
use crate::apple::screens::views::{allows_cross_shape, built_for_ios6, key_window, place_upright, view_state};
use crate::apple::shared::properties::{property_get, property_set, property_set_new};
use crate::apple_objects::runtime::{self, Id};

const ALERT_WIDTH: f64 = 270.0;
const ALERT_MARGIN: f64 = 16.0;
const ALERT_BUTTON_HEIGHT: f64 = 44.0;
const ALERT_FIELD_HEIGHT: f64 = 24.0;
const ALERT_MAX_SHEET_WIDTH: f64 = 400.0;
/// The room kept above and below a box that is higher than the screen.
const ALERT_SCREEN_MARGIN: f64 = 8.0;
/// How much of its buttons such a box always shows: one and a half, so that a player sees there are more.
const ALERT_LEAST_BUTTONS: f64 = 1.5 * ALERT_BUTTON_HEIGHT;
const EDITING_CHANGED: usize = 1 << 17;
const EDITING_DID_END_ON_EXIT: usize = 1 << 19;
/// `UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight`.
const FILLS_WINDOW: usize = 2 | 16;

/// iOS 7 system blue tint for alert buttons.
const TINT: Shade = ([0.0, 0.478, 1.0, 1.0], [0.04, 0.518, 1.0, 1.0]);
const DESTRUCTIVE: Shade = ([1.0, 0.231, 0.188, 1.0], [1.0, 0.271, 0.227, 1.0]);
const DISABLED_TITLE: [f64; 4] = [0.6, 0.6, 0.6, 1.0];
const LINE: Shade = ([0.8, 0.8, 0.8, 1.0], [0.33, 0.33, 0.345, 1.0]);
const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
/// The words, and the ground of a text field.
const TEXT: Shade = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
const FIELD: Shade = ([1.0, 1.0, 1.0, 1.0], [0.11, 0.11, 0.118, 1.0]);
const BACKDROP: [f64; 4] = [0.0, 0.0, 0.0, 0.4];
const PANEL_BACKGROUND: Shade = ([0.97, 0.97, 0.97, 1.0], [0.145, 0.145, 0.155, 1.0]);
const SHEET_TITLE_COLOR: Shade = ([0.56, 0.56, 0.58, 1.0], [0.56, 0.56, 0.58, 1.0]);

const IOS6_ALERT_WIDTH: f64 = 284.0;
const IOS6_ALERT_MARGIN: f64 = 11.0;
const IOS6_BUTTON_HEIGHT: f64 = 43.0;
const IOS6_BUTTON_GAP: f64 = 8.0;
const IOS6_SHEET_BUTTON_WIDTH: f64 = 280.0;
const IOS6_SHEET_BUTTON_HEIGHT: f64 = 44.0;
const IOS6_FIELD_HEIGHT: f64 = 29.0;
const IOS6_SHEET_TITLE_COLOR: [f64; 4] = [0.85, 0.85, 0.87, 1.0];

/// Dark blue glossy box style used for alerts in apps linked against the iOS 6 SDK or older.
const IOS6_ALERT_BOX: Gloss = Gloss {
    top: [0.16, 0.24, 0.46, 0.92],
    bottom: [0.03, 0.08, 0.26, 0.92],
    shine: 0.22,
    shine_depth: 0.18,
    edge: [0.86, 0.89, 0.96, 0.9],
    edge_width: 2.0,
    radius: 9.0,
};

/// Dark translucent glossy sheet background used for action sheets in iOS 6 style.
const IOS6_SHEET_BOX: Gloss = Gloss {
    top: [0.36, 0.38, 0.43, 0.9],
    bottom: [0.07, 0.08, 0.11, 0.9],
    shine: 0.12,
    shine_depth: 0.06,
    edge: [0.0, 0.0, 0.0, 0.0],
    edge_width: 0.0,
    radius: 0.0,
};

#[cfg(feature = "own_tests")]
thread_local! {
    /// Forces iOS 6 alert styling (`Some(true)`), iOS 7 (`Some(false)`), or app SDK default (`None`).
    static IOS6_LOOK: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Overrides iOS 6 alert rendering on the current thread during unit tests.
#[cfg(feature = "own_tests")]
pub(super) fn set_ios6_look(enabled: Option<bool>) {
    IOS6_LOOK.with(|cell| cell.set(enabled));
}

/// Reports whether `this`'s current size differs from the size it was last drawn for.
pub(super) fn needs_relayout(this: Id) -> bool {
    let size = view_state(this).frame.size;
    if size.width <= 0.0 || size.height <= 0.0 {
        return false;
    }
    let (Some(wide), Some(high)) = (property_get(this, "drawnWidth"), property_get(this, "drawnHeight")) else {
        return false;
    };
    (size.width - f64::from_bits(wide)).abs() > 0.5 || (size.height - f64::from_bits(high)).abs() > 0.5
}

/// Builds the alert or action sheet subviews over the key window, returning `false` if no window exists.
///
/// Renders a dimmed backdrop blocking game touches plus a centered alert box (or bottom sheet)
/// with title, message, text fields, and interactive buttons in iOS 7 or iOS 6 style.
pub(super) fn alert_draw(this: Id, sheet: bool) -> bool {
    alert_draw_inner(this, sheet, false)
}

/// Rebuilds an already shown alert or action sheet for its resized overlay bounds after a turn.
pub(super) fn alert_redraw(this: Id, sheet: bool) -> bool {
    alert_draw_inner(this, sheet, true)
}

fn alert_draw_inner(this: Id, sheet: bool, is_relayout: bool) -> bool {
    let window = key_window();
    if window == 0 {
        return false;
    }
    let old_children = if is_relayout {
        alert_room::forget_panel_of(this);
        view_state(this).subviews.clone()
    } else {
        for child in view_state(this).subviews.clone() {
            runtime::send(child, "removeFromSuperview", &[]);
        }
        Vec::new()
    };
    let saved_offsets = if is_relayout {
        alert_room::saved_scroll_offsets(this)
    } else {
        Vec::new()
    };
    let _look = Look::of(window);
    if !is_relayout {
        place_upright(window, this);
        if allows_cross_shape() {
            runtime::send(this, "setAutoresizingMask:", &[FILLS_WINDOW]);
            property_set(this, "gamebridgeOverlay", 1);
        }
    }
    let area = view_state(this).frame.size;
    if allows_cross_shape() {
        property_set(this, "drawnWidth", area.width.to_bits());
        property_set(this, "drawnHeight", area.height.to_bits());
    }
    runtime::send(this, "setBackgroundColor:", &[colored(BACKDROP)]);
    if ios6_look() {
        ios6_alert_draw(this, sheet, window, area, is_relayout, &old_children, &saved_offsets);
        return true;
    }
    if newer_looks() {
        alert_looks::draw(this, sheet, window, area, is_relayout, &old_children, &saved_offsets);
        return true;
    }
    let width = if sheet {
        (area.width - ALERT_MARGIN).min(ALERT_MAX_SHEET_WIDTH)
    } else {
        ALERT_WIDTH
    };
    let inner = width - 2.0 * ALERT_MARGIN;
    let panel = add_view(this, "UIView", Rect::default(), Some(shade(PANEL_BACKGROUND)));

    let (title, message) = (text_of(get_id(this, "title")), text_of(get_id(this, "message")));
    let mut y = if title.is_empty() && message.is_empty() {
        0.0
    } else {
        20.0
    };
    let (title_font, title_color) = if sheet {
        (font(SYSTEM_FONT, 13.0), shade(SHEET_TITLE_COLOR))
    } else {
        (font(BOLD_FONT, 17.0), shade(TEXT))
    };
    y += add_alert_label(panel, &title, title_font, title_color, y, inner);
    if !title.is_empty() && !message.is_empty() {
        y += 4.0;
    }
    y += add_alert_label(panel, &message, font(SYSTEM_FONT, 13.0), shade(TEXT), y, inner);
    let fields = collections::array_items(get_id(this, "textFields"));
    for (index, &field) in fields.iter().enumerate() {
        y += if index == 0 { 14.0 } else { 0.0 };
        let frame = Rect::new(ALERT_MARGIN, y, inner, ALERT_FIELD_HEIGHT);
        add_view(
            panel,
            "UIView",
            Rect::new(frame.origin.x - 0.5, y - 0.5, inner + 1.0, ALERT_FIELD_HEIGHT + 1.0),
            Some(shade(LINE)),
        );
        set_frame(field, frame);
        runtime::send(field, "setBackgroundColor:", &[shade_color(FIELD)]);
        runtime::send(field, "setBorderStyle:", &[3]);
        if get_id(field, "font") == 0 {
            runtime::send(field, "setFont:", &[font(SYSTEM_FONT, 13.0)]);
        }
        runtime::send(panel, "addSubview:", &[field]);
        if !is_relayout {
            wire_alert_field(this, field);
        }
        y += ALERT_FIELD_HEIGHT;
    }
    y += add_content(this, panel, y, width);
    if y > 0.0 {
        y += 20.0;
    }

    let buttons = with_buttons(this, |buttons| buttons.clone());
    let side_by_side = !sheet && buttons.titles.len() == 2;
    let mut made = Vec::new();
    for (index, title) in buttons.titles.iter().enumerate() {
        let frame = if side_by_side {
            Rect::new(index as f64 * width / 2.0, y, width / 2.0, ALERT_BUTTON_HEIGHT)
        } else {
            Rect::new(0.0, y + index as f64 * ALERT_BUTTON_HEIGHT, width, ALERT_BUTTON_HEIGHT)
        };
        add_view(
            panel,
            "UIView",
            Rect::new(frame.origin.x, frame.origin.y, frame.size.width, 0.5),
            Some(shade(LINE)),
        );
        if side_by_side && index == 1 {
            add_view(
                panel,
                "UIView",
                Rect::new(frame.origin.x, frame.origin.y, 0.5, frame.size.height),
                Some(shade(LINE)),
            );
        }
        let button = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[0]);
        set_frame(button, frame);
        runtime::send(button, "setTitle:forState:", &[string::make(title), 0]);
        let signed_index = index as isize;
        let color = if signed_index == buttons.destructive {
            shade(DESTRUCTIVE)
        } else {
            shade(tint_blue(TINT))
        };
        runtime::send(button, "setTitleColor:forState:", &[colored(color), 0]);
        runtime::send(button, "setTitleColor:forState:", &[colored(DISABLED_TITLE), 2]);
        let bold = signed_index == buttons.cancel && !sheet;
        runtime::send(
            runtime::send(button, "titleLabel", &[]),
            "setFont:",
            &[font(if bold { BOLD_FONT } else { SYSTEM_FONT }, 17.0)],
        );
        runtime::send(button, "setTag:", &[signed_index as usize]);
        runtime::send(
            button,
            "addTarget:action:forControlEvents:",
            &[this, runtime::sel("gamebridgeAlertButton:"), TOUCH_UP_INSIDE],
        );
        runtime::send(panel, "addSubview:", &[button]);
        made.push(button);
    }
    let rows = if side_by_side { 1 } else { made.len() };
    let whole = y + rows as f64 * ALERT_BUTTON_HEIGHT;
    let [text_shown, height] = keep_on_screen(panel, width, [y, whole], area.height, ALERT_LEAST_BUTTONS);
    if height < whole {
        add_view(
            panel,
            "UIView",
            Rect::new(0.0, text_shown, width, 0.5),
            Some(shade(LINE)),
        );
        alert_room::restore_scroll_offsets(panel, &saved_offsets);
    }
    let top = if sheet {
        area.height - height - 8.0
    } else {
        ((area.height - height) / 2.0).max(0.0)
    };
    set_frame(
        panel,
        Rect::new(((area.width - width) / 2.0).round(), top.round(), width, height),
    );
    finish_alert_attach(this, window, sheet, &made, &fields, is_relayout, &old_children);
    true
}

/// Puts the text and the buttons of a box higher than the screen in two parts that scroll.
///
/// `parts` are where the buttons start and where they end. As Apple measures it: the text gets the room it
/// needs, but the buttons keep at least `least_buttons`. A box that fits stays as it is. Gives where the
/// buttons start and end now.
pub(super) fn keep_on_screen(
    panel: Id,
    width: f64,
    parts: [f64; 2],
    screen_height: f64,
    least_buttons: f64,
) -> [f64; 2] {
    let [text_height, whole] = parts;
    let most = screen_height - 2.0 * ALERT_SCREEN_MARGIN;
    if whole <= most {
        return parts;
    }
    let buttons_height = whole - text_height;
    let text_shown = text_height.min(most - buttons_height.min(least_buttons));
    let children = view_state(panel).subviews.clone();
    let scrolled = |top: f64, shown: f64, holds: f64| {
        let part = add_view(panel, "UIScrollView", Rect::new(0.0, top, width, shown), None);
        scroll_resize_content(part, runtime::sel("setContentSize:"), Size { width, height: holds });
        part
    };
    let text_part = scrolled(0.0, text_shown, text_height);
    let button_part = scrolled(text_shown, most - text_shown, buttons_height);
    for child in children {
        let mut frame = view_state(child).frame;
        let is_button_part = frame.origin.y >= text_height;
        if is_button_part {
            frame.origin.y -= text_height;
            set_frame(child, frame);
        }
        let part = if is_button_part { button_part } else { text_part };
        runtime::send(part, "addSubview:", &[child]);
    }
    [text_shown, most]
}

pub(super) fn wire_alert_field(this: Id, field: Id) {
    runtime::send(
        field,
        "addTarget:action:forControlEvents:",
        &[this, runtime::sel("gamebridgeAlertTextChanged:"), EDITING_CHANGED],
    );
    runtime::send(
        field,
        "addTarget:action:forControlEvents:",
        &[this, runtime::sel("gamebridgeAlertReturn:"), EDITING_DID_END_ON_EXIT],
    );
}

pub(super) fn finish_alert_attach(
    this: Id,
    window: Id,
    sheet: bool,
    made: &[Id],
    fields: &[Id],
    is_relayout: bool,
    old_children: &[Id],
) {
    for &child in old_children {
        runtime::send(child, "removeFromSuperview", &[]);
    }
    property_set_new(this, "shownButtons", collections::array_from(made));
    if !is_relayout || view_state(this).superview != window {
        runtime::send(window, "addSubview:", &[this]);
    }
    if !sheet {
        alert_update_first_other(this);
    }
    if !is_relayout {
        if let Some(&first) = fields.first() {
            runtime::send(first, "becomeFirstResponder", &[]);
        }
    }
}

pub(super) fn add_view(parent: Id, class: &str, frame: Rect, background: Option<[f64; 4]>) -> Id {
    let view = new_view_named(class, frame);
    if let Some(rgba) = background {
        runtime::send(view, "setBackgroundColor:", &[colored(rgba)]);
    }
    runtime::send(parent, "addSubview:", &[view]);
    view
}

/// Adds the view of the controller an app put into the box, as high as it prefers, and returns its height.
pub(super) fn add_content(this: Id, panel: Id, y: f64, width: f64) -> f64 {
    let controller = get_id(this, "contentController");
    if controller == 0 {
        return 0.0;
    }
    let view = runtime::send(controller, "view", &[]);
    let height = property_get(controller, "popoverSize.h").map_or(0.0, f64::from_bits);
    set_frame(view, Rect::new(0.0, y, width, height));
    runtime::send(panel, "addSubview:", &[view]);
    height
}

/// Adds a centered multi-line `UILabel` of `text` at `y` and returns its height.
fn add_alert_label(parent: Id, text: &str, label_font: Id, color: [f64; 4], y: f64, width: f64) -> f64 {
    if text.is_empty() {
        return 0.0;
    }
    let height = text_size(text, label_font, width, 0).height;
    let label = add_view(parent, "UILabel", Rect::new(ALERT_MARGIN, y, width, height), None);
    runtime::send(label, "setText:", &[string::make(text)]);
    runtime::send(label, "setFont:", &[label_font]);
    runtime::send(label, "setTextColor:", &[colored(color)]);
    runtime::send(label, "setTextAlignment:", &[1]);
    runtime::send(label, "setNumberOfLines:", &[0]);
    height
}

fn ios6_look() -> bool {
    #[cfg(feature = "own_tests")]
    if let Some(look) = IOS6_LOOK.with(|cell| cell.get()) {
        return look;
    }
    built_for_ios6()
}

fn ios6_alert_button_look(cancel: bool, pressed: bool) -> Gloss {
    let (top, bottom) = match (cancel, pressed) {
        (_, true) => ([0.55, 0.66, 0.92, 0.95], [0.27, 0.38, 0.76, 0.95]),
        (true, false) => ([0.30, 0.34, 0.47, 0.85], [0.11, 0.14, 0.27, 0.85]),
        (false, false) => ([0.46, 0.51, 0.63, 0.85], [0.21, 0.25, 0.40, 0.85]),
    };
    Gloss {
        top,
        bottom,
        shine: 0.3,
        shine_depth: 0.5,
        edge: [0.04, 0.07, 0.18, 0.9],
        edge_width: 1.0,
        radius: 5.0,
    }
}

fn ios6_sheet_button_look(destructive: bool, cancel: bool, pressed: bool) -> (Gloss, [f64; 4]) {
    let (top, bottom, title) = if pressed {
        ([0.40, 0.55, 0.95, 1.0], [0.15, 0.32, 0.82, 1.0], WHITE)
    } else if destructive {
        ([0.96, 0.38, 0.33, 1.0], [0.74, 0.07, 0.05, 1.0], WHITE)
    } else if cancel {
        ([0.36, 0.36, 0.39, 1.0], [0.14, 0.14, 0.17, 1.0], WHITE)
    } else {
        (WHITE, [0.84, 0.84, 0.86, 1.0], BLACK)
    };
    (
        Gloss {
            top,
            bottom,
            shine: 0.25,
            shine_depth: 0.5,
            edge: [0.0, 0.0, 0.0, 0.6],
            edge_width: 1.0,
            radius: 6.0,
        },
        title,
    )
}

#[allow(clippy::too_many_arguments)]
fn ios6_button(
    this: Id,
    panel: Id,
    frame: Rect,
    title: &str,
    index: isize,
    looks: [Gloss; 2],
    title_color: [f64; 4],
    size: f64,
) -> Id {
    let button = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[0]);
    set_frame(button, frame);
    for (look, state) in looks.iter().zip([0usize, 1]) {
        let picture = glossy_image(frame.size.width, frame.size.height, look);
        runtime::send(button, "setBackgroundImage:forState:", &[picture, state]);
    }
    runtime::send(button, "setAdjustsImageWhenHighlighted:", &[0]);
    runtime::send(button, "setTitle:forState:", &[string::make(title), 0]);
    runtime::send(button, "setTitleColor:forState:", &[colored(title_color), 0]);
    runtime::send(button, "setTitleColor:forState:", &[colored(WHITE), 1]);
    runtime::send(button, "setTitleColor:forState:", &[colored(DISABLED_TITLE), 2]);
    runtime::send(
        runtime::send(button, "titleLabel", &[]),
        "setFont:",
        &[font(BOLD_FONT, size)],
    );
    runtime::send(button, "setTag:", &[index as usize]);
    runtime::send(
        button,
        "addTarget:action:forControlEvents:",
        &[this, runtime::sel("gamebridgeAlertButton:"), TOUCH_UP_INSIDE],
    );
    runtime::send(panel, "addSubview:", &[button]);
    button
}

/// Builds an iOS 6 glossy alert box or dark translucent action sheet inside `window`.
fn ios6_alert_draw(
    this: Id,
    sheet: bool,
    window: Id,
    area: Size,
    is_relayout: bool,
    old_children: &[Id],
    saved_offsets: &[Point],
) {
    let width = if sheet { area.width } else { IOS6_ALERT_WIDTH };
    let inner = width - 2.0 * ALERT_MARGIN;
    let panel = add_view(this, "UIImageView", Rect::default(), None);
    runtime::send(panel, "setUserInteractionEnabled:", &[1]);

    let (title, message) = (text_of(get_id(this, "title")), text_of(get_id(this, "message")));
    let mut y = if title.is_empty() && message.is_empty() {
        8.0
    } else {
        16.0
    };
    let (title_font, title_color) = if sheet {
        (font(SYSTEM_FONT, 13.0), IOS6_SHEET_TITLE_COLOR)
    } else {
        (font(BOLD_FONT, 18.0), WHITE)
    };
    y += add_alert_label(panel, &title, title_font, title_color, y, inner);
    if !title.is_empty() && !message.is_empty() {
        y += 6.0;
    }
    y += add_alert_label(
        panel,
        &message,
        font(SYSTEM_FONT, 16.0),
        if sheet { title_color } else { WHITE },
        y,
        inner,
    );
    let fields = collections::array_items(get_id(this, "textFields"));
    for (index, &field) in fields.iter().enumerate() {
        y += if index == 0 { 12.0 } else { 6.0 };
        set_frame(
            field,
            Rect::new(
                IOS6_ALERT_MARGIN + 2.0,
                y,
                width - 2.0 * (IOS6_ALERT_MARGIN + 2.0),
                IOS6_FIELD_HEIGHT,
            ),
        );
        runtime::send(field, "setBackgroundColor:", &[colored(WHITE)]);
        runtime::send(field, "setBorderStyle:", &[2]);
        if get_id(field, "font") == 0 {
            runtime::send(field, "setFont:", &[font(SYSTEM_FONT, 16.0)]);
        }
        runtime::send(panel, "addSubview:", &[field]);
        if !is_relayout {
            wire_alert_field(this, field);
        }
        y += IOS6_FIELD_HEIGHT;
    }
    y += if y > 16.0 { 14.0 } else { 0.0 };
    let text_end = y;

    let buttons = with_buttons(this, |buttons| buttons.clone());
    let side_by_side = !sheet && buttons.titles.len() == 2;
    let mut made = Vec::new();
    for (index, title) in buttons.titles.iter().enumerate() {
        let signed_index = index as isize;
        let button = if sheet {
            let x = ((width - IOS6_SHEET_BUTTON_WIDTH) / 2.0).max(IOS6_ALERT_MARGIN);
            let frame = Rect::new(x, y, width - 2.0 * x, IOS6_SHEET_BUTTON_HEIGHT);
            let frame = if signed_index == buttons.cancel && index > 0 {
                Rect {
                    origin: Point { x, y: y + 6.0 },
                    ..frame
                }
            } else {
                frame
            };
            y = frame.origin.y + IOS6_SHEET_BUTTON_HEIGHT + IOS6_BUTTON_GAP;
            let destructive = signed_index == buttons.destructive;
            let cancel = signed_index == buttons.cancel;
            let (look, title_color) = ios6_sheet_button_look(destructive, cancel, false);
            let (pressed, _) = ios6_sheet_button_look(destructive, cancel, true);
            ios6_button(
                this,
                panel,
                frame,
                title,
                signed_index,
                [look, pressed],
                title_color,
                19.0,
            )
        } else {
            let frame = if side_by_side {
                let half = (width - 2.0 * IOS6_ALERT_MARGIN - IOS6_BUTTON_GAP) / 2.0;
                Rect::new(
                    IOS6_ALERT_MARGIN + index as f64 * (half + IOS6_BUTTON_GAP),
                    y,
                    half,
                    IOS6_BUTTON_HEIGHT,
                )
            } else {
                Rect::new(
                    IOS6_ALERT_MARGIN,
                    y + index as f64 * (IOS6_BUTTON_HEIGHT + IOS6_BUTTON_GAP),
                    width - 2.0 * IOS6_ALERT_MARGIN,
                    IOS6_BUTTON_HEIGHT,
                )
            };
            let cancel = signed_index == buttons.cancel;
            let looks = [
                ios6_alert_button_look(cancel, false),
                ios6_alert_button_look(cancel, true),
            ];
            ios6_button(this, panel, frame, title, signed_index, looks, WHITE, 18.0)
        };
        made.push(button);
    }
    let height = if sheet {
        y + 12.0
    } else {
        let rows = if side_by_side { 1 } else { made.len() } as f64;
        y + rows * IOS6_BUTTON_HEIGHT + (rows - 1.0).max(0.0) * IOS6_BUTTON_GAP + 15.0
    };
    // Older boxes show as many buttons as they can: they take up to half of the screen.
    let [_, height] = keep_on_screen(panel, width, [text_end, height], area.height, area.height / 2.0);
    alert_room::restore_scroll_offsets(panel, saved_offsets);
    let look = if sheet { IOS6_SHEET_BOX } else { IOS6_ALERT_BOX };
    runtime::send(panel, "setImage:", &[glossy_image(width, height, &look)]);
    let top = if sheet {
        area.height - height
    } else {
        ((area.height - height) / 2.0).max(0.0)
    };
    set_frame(
        panel,
        Rect::new(((area.width - width) / 2.0).round(), top.round(), width, height),
    );
    finish_alert_attach(this, window, sheet, &made, &fields, is_relayout, old_children);
}
