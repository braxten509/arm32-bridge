//! The middle of a navigation bar: title and subtitle, the title's menu, renaming, and center items.
//!
//! Used by `controls::bar_layout`. Uses `super::{commands, document_properties, groups, large_titles,
//! renaming}`, `controls::{bar_appearances, bar_layout, fonts, helpers}` and `apple_objects::runtime`.
//!
//! A navigator centers its title; a browser and an editor put it beside the back button. Center items that do
//! not fit, and always those of a navigator, go into a menu at the right.
//!
//! Main parts, in order: `lay_title`, center items, the words, and the title's menu.

use super::{commands, decorations, document_properties, groups, large_titles, renaming};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{symbol_picture, SIDE_PER_POINT};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::bar_appearances::{self, Part};
use crate::apple::screens::controls::bar_layout::place_items;
use crate::apple::screens::controls::fonts::{font, text_size, BOLD_FONT, SYSTEM_FONT};
use crate::apple::screens::controls::helpers::{frame_of, get_id, new_view_named, set_frame, text_of};
use crate::apple::screens::controls::{is_symbol_image, symbol_configuration_for_font};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::BlockHeader;

/// `UINavigationItemStyleNavigator`.
const NAVIGATOR: u64 = 0;
const TITLE_SIZE: f64 = 17.0;
const SUBTITLE_SIZE: f64 = 12.0;
const TITLE_LINE: f64 = 21.0;
const SUBTITLE_LINE: f64 = 15.0;
const OVERFLOW_WIDTH: f64 = 36.0;
const BUTTON_HEIGHT: f64 = 32.0;
const CHEVRON_ROOM: f64 = 16.0;
const SPACING: f64 = 8.0;

/// Where the items of the two sides leave room.
#[derive(Clone, Copy)]
pub(in crate::apple::screens::controls) struct Room {
    pub(in crate::apple::screens::controls) left: f64,
    pub(in crate::apple::screens::controls) right: f64,
    pub(in crate::apple::screens::controls) width: f64,
    pub(in crate::apple::screens::controls) height: f64,
}

/// Puts the middle of a navigation bar into the room between its sides.
pub(in crate::apple::screens::controls) fn lay_title(bar: Id, item: Id, mut room: Room) {
    let leads = runtime::send(item, "style", &[]) as u64 != NAVIGATOR;
    let center = groups::items_of(get_id(item, groups::CENTER));
    let further = get_id(item, "additionalOverflowItems");
    let beside = leads && !center.is_empty() && further == 0 && center_fits(&center, item, room);
    if !beside && (!center.is_empty() || further != 0) {
        place_overflow(bar, &center, further, room);
        room.right += OVERFLOW_WIDTH;
    }
    let title_end = place_words(bar, item, leads, room);
    if beside {
        let wide: f64 = widths(&center);
        let free = (room.width - room.right - title_end - SPACING).max(0.0);
        let start = title_end + SPACING + ((free - wide) / 2.0).max(0.0);
        let mut placed = Vec::new();
        let button_y = (room.height - BUTTON_HEIGHT) / 2.0;
        place_items(bar, &center, start, button_y, None, &mut placed);
        decorations::decorate(bar, &placed);
    }
}

// ----- Center items -----

/// About how wide these items are.
fn widths(items: &[Id]) -> f64 {
    items
        .iter()
        .map(|&item| {
            let custom = get_id(item, "customView");
            if custom != 0 {
                return frame_of(custom).size.width + SPACING;
            }
            let title = text_of(get_id(item, "title"));
            if get_id(item, "image") != 0 || title.is_empty() {
                44.0
            } else {
                text_size(&title, font(SYSTEM_FONT, TITLE_SIZE), 200.0, 1).width + 16.0 + SPACING
            }
        })
        .sum()
}

fn center_fits(items: &[Id], item: Id, room: Room) -> bool {
    let title = text_of(get_id(item, "title"));
    let wide = text_size(&title, font(BOLD_FONT, TITLE_SIZE), 300.0, 1).width;
    widths(items) + wide + 2.0 * SPACING <= room.width - room.left - room.right
}

fn place_overflow(bar: Id, items: &[Id], further: Id, room: Room) {
    let left = room.width - room.right - OVERFLOW_WIDTH;
    let frame = Rect::new(left, (room.height - BUTTON_HEIGHT) / 2.0, OVERFLOW_WIDTH, BUTTON_HEIGHT);
    let button = own(bar, "UIButton", frame);
    let picture = symbol_picture("ellipsis", 22.0 / SIDE_PER_POINT, 1.0);
    runtime::send(button, "setImage:forState:", &[picture, 0]);
    runtime::send(button, "setMenu:", &[commands::overflow(items, further)]);
    runtime::send(button, "setShowsMenuAsPrimaryAction:", &[1]);
}

// ----- The words -----

/// A view of the bar's own, taken away when the bar is drawn again.
fn own(bar: Id, class: &str, frame: Rect) -> Id {
    let view = new_view_named(class, frame);
    property_set(view, "barManaged", 1);
    runtime::send(bar, "addSubview:", &[view]);
    counted::release(view);
    view
}

fn write(label: Id, plain: Id, attributed: Id, letters: Id, color: Id) {
    runtime::send(label, "setFont:", &[letters]);
    runtime::send(label, "setTextColor:", &[color]);
    if attributed != 0 {
        runtime::send(label, "setAttributedText:", &[attributed]);
    } else {
        runtime::send(label, "setText:", &[plain]);
    }
}

fn measured(plain: Id, attributed: Id, letters: Id) -> f64 {
    let text = match attributed {
        0 => text_of(plain),
        rich => text_of(runtime::send(rich, "string", &[])),
    };
    if text.is_empty() {
        0.0
    } else {
        text_size(&text, letters, 1000.0, 1).width.ceil()
    }
}

/// Draws the title (or title view, or renaming field) and says where it ends.
fn place_words(bar: Id, item: Id, leads: bool, room: Room) -> f64 {
    let free = (room.width - room.left - room.right).max(0.0);
    let centered = (room.width - 2.0 * room.left.max(room.right)).max(0.0);
    let start = |wide: f64| match leads {
        true => room.left,
        false => (room.width - wide) / 2.0,
    };
    let field = renaming::field_for(item);
    if field != 0 {
        let wide = if leads { free } else { centered }.max(80.0);
        set_frame(field, Rect::new(start(wide), (room.height - 32.0) / 2.0, wide, 32.0));
        runtime::send(bar, "addSubview:", &[field]);
        return start(wide) + wide;
    }
    // A large title below stands in for the small one until it has scrolled away.
    if large_titles::small_title_hidden(bar) {
        return room.left;
    }
    let title_view = get_id(item, "titleView");
    if title_view != 0 {
        property_set(title_view, "barManaged", 1);
        let size = frame_of(title_view).size;
        let wide = size.width.clamp(1.0, if leads { free } else { centered }.max(1.0));
        let tall = size.height.clamp(1.0, room.height);
        set_frame(
            title_view,
            Rect::new(start(wide), (room.height - tall) / 2.0, wide, tall),
        );
        runtime::send(bar, "addSubview:", &[title_view]);
        return start(wide) + wide;
    }
    let plain = get_id(item, "title");
    let attributed = get_id(item, "attributedTitle");
    let subtitle = get_id(item, "subtitle");
    let rich_subtitle = get_id(item, "attributedSubtitle");
    let subtitle_view = get_id(item, "subtitleView");
    let (letters, color) = bar_appearances::title_look(bar, Part::Title, font(BOLD_FONT, TITLE_SIZE));
    let secondary = runtime::send(runtime::class_named("UIColor"), "secondaryLabelColor", &[]);
    let (small, small_color) = bar_appearances::title_look(bar, Part::Subtitle, font(SYSTEM_FONT, SUBTITLE_SIZE));
    let small_color = if small_color.1 { small_color.0 } else { secondary };
    let title_wide = measured(plain, attributed, letters);
    let under_wide = if subtitle_view != 0 {
        frame_of(subtitle_view).size.width
    } else {
        measured(subtitle, rich_subtitle, small)
    };
    let menu = title_menu(item);
    let chevron = if menu != 0 { CHEVRON_ROOM } else { 0.0 };
    let picture = document_properties::icon(item);
    let icon = if picture != 0 { 22.0 } else { 0.0 };
    let wide = (title_wide + chevron + icon)
        .max(under_wide)
        .min(if leads { free } else { centered });
    if wide <= 0.0 {
        return room.left;
    }
    let left = start(wide);
    let two_lines = under_wide > 0.0;
    let top = if two_lines {
        (room.height - TITLE_LINE - SUBTITLE_LINE) / 2.0
    } else {
        (room.height - TITLE_LINE) / 2.0
    };
    let line = title_wide.min((wide - chevron - icon).max(0.0));
    let across = if leads {
        left
    } else {
        left + (wide - line - chevron - icon) / 2.0
    };
    if picture != 0 {
        let view = own(bar, "UIImageView", Rect::new(across, top + 1.0, 18.0, 18.0));
        runtime::send(view, "setContentMode:", &[1]);
        if is_symbol_image(picture) {
            let symbol_configuration = symbol_configuration_for_font(letters);
            runtime::send(view, "setPreferredSymbolConfiguration:", &[symbol_configuration]);
        }
        runtime::send(view, "setImage:", &[picture]);
    }
    if line > 0.0 {
        let label = own(bar, "UILabel", Rect::new(across + icon, top, line, TITLE_LINE));
        write(label, plain, attributed, letters, color.0);
    }
    if menu != 0 {
        let frame = Rect::new(across + icon + line + 4.0, top + 5.0, 11.0, 11.0);
        let view = own(bar, "UIImageView", frame);
        let drawing = symbol_picture("chevron.down", 11.0 / SIDE_PER_POINT, 1.3);
        runtime::send(view, "setContentMode:", &[1]);
        runtime::send(view, "setImage:", &[drawing]);
        runtime::send(view, "setTintColor:", &[secondary]);
    }
    if two_lines {
        let under = under_wide.min(wide);
        let x = if leads { left } else { left + (wide - under) / 2.0 };
        let frame = Rect::new(x, top + TITLE_LINE, under, SUBTITLE_LINE);
        if subtitle_view != 0 {
            property_set(subtitle_view, "barManaged", 1);
            set_frame(subtitle_view, frame);
            runtime::send(bar, "addSubview:", &[subtitle_view]);
        } else {
            let label = own(bar, "UILabel", frame);
            write(label, subtitle, rich_subtitle, small, small_color);
        }
    }
    if menu != 0 {
        let button = own(bar, "UIButton", Rect::new(left, 0.0, wide, room.height));
        runtime::send(button, "setMenu:", &[menu]);
        runtime::send(button, "setShowsMenuAsPrimaryAction:", &[1]);
    }
    left + wide
}

// ----- The title's menu -----

/// The menu a tap on the title opens, or 0 for a title that opens none.
fn title_menu(item: Id) -> Id {
    let provider = get_id(item, "titleMenuProvider");
    let mut suggested = Vec::new();
    if renaming::can_rename(item) {
        let pencil = string::hand_out("pencil");
        let image = runtime::send(runtime::class_named("UIImage"), "systemImageNamed:", &[pencil]);
        let title = string::hand_out("Rename");
        suggested.push(commands::command(commands::RENAME, item, title, image));
    }
    if document_properties::shares(item) {
        let title = string::hand_out("Share");
        suggested.push(commands::command(commands::SHARE, item, title, 0));
    }
    if provider == 0 {
        return match suggested.is_empty() {
            true => 0,
            false => commands::menu(string::hand_out(""), &suggested),
        };
    }
    let list = collections::array_autoreleased(&suggested);
    // SAFETY: a `UIMenu *(^)(NSArray<UIMenuElement *> *)`.
    let invoke: extern "C" fn(usize, Id) -> Id =
        unsafe { std::mem::transmute((*(provider as *const BlockHeader)).invoke) };
    invoke(provider, list)
}
