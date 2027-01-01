//! Visual layout and managed subview builders for `UINavigationBar` and `UIToolbar`.
//!
//! Used by `super::bars` whenever a bar initializes, resizes, changes style/tint, or updates its
//! items so `bars.rs` stays concise and well below the file line limit.
//!
//! Uses `super::{bars, fonts, helpers}`, `core_data::{collections, string}`, `graphics::{drawing, geometry}`,
//! `screens::views`, `shared::properties`, and `apple_objects::runtime`.
//!
//! Main parts, in order: bar styling constants, public `refresh_bar` and `apply_bar_background`, the
//! bar's own picture and edge, system items, the bar-button factory, and navigation/toolbar layout routines.

use super::bar_appearances::{self, Button};
use super::bar_glass;
use super::bar_items::decorations::{self, is_shown, Placed};
use super::bar_items::title::{lay_title, Room};
use super::bar_items::{custom_view_layout_size, groups, large_titles};
use super::bar_pictures::BACK_INDICATOR;
use super::fonts;
use super::helpers::{class_is, colored, frame_of, get_flag, get_float, get_id, new_view_named, set_frame, text_of};
use super::modern::symbols::{
    is_symbol as is_symbol_image, resolved_with_preferred, symbol_configuration_for_font,
    symbol_configuration_with_scale,
};
use super::presenting::is_pad;
use super::tint::{chosen_tint, tint_of};
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{symbol_picture, SIDE_PER_POINT};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::traits::{is_dark_for, shade_color, tint_blue, Shade};
use crate::apple::screens::views::{
    built_for_ios6, faces_sideways, image_changed, image_info, image_points, screen_points, view_state,
};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const BAR_HEIGHT: f64 = 44.0;
/// A navigation bar's row with the looks of iOS 26; a toolbar keeps `BAR_HEIGHT`.
const NEWER_NAVIGATION_HEIGHT: f64 = 54.0;
/// A navigation bar's row up to iOS 6 on a phone that lies on its side.
const OLD_SIDEWAYS_HEIGHT: f64 = 32.0;
/// Where a bar keeps the pictures a game gave it, for itself and for the shadow at its edge.
pub(super) const BAR_PICTURE: &str = "barPicture";
pub(super) const BAR_SHADOW: &str = "barShadow";
const BAR_HORIZONTAL_PADDING: f64 = 8.0;
const BUTTON_HEIGHT: f64 = 32.0;
const BUTTON_MIN_WIDTH: f64 = 36.0;
const BUTTON_MAX_WIDTH: f64 = 140.0;
const BUTTON_TEXT_PADDING: f64 = 16.0;
const TITLE_FONT_SIZE: f64 = 17.0;
/// `UIImageSymbolScaleLarge` for bar button symbols without an explicit size.
const LARGE_SYMBOL_SCALE: isize = 3;
/// How large the pictures of system items are, and how thin their lines are beside those of other drawings.
const PICTURE_SIDE: f64 = 24.0;
const PICTURE_LINES: f64 = 0.7;
const BACK_ARROW_SIDE: f64 = 26.0;
const TOUCH_UP_INSIDE: usize = 1 << 6;
const DISABLED: usize = 2;
/// `UIBarButtonItemStyleDone`.
const STYLE_DONE: u64 = 2;
const SYSTEM_DONE: isize = 0;
const SYSTEM_FLEXIBLE_SPACE: isize = 5;
const SYSTEM_FIXED_SPACE: isize = 6;
/// `UIImageRenderingMode`: as the place asks, and always in the color around it.
const AS_USUAL: i64 = 0;
const TEMPLATE: i64 = 2;
const LIGHT_BAR_RGBA: [f64; 4] = [0.97, 0.97, 0.97, 0.96];
const DARK_BAR_RGBA: [f64; 4] = [0.12, 0.12, 0.14, 0.94];
const EDGE_RGBA: [f64; 4] = [0.0, 0.0, 0.0, 0.3];
const LIGHT_TEXT_RGBA: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
const DISABLED_TEXT_RGBA: [f64; 4] = [0.6, 0.6, 0.6, 1.0];
const TINT_BLUE_RGBA: Shade = ([0.0, 0.48, 1.0, 1.0], [0.04, 0.518, 1.0, 1.0]);

/// Rebuilds the managed label and button subviews for a `UINavigationBar` or `UIToolbar`.
pub(super) fn refresh_bar(bar: Id) {
    if bar == 0 {
        return;
    }
    apply_bar_background(bar);
    remove_managed_subviews(bar);
    show_own_pictures(bar);
    let buttons = if class_is(bar, "UINavigationBar") {
        layout_navigation_bar(bar)
    } else if class_is(bar, "UIToolbar") {
        layout_toolbar(bar)
    } else {
        Vec::new()
    };
    // The newer looks: the buttons stand on capsules of glass.
    if newer_looks() {
        bar_glass::lay(bar, &buttons);
    }
}

/// Applies the appearance's background, explicit `barTintColor`, or the usual translucent fill of `barStyle`.
pub(super) fn apply_bar_background(bar: Id) {
    if let Some(color) = bar_appearances::background_color(bar) {
        fill_as_usual(bar, color);
        return;
    }
    if get_id(bar, BAR_PICTURE) != 0 {
        if has_usual_fill(bar) {
            property_set(bar, "background", 0);
        }
        return;
    }
    let custom = get_id(bar, "barTintColor");
    if custom != 0 {
        property_set(bar, "background", custom as u64);
        return;
    }
    if get_id(bar, "background") == 0 || has_usual_fill(bar) {
        // The newer toolbar is its buttons' glass alone.
        let rgba = if newer_looks() && class_is(bar, "UIToolbar") {
            [0.0; 4]
        } else if is_dark_bar(bar) {
            DARK_BAR_RGBA
        } else {
            LIGHT_BAR_RGBA
        };
        fill_as_usual(bar, colored(rgba));
    }
}

fn fill_as_usual(bar: Id, color: Id) {
    property_set(bar, "background", color as u64);
    property_set(bar, "defaultBarFill", color as u64);
}

/// Whether the bar still shows the fill it got here. Up to iOS 6 a color the app set since then takes its place;
/// later the bar's own fill lies over that color.
fn has_usual_fill(bar: Id) -> bool {
    let fill = get_id(bar, "defaultBarFill");
    fill != 0 && (!built_for_ios6() || get_id(bar, "background") == fill)
}

fn is_dark_bar(bar: Id) -> bool {
    property_get(bar, "barStyle").unwrap_or(0) as isize != 0 || is_dark_for(bar)
}

fn remove_managed_subviews(bar: Id) {
    for child in view_state(bar).subviews.clone() {
        if get_flag(child, "barManaged", false) {
            runtime::send(child, "removeFromSuperview", &[]);
        }
    }
}

/// Puts a part of the bar's own behind everything else in it.
fn put_behind(bar: Id, part: Id) {
    property_set(part, "barManaged", 1);
    runtime::send(part, "setUserInteractionEnabled:", &[0]);
    runtime::send(bar, "insertSubview:atIndex:", &[part, 0]);
    counted::autorelease(part);
}

/// The picture a game gave the bar, and the line or picture along the edge that touches the screen's content.
fn show_own_pictures(bar: Id) {
    let size = frame_of(bar).size;
    let is_toolbar = class_is(bar, "UIToolbar");
    let place = |thick: f64| {
        let top = if is_toolbar { -thick } else { size.height };
        Rect::new(0.0, top, size.width, thick)
    };
    let look = bar_appearances::of(bar);
    let shadow = match bar_appearances::object(look, "shadowImage") {
        0 => get_id(bar, BAR_SHADOW),
        own => own,
    };
    if shadow != 0 {
        let height = image_points(shadow).height;
        if height > 0.0 {
            let view = new_view_named("UIImageView", place(height));
            runtime::send(view, "setImage:", &[shadow]);
            put_behind(bar, view);
        }
    } else if !built_for_ios6() {
        // An appearance says the edge's color, clear for none.
        let usual = || if newer_looks() { 0 } else { colored(EDGE_RGBA) };
        let color = bar_appearances::edge_color(bar).unwrap_or_else(usual);
        if color != 0 {
            let line = new_view_named("UIView", place(1.0 / screen_points().2.max(1.0)));
            runtime::send(line, "setBackgroundColor:", &[color]);
            put_behind(bar, line);
        }
    }
    let picture = match bar_appearances::object(look, "backgroundImage") {
        0 => get_id(bar, BAR_PICTURE),
        own => own,
    };
    if picture != 0 {
        let view = new_view_named("UIImageView", Rect::new(0.0, 0.0, size.width, size.height));
        runtime::send(view, "setImage:", &[picture]);
        put_behind(bar, view);
    }
}

fn system_item_label(system: isize) -> &'static str {
    match system {
        0 => "Done",
        1 => "Cancel",
        2 => "Edit",
        3 => "Save",
        21 => "Undo",
        22 => "Redo",
        24 => "Close",
        _ => "",
    }
}

/// The drawing of a system item that shows a picture instead of a word.
fn system_item_drawing(system: isize) -> Option<&'static str> {
    Some(match system {
        4 => "plus",
        7 => "square.and.pencil",
        8 => "arrowshape.turn.up.left",
        9 => "square.and.arrow.up",
        10 => "folder",
        11 => "book",
        12 => "magnifyingglass",
        13 => "arrow.clockwise",
        14 => "xmark",
        15 => "camera",
        16 => "trash",
        17 => "play.fill",
        18 => "pause.fill",
        19 => "backward.fill",
        20 => "forward.fill",
        _ => return None,
    })
}

fn button_tint(item: Id, bar: Id) -> Id {
    let inherited = if chosen_tint(bar) != 0 { tint_of(bar) } else { 0 };
    for candidate in [get_id(item, "tintColor"), inherited] {
        // Before iOS 7 a bar's tint colored the bar, not its words.
        if candidate != 0 && !built_for_ios6() {
            return candidate;
        }
    }
    if is_dark_bar(bar) && built_for_ios6() {
        return colored(LIGHT_TEXT_RGBA);
    }
    shade_color(tint_blue(TINT_BLUE_RGBA))
}

/// The font and color in a dictionary of text attributes, 0 for those it doesn't have.
fn wished_look(owner: Id) -> (Id, Id) {
    let attributes = get_id(owner, "titleTextAttributes");
    if attributes == 0 {
        return (0, 0);
    }
    let found = |key: &str| collections::dictionary_named(attributes, key);
    (found("NSFont"), found("NSColor"))
}

/// A button of the bar's own, as wide as its picture and words need.
fn bar_button(picture: Id, title: &str, font: Id, color: Id, tint: Id) -> (Id, f64) {
    let mut width = BUTTON_TEXT_PADDING;
    let button = new_view_named("UIButton", Rect::default());
    property_set(button, "barManaged", 1);
    runtime::send(button, "setTintColor:", &[tint]);
    if picture != 0 {
        let symbol_configuration = if is_symbol_image(picture) {
            if title.is_empty() {
                symbol_configuration_with_scale(LARGE_SYMBOL_SCALE)
            } else {
                symbol_configuration_for_font(font)
            }
        } else {
            0
        };
        if symbol_configuration != 0 {
            runtime::send(
                button,
                "setPreferredSymbolConfiguration:forImageInState:",
                &[symbol_configuration, 0],
            );
        }
        width += image_points(resolved_with_preferred(picture, symbol_configuration)).width;
        runtime::send(button, "setImage:forState:", &[picture, 0]);
    }
    if !title.is_empty() {
        width += fonts::text_size(title, font, 1000.0, 1).width;
        runtime::send(runtime::send(button, "titleLabel", &[]), "setFont:", &[font]);
        runtime::send(button, "setTitle:forState:", &[string::make(title), 0]);
        runtime::send(button, "setTitleColor:forState:", &[color, 0]);
        let gray = colored(DISABLED_TEXT_RGBA);
        runtime::send(button, "setTitleColor:forState:", &[gray, DISABLED]);
    }
    (button, width.clamp(BUTTON_MIN_WIDTH, BUTTON_MAX_WIDTH))
}

fn drawing_of(name: &str, side: f64) -> Id {
    symbol_picture(name, side / SIDE_PER_POINT, PICTURE_LINES)
}

fn bar_row_height(bar: Id) -> f64 {
    if class_is(bar, "UIToolbar") {
        BAR_HEIGHT
    } else {
        navigation_height()
    }
}

fn bar_usable_width(bar: Id) -> f64 {
    let width = frame_of(bar).size.width;
    let whole = if width > 0.0 { width } else { screen_points().0 };
    (whole - BAR_HORIZONTAL_PADDING * 2.0).max(0.0)
}

fn make_bar_button(item: Id, bar: Id) -> (Id, Size) {
    let custom = get_id(item, "customView");
    if custom != 0 {
        property_set(custom, "barManaged", 1);
        return (
            custom,
            custom_view_layout_size(custom, item, bar_usable_width(bar), bar_row_height(bar)),
        );
    }
    let system = property_get(item, "systemItem").map(|raw| raw as isize);
    let mut title = text_of(get_id(item, "title"));
    let mut picture = get_id(item, "image");
    if picture != 0 {
        // A bar shows pictures in its color, unless they ask to stay as they are.
        if image_info(picture).is_some_and(|info| info.rendering_mode == AS_USUAL) {
            picture = image_changed(picture, |info| info.rendering_mode = TEMPLATE);
        }
        title.clear();
    } else if let Some(system) = system.filter(|_| title.is_empty()) {
        match system_item_drawing(system) {
            Some(name) => picture = drawing_of(name, PICTURE_SIDE),
            None => title = system_item_label(system).to_string(),
        }
    }
    let is_strong = property_get(item, "style") == Some(STYLE_DONE) || system == Some(SYSTEM_DONE);
    let (mut wished_font, mut wished_color) = wished_look(item);
    if wished_font == 0 && wished_color == 0 {
        let kind = if is_strong { Button::Done } else { Button::Plain };
        (wished_font, wished_color) = bar_appearances::button_look(bar, kind);
    }
    let font = match wished_font {
        0 => button_font(is_strong),
        font => font,
    };
    let tint = button_tint(item, bar);
    let color = if wished_color != 0 { wished_color } else { tint };
    let (button, measured) = bar_button(picture, &title, font, color, tint);
    property_set(button, "barItem", item as u64);
    let explicit_width = get_float(item, "width", 0.0);
    let width = if explicit_width > 0.0 { explicit_width } else { measured };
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
    super::menus::give_menu(button, item);
    (
        button,
        Size {
            width,
            height: BUTTON_HEIGHT,
        },
    )
}

/// The font a bar's buttons show their titles in.
fn button_font(is_strong: bool) -> Id {
    let name = if is_strong {
        fonts::BOLD_FONT
    } else {
        fonts::SYSTEM_FONT
    };
    fonts::font(name, TITLE_FONT_SIZE)
}

/// How high a navigation bar's row of buttons is. Up to iOS 6 it is lower on a phone that lies on its side.
pub(super) fn navigation_height() -> f64 {
    let (width, height, _) = screen_points();
    if newer_looks() {
        NEWER_NAVIGATION_HEIGHT
    } else if built_for_ios6() && (width > height || faces_sideways()) && !is_pad() {
        OLD_SIDEWAYS_HEIGHT
    } else {
        BAR_HEIGHT
    }
}

/// Lays the bar out and says which buttons it placed.
fn layout_navigation_bar(bar: Id) -> Vec<Placed> {
    let items = collections::array_items(get_id(bar, "items"));
    let Some(&top_item) = items.last() else {
        return Vec::new();
    };
    property_set(top_item, "owningBar", bar as u64);
    if large_titles::hides_top_row(bar) {
        large_titles::lay_below(bar, top_item, 0.0);
        return Vec::new();
    }
    let back_item = items.len().checked_sub(2).map(|index| items[index]).unwrap_or(0);
    let size = frame_of(bar).size;
    let whole = if size.height > 0.0 {
        size.height
    } else {
        navigation_height()
    };
    // A large title or a search bar below takes room of its own.
    let height = (whole - large_titles::extra(bar)).max(1.0);
    let button_y = ((height - BUTTON_HEIGHT) * 0.5).max(0.0);

    let mut placed = Vec::new();
    let mut back_button = None;
    let left = place_left_controls(bar, top_item, back_item, button_y, &mut placed, &mut back_button);
    let mut right_items = groups::right_of(top_item);
    let search = large_titles::search_button(top_item);
    if search != 0 && !right_items.contains(&search) {
        right_items.push(search);
    }
    let right = place_items(
        bar,
        &right_items,
        BAR_HORIZONTAL_PADDING,
        button_y,
        Some(size.width),
        &mut placed,
    );
    decorations::decorate(bar, &placed);
    let room = Room {
        left,
        right,
        width: size.width,
        height,
    };
    lay_title(bar, top_item, room);
    large_titles::lay_below(bar, top_item, height);
    placed.extend(back_button);
    placed
}

/// Puts one side's items beside each other, from the edge inward, and says how much room they take.
pub(super) fn place_items(
    bar: Id,
    items: &[Id],
    start: f64,
    button_y: f64,
    from_right: Option<f64>,
    placed: &mut Vec<Placed>,
) -> f64 {
    let mut room = start;
    for &item in items.iter().filter(|&&item| is_shown(item)) {
        match property_get(item, "systemItem").map(|raw| raw as isize) {
            Some(SYSTEM_FIXED_SPACE) => {
                room += get_float(item, "width", 12.0).max(0.0);
                continue;
            }
            Some(SYSTEM_FLEXIBLE_SPACE) => continue,
            _ => {}
        }
        let (view, button_size) = make_bar_button(item, bar);
        let (width, height) = (button_size.width, button_size.height);
        let is_own = get_id(item, "customView") != 0;
        let top = if is_own {
            ((bar_row_height(bar) - height) / 2.0).round()
        } else {
            button_y
        };
        let x = from_right.map_or(room, |right| right - room - width);
        set_frame(view, Rect::new(x, top, width, height));
        runtime::send(bar, "addSubview:", &[view]);
        if !is_own {
            counted::autorelease(view);
        }
        placed.push(Placed { item, view });
        room += width + BAR_HORIZONTAL_PADDING;
    }
    room
}

fn place_left_controls(
    bar: Id,
    top_item: Id,
    back_item: Id,
    button_y: f64,
    placed: &mut Vec<Placed>,
    back_button: &mut Option<Placed>,
) -> f64 {
    let items = groups::left_of(top_item);
    let is_beside_back = get_flag(top_item, "leftItemsSupplementBackButton", false);
    let mut room = BAR_HORIZONTAL_PADDING;
    if back_item != 0 && !get_flag(top_item, "hidesBackButton", false) && (items.is_empty() || is_beside_back) {
        let (button, taken) = place_back_button(bar, top_item, back_item, button_y);
        *back_button = Some(Placed { item: 0, view: button });
        room = taken;
    }
    place_items(bar, &items, room, button_y, None, placed)
}

/// The arrow and the title of the screen before; says the button and how much room it takes.
fn place_back_button(bar: Id, top_item: Id, back_item: Id, button_y: f64) -> (Id, f64) {
    let custom = get_id(back_item, "backBarButtonItem");
    let own_title = text_of(get_id(back_item, "backButtonTitle"));
    let title = [custom, back_item]
        .into_iter()
        .filter(|&item| item != 0)
        .map(|item| text_of(get_id(item, "title")))
        .find(|title| !title.is_empty() || custom != 0)
        .filter(|title| custom != 0 || !title.is_empty())
        .unwrap_or_else(|| "Back".to_string());
    // `UINavigationItemBackButtonDisplayMode`: as usual, only "Back", or only the arrow.
    let title = match property_get(back_item, "backButtonDisplayMode").unwrap_or(0) {
        1 => "Back".to_string(),
        2 => String::new(),
        _ if !own_title.is_empty() => own_title,
        _ => title,
    };
    let tint = button_tint(custom, bar);
    let (mut wished_font, mut wished_color) = if custom != 0 { wished_look(custom) } else { (0, 0) };
    if wished_font == 0 && wished_color == 0 {
        (wished_font, wished_color) = bar_appearances::button_look(bar, Button::Back);
    }
    let font = if wished_font != 0 {
        wished_font
    } else {
        button_font(false)
    };
    let color = if wished_color != 0 { wished_color } else { tint };
    let arrow = match bar_appearances::object(bar_appearances::of(bar), "backIndicatorImage") {
        0 => match get_id(bar, BACK_INDICATOR) {
            0 => drawing_of("chevron.left", BACK_ARROW_SIDE),
            own => own,
        },
        own => own,
    };
    let (button, width) = bar_button(arrow, &title, font, color, tint);
    // The arrow stands close to the edge, without the room other buttons have beside their words.
    let width = width - BUTTON_TEXT_PADDING + 4.0;
    set_frame(button, Rect::new(0.0, button_y, width, BUTTON_HEIGHT));
    match get_id(top_item, "backAction") {
        0 => {
            let action = [bar, runtime::sel("gamebridgeBackTapped:"), TOUCH_UP_INSIDE];
            runtime::send(button, "addTarget:action:forControlEvents:", &action);
        }
        own => {
            runtime::send(button, "addAction:forControlEvents:", &[own, TOUCH_UP_INSIDE]);
        }
    }
    runtime::send(bar, "addSubview:", &[button]);
    counted::autorelease(button);
    decorations::decorate(bar, &[Placed { item: 0, view: button }]);
    decorations::back_looks(bar, custom, button);
    (button, width + BAR_HORIZONTAL_PADDING)
}

fn layout_toolbar(bar: Id) -> Vec<Placed> {
    let items = collections::array_items(get_id(bar, "items"));
    if items.is_empty() {
        return Vec::new();
    }
    let size = frame_of(bar).size;
    let height = if size.height > 0.0 { size.height } else { BAR_HEIGHT };
    let button_y = ((height - BUTTON_HEIGHT) * 0.5).max(0.0);
    let mut parts: Vec<(Option<Id>, Size, bool, bool)> = Vec::with_capacity(items.len());
    let mut placed = Vec::new();
    let mut fixed_total = BAR_HORIZONTAL_PADDING * 2.0;
    let mut flexible_count = 0usize;
    for item in items.into_iter().filter(|&item| is_shown(item)) {
        match property_get(item, "systemItem").map(|raw| raw as isize) {
            Some(SYSTEM_FLEXIBLE_SPACE) => {
                parts.push((None, Size::default(), true, false));
                flexible_count += 1;
            }
            Some(SYSTEM_FIXED_SPACE) => {
                let gap = get_float(item, "width", 12.0).max(0.0);
                parts.push((
                    None,
                    Size {
                        width: gap,
                        height: 0.0,
                    },
                    false,
                    false,
                ));
                fixed_total += gap;
            }
            _ => {
                let (view, button_size) = make_bar_button(item, bar);
                let is_custom = get_id(item, "customView") != 0;
                parts.push((Some(view), button_size, false, is_custom));
                if !is_custom {
                    counted::autorelease(view);
                }
                placed.push(Placed { item, view });
                fixed_total += button_size.width + BAR_HORIZONTAL_PADDING;
            }
        }
    }
    // There is room between the parts, not after the last one.
    fixed_total -= BAR_HORIZONTAL_PADDING;
    let flex_width = if flexible_count > 0 {
        (size.width - fixed_total).max(0.0) / flexible_count as f64
    } else {
        0.0
    };
    let mut cursor = BAR_HORIZONTAL_PADDING;
    for (view, button_size, is_flexible, is_custom) in parts {
        if is_flexible {
            cursor += flex_width;
        } else if let Some(control) = view {
            let tall = button_size.height;
            let top = if is_custom {
                ((height - tall) / 2.0).round()
            } else {
                button_y
            };
            set_frame(control, Rect::new(cursor, top, button_size.width, tall));
            runtime::send(bar, "addSubview:", &[control]);
            cursor += button_size.width + BAR_HORIZONTAL_PADDING;
        } else {
            cursor += button_size.width;
        }
    }
    decorations::decorate(bar, &placed);
    placed
}
