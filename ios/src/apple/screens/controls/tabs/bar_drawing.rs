//! What a tab bar draws: its background, the items with pictures, titles and badges, and its other shapes.
//!
//! Used by `super::{bar, controller, customizing}`. Uses `super::bar`, `controls::{bar_appearances,
//! fonts, helpers}`, `graphics`, `screens::{traits, views}`, `shared::{counted, properties}` and
//! `apple_objects::runtime`.
//!
//! A phone's bar stacks picture over title and keeps five places, the fifth being "More" when there is more
//! to show. A wide bar puts them side by side, a bar at the top is a capsule, a minimized one a circle.
//!
//! Main parts, in order: which items show, `draw`, the background, one item, and badges.

use super::bar::{items_of, BAR_HEIGHT};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::bar_appearances;
use crate::apple::screens::controls::fonts::{font, text_size, BOLD_FONT, SYSTEM_FONT};
use crate::apple::screens::controls::helpers::{
    class_is, colored, frame_of, get_flag, get_float, get_id, new_view_named, set_frame, text_of,
};
use crate::apple::screens::controls::{
    chosen_tint, is_symbol_image, resolve_symbol_image, symbol_configuration_with_scale, tint_of,
};
use crate::apple::screens::traits::{shade_color, Shade};
use crate::apple::screens::views::{image_changed, image_info, image_points, screen_points, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};

/// As many places as a phone's bar has.
const PHONE_PLACES: usize = 5;
/// A screen this wide lays items out side by side.
const WIDE: f64 = 700.0;
const TOUCH_UP_INSIDE: usize = 1 << 6;
const STACKED_TITLE_SIZE: f64 = 10.0;
const INLINE_TITLE_SIZE: f64 = 13.0;
/// `UIImageSymbolScaleLarge` for tab bar item symbols.
const TAB_SYMBOL_SCALE: isize = 3;
const ICON: f64 = 26.0;
const CIRCLE: f64 = 48.0;
/// `UITabBarItemPositioningCentered`.
const CENTERED: u64 = 2;
/// `UIImageRenderingMode`: as the place asks, and always in the color around it.
const AS_USUAL: i64 = 0;
const TEMPLATE: i64 = 2;
const FILL_RGBA: Shade = ([0.96, 0.96, 0.97, 0.96], [0.09, 0.09, 0.09, 0.96]);
const CAPSULE_RGBA: Shade = ([1.0, 1.0, 1.0, 0.94], [0.16, 0.16, 0.18, 0.94]);
const EDGE_RGBA: [f64; 4] = [0.0, 0.0, 0.0, 0.3];
const CLEAR: [f64; 4] = [0.0, 0.0, 0.0, 0.0];
const TINT_RGBA: Shade = ([0.0, 0.48, 1.0, 1.0], [0.04, 0.518, 1.0, 1.0]);
const GRAY_RGBA: Shade = ([0.57, 0.57, 0.57, 1.0], [0.56, 0.56, 0.58, 1.0]);
const RED_RGBA: Shade = ([1.0, 0.23, 0.19, 1.0], [1.0, 0.27, 0.23, 1.0]);
const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];

/// The item that stands for those without a place, made once for each bar.
fn more_item(bar: Id) -> Id {
    let known = get_id(bar, "moreItem");
    if known != 0 {
        return known;
    }
    let made = runtime::send(runtime::class_named("UITabBarItem"), "alloc", &[]);
    // `UITabBarSystemItemMore`.
    let made = runtime::send(made, "initWithTabBarSystemItem:tag:", &[0, usize::MAX]);
    property_set_object(bar, "moreItem", made);
    counted::release(made);
    made
}

/// The items that have a place of their own in the bar.
pub(super) fn shown_items(bar: Id) -> Vec<Id> {
    let mut list = items_of(bar);
    let (width, _, _) = screen_points();
    let is_controllers = get_id(bar, "owningTabBarController") != 0;
    if is_controllers && width < WIDE && list.len() > PHONE_PLACES {
        list.truncate(PHONE_PLACES - 1);
        list.push(more_item(bar));
    }
    list
}

/// The item drawn as chosen: "More" stands for the chosen one when it has no place.
fn chosen(bar: Id, shown: &[Id]) -> Id {
    let selected = get_id(bar, "selectedItem");
    let more = get_id(bar, "moreItem");
    let has_more = more != 0 && shown.contains(&more);
    match shown.contains(&selected) || selected == 0 || !has_more {
        true => selected,
        false => more,
    }
}

fn clear_parts(bar: Id) {
    for child in view_state(bar).subviews.clone() {
        if get_flag(child, "tabManaged", false) {
            runtime::send(child, "removeFromSuperview", &[]);
        }
    }
}

/// A part of the bar's own that lets touches through.
fn part(parent: Id, class: &str, frame: Rect) -> Id {
    let view = new_view_named(class, frame);
    property_set(view, "tabManaged", 1);
    runtime::send(view, "setUserInteractionEnabled:", &[0]);
    runtime::send(parent, "addSubview:", &[view]);
    counted::autorelease(view);
    view
}

fn round(view: Id, radius: f64) {
    let layer = runtime::send(view, "layer", &[]);
    send_struct(layer, "setCornerRadius:", radius);
}

fn fill(view: Id, color: Id) {
    runtime::send(view, "setBackgroundColor:", &[color]);
}

/// Draws the bar anew.
pub(super) fn draw(bar: Id) {
    if !class_is(bar, "UITabBar") {
        return;
    }
    clear_parts(bar);
    let size = frame_of(bar).size;
    let height = if size.height > 0.0 { size.height } else { BAR_HEIGHT };
    let size = Size {
        width: size.width,
        height,
    };
    let shown = shown_items(bar);
    let selected = chosen(bar, &shown);
    if get_flag(bar, "tabMinimized", false) {
        draw_circle(bar, &shown, selected);
    } else {
        draw_row(bar, size, &shown, selected);
    }
}

// ----- The background -----

/// The bar's own fill, picture and top edge.
fn draw_background(bar: Id, size: Size) {
    let look = bar_appearances::of(bar);
    let color = bar_appearances::background_color(bar).unwrap_or_else(|| match get_id(bar, "barTintColor") {
        0 => shade_color(FILL_RGBA),
        own => own,
    });
    property_set(bar, "background", color as u64);
    let whole = Rect::new(0.0, 0.0, size.width, size.height);
    let picture = match bar_appearances::object(look, "backgroundImage") {
        0 => get_id(bar, "backgroundImage"),
        own => own,
    };
    if picture != 0 {
        let view = part(bar, "UIImageView", whole);
        runtime::send(view, "setImage:", &[picture]);
    }
    let shadow = match bar_appearances::object(look, "shadowImage") {
        0 => get_id(bar, "shadowImage"),
        own => own,
    };
    if shadow != 0 {
        let thick = image_points(shadow).height;
        let view = part(bar, "UIImageView", Rect::new(0.0, -thick, size.width, thick));
        runtime::send(view, "setImage:", &[shadow]);
        return;
    }
    let edge = bar_appearances::edge_color(bar).unwrap_or_else(|| colored(EDGE_RGBA));
    if edge != 0 {
        let thick = 1.0 / screen_points().2.max(1.0);
        let line = part(bar, "UIView", Rect::new(0.0, 0.0, size.width, thick));
        fill(line, edge);
    }
}

fn draw_row(bar: Id, size: Size, shown: &[Id], selected: Id) {
    let at_top = get_flag(bar, "tabAtTop", false);
    let inline = at_top || size.width >= WIDE;
    let count = shown.len().max(1) as f64;
    let centered = at_top || inline || property_get(bar, "itemPositioning") == Some(CENTERED);
    let wished = get_float(bar, "itemWidth", 0.0);
    let spacing = get_float(bar, "itemSpacing", 0.0);
    let slot = match (centered, wished > 0.0) {
        (true, true) => wished,
        (true, false) => (size.width / count).min(if inline { 140.0 } else { 76.0 }),
        (false, _) => size.width / count,
    };
    let row = slot * count + spacing * (count - 1.0);
    let left = if centered {
        ((size.width - row) / 2.0).max(0.0)
    } else {
        0.0
    };
    if at_top {
        property_set(bar, "background", colored(CLEAR) as u64);
        let frame = Rect::new(left - 6.0, 4.0, row + 12.0, size.height - 8.0);
        let capsule = part(bar, "UIView", frame);
        fill(capsule, shade_color(CAPSULE_RGBA));
        round(capsule, frame.size.height / 2.0);
    } else {
        draw_background(bar, size);
    }
    for (index, &item) in shown.iter().enumerate() {
        let x = left + index as f64 * (slot + spacing);
        let frame = Rect::new(x, 0.0, slot, size.height);
        draw_item(bar, item, index, frame, inline, item == selected);
    }
}

/// A minimized bar: the chosen item's picture in a circle at the leading edge.
fn draw_circle(bar: Id, shown: &[Id], selected: Id) {
    property_set(bar, "background", colored(CLEAR) as u64);
    let index = shown.iter().position(|&item| item == selected).unwrap_or(0);
    let Some(&item) = shown.get(index) else {
        return;
    };
    let frame = Rect::new(16.0, (frame_of(bar).size.height - CIRCLE) / 2.0, CIRCLE, CIRCLE);
    let circle = part(bar, "UIView", frame);
    fill(circle, shade_color(CAPSULE_RGBA));
    round(circle, CIRCLE / 2.0);
    let place = Rect::new(
        frame.origin.x + (CIRCLE - ICON) / 2.0,
        frame.origin.y + (CIRCLE - ICON) / 2.0,
        ICON,
        ICON,
    );
    let color = selected_color(bar);
    icon(bar, item, place, color, true);
    touch(bar, frame, index, true);
}

// ----- One item -----

fn selected_color(bar: Id) -> Id {
    let inherited = if chosen_tint(bar) != 0 { tint_of(bar) } else { 0 };
    [get_id(bar, "selectedImageTintColor"), inherited]
        .into_iter()
        .find(|&color| color != 0)
        .unwrap_or_else(|| shade_color(TINT_RGBA))
}

fn icon(bar: Id, item: Id, frame: Rect, color: Id, active: bool) {
    let own = get_id(item, "selectedImage");
    let mut picture = if active && own != 0 { own } else { get_id(item, "image") };
    if picture == 0 {
        return;
    }
    if image_info(picture).is_some_and(|info| info.rendering_mode == AS_USUAL) {
        picture = image_changed(picture, |info| info.rendering_mode = TEMPLATE);
    }
    let view = part(bar, "UIImageView", frame);
    let symbol_configuration = if is_symbol_image(picture) {
        symbol_configuration_with_scale(TAB_SYMBOL_SCALE)
    } else {
        0
    };
    if symbol_configuration != 0 {
        runtime::send(view, "setPreferredSymbolConfiguration:", &[symbol_configuration]);
    }
    // Pictures larger than their place are fitted into it, smaller ones centered.
    let size = image_points(resolve_symbol_image(picture, symbol_configuration));
    let fits = size.width <= frame.size.width && size.height <= frame.size.height;
    runtime::send(view, "setContentMode:", &[if fits { 4 } else { 1 }]);
    runtime::send(view, "setTintColor:", &[color]);
    runtime::send(view, "setImage:", &[picture]);
}

/// An invisible button over a place, for taps.
fn touch(bar: Id, frame: Rect, index: usize, enabled: bool) {
    let button = new_view_named("UIButton", frame);
    property_set(button, "tabManaged", 1);
    property_set(button, "tabItemIndex", index as u64);
    let action = [bar, runtime::sel("gamebridgeTabTapped:"), TOUCH_UP_INSIDE];
    runtime::send(button, "addTarget:action:forControlEvents:", &action);
    runtime::send(button, "setEnabled:", &[usize::from(enabled)]);
    runtime::send(bar, "addSubview:", &[button]);
    counted::autorelease(button);
}

/// The appearance that speaks for an item: its own while chosen, else the bar's.
fn look_for(bar: Id, item: Id, active: bool) -> Id {
    let own = if active { get_id(item, "standardAppearance") } else { 0 };
    match own {
        0 => bar_appearances::of(bar),
        own => own,
    }
}

fn draw_item(bar: Id, item: Id, index: usize, frame: Rect, inline: bool, active: bool) {
    let enabled = get_flag(item, "enabled", true);
    let state = bar_appearances::tab_state(look_for(bar, item, active), inline, active, enabled);
    let attributes = bar_appearances::object(state, "titleTextAttributes");
    let attribute = |name: &str| match attributes {
        0 => 0,
        list => collections::dictionary_named(list, name),
    };
    let usual = if active {
        selected_color(bar)
    } else {
        match get_id(bar, "unselectedItemTintColor") {
            0 => shade_color(GRAY_RGBA),
            own => own,
        }
    };
    let color = match bar_appearances::object(state, "iconColor") {
        0 => usual,
        own => own,
    };
    let text_color = match attribute("NSColor") {
        0 => color,
        own => own,
    };
    let letters = match attribute("NSFont") {
        0 => {
            let name = if active { BOLD_FONT } else { SYSTEM_FONT };
            font(name, if inline { INLINE_TITLE_SIZE } else { STACKED_TITLE_SIZE })
        }
        own => own,
    };
    if active {
        let indicator = match bar_appearances::object(look_for(bar, item, true), "selectionIndicatorImage") {
            0 => get_id(bar, "selectionIndicatorImage"),
            own => own,
        };
        if indicator != 0 {
            let view = part(bar, "UIImageView", frame);
            runtime::send(view, "setImage:", &[indicator]);
        }
    }
    let title = text_of(get_id(item, "title"));
    let wide = match title.is_empty() {
        true => 0.0,
        false => text_size(&title, letters, 200.0, 1).width.ceil().min(frame.size.width),
    };
    let picture = get_id(item, "image") != 0;
    let (icon_frame, label_frame) = if inline {
        let mark = if picture { ICON + 4.0 } else { 0.0 };
        let left = frame.origin.x + ((frame.size.width - mark - wide) / 2.0).max(0.0);
        let middle = frame.origin.y + frame.size.height / 2.0;
        (
            Rect::new(left, middle - ICON / 2.0, ICON, ICON),
            Rect::new(left + mark, middle - 9.0, wide, 18.0),
        )
    } else {
        let top = if title.is_empty() {
            (frame.size.height - ICON) / 2.0
        } else {
            5.0
        };
        let below = if picture {
            33.0
        } else {
            (frame.size.height - 14.0) / 2.0
        };
        (
            Rect::new(frame.origin.x + (frame.size.width - ICON) / 2.0, top, ICON, ICON),
            Rect::new(frame.origin.x + (frame.size.width - wide) / 2.0, below, wide, 14.0),
        )
    };
    icon(bar, item, icon_frame, color, active);
    if wide > 0.0 {
        let mut place = label_frame;
        place.origin.x += get_float(item, "titleOffset.x", 0.0);
        place.origin.y += get_float(item, "titleOffset.y", 0.0);
        let label = part(bar, "UILabel", place);
        runtime::send(label, "setFont:", &[letters]);
        runtime::send(label, "setTextColor:", &[text_color]);
        runtime::send(label, "setText:", &[get_id(item, "title")]);
    }
    let beside = if picture { icon_frame } else { label_frame };
    draw_badge(bar, item, state, beside);
    touch(bar, frame, index, enabled);
}

// ----- Badges -----

/// The red mark at a picture's upper corner; an empty text makes it a dot.
fn draw_badge(bar: Id, item: Id, state: Id, beside: Rect) {
    let value = get_id(item, "badgeValue");
    if value == 0 {
        return;
    }
    let background = [
        get_id(item, "badgeColor"),
        bar_appearances::object(state, "badgeBackgroundColor"),
    ]
    .into_iter()
    .find(|&color| color != 0)
    .unwrap_or_else(|| shade_color(RED_RGBA));
    let attributes = match get_id(item, "badgeTextAttributes") {
        0 => bar_appearances::object(state, "badgeTextAttributes"),
        own => own,
    };
    let attribute = |name: &str| match attributes {
        0 => 0,
        list => collections::dictionary_named(list, name),
    };
    let text = string::get(value);
    let letters = match attribute("NSFont") {
        0 => font(SYSTEM_FONT, 12.0),
        own => own,
    };
    let (wide, tall) = match text.is_empty() {
        true => (10.0, 10.0),
        false => (
            (text_size(&text, letters, 100.0, 1).width.ceil() + 10.0).max(18.0),
            18.0,
        ),
    };
    let frame = Rect::new(
        beside.origin.x + beside.size.width - 8.0,
        beside.origin.y - 3.0,
        wide,
        tall,
    );
    let pill = part(bar, "UIView", frame);
    fill(pill, background);
    round(pill, tall / 2.0);
    if !text.is_empty() {
        let label = part(pill, "UILabel", Rect::new(0.0, 0.0, wide, tall));
        let color = match attribute("NSColor") {
            0 => colored(WHITE),
            own => own,
        };
        runtime::send(label, "setFont:", &[letters]);
        runtime::send(label, "setTextColor:", &[color]);
        runtime::send(label, "setTextAlignment:", &[1]);
        runtime::send(label, "setText:", &[value]);
    }
}

/// Puts the bar where it is to stand, and draws it if that moved it.
pub(super) fn place(bar: Id, frame: Rect) {
    if frame_of(bar) != frame {
        set_frame(bar, frame);
        draw(bar);
    }
}
