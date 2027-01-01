//! What a button with a `UIButtonConfiguration` shows.
//!
//! Its title and subtitle with their letters, its picture or spinner, and the mark of a pop-up.
//!
//! Used by `super::configured_button`, which measures and places it, and by `controls::button_layout`.
//! Uses `super::{button_looks, symbols}`, `controls::{fonts, helpers}`, `graphics` and `apple_objects::runtime`.
//!
//! Main parts, in order: a text and its size, everything a button shows, reading the settings, the letters,
//! the pop-up mark, the wanted symbols, and gathering it all.

use super::button_looks::{held, FILLING, PLAIN, PROMINENT_GLASS};
use super::symbols::{configured_button_symbol, resolved_image_and_sizes};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{rich_box, Rich, Style};
use crate::apple::graphics::geometry::Size;
use crate::apple::screens::controls::control::{control_state, state_get};
use crate::apple::screens::controls::fonts::{font, font_name_and_size, BOLD_FONT, SYSTEM_FONT};
use crate::apple::screens::controls::helpers::get_id;
use crate::apple::screens::views::screen_points;
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::BlockHeader;

const SPINNER_SIDE: f64 = 20.0;

/// One line or block of words, with its letters.
pub(super) struct Words {
    pub(super) plain: String,
    pub(super) attributed: Id,
    pub(super) font: Id,
    pub(super) color: Option<Id>,
    pub(super) lines: isize,
    pub(super) mode: isize,
}

/// Up to the next whole pixel; what adding up lengths leaves over is none.
pub(super) fn ceil_pixel(value: f64) -> f64 {
    const LEFT_OVER: f64 = 1e-6;
    let scale = screen_points().2.max(1.0);
    (value * scale - LEFT_OVER).ceil() / scale
}

impl Words {
    pub(super) fn size(&self, width: f64) -> Size {
        if self.plain.is_empty() {
            return Size::default();
        }
        let style = Style {
            font: font_name_and_size(self.font),
            ..Style::default()
        };
        let text = match self.attributed {
            0 => Rich::plain(&self.plain, style),
            attributed => Rich::of_attributed(attributed, style),
        };
        let (wide, high) = rich_box(&text, width.max(1.0), self.lines, self.mode);
        Size {
            width: ceil_pixel(wide),
            height: ceil_pixel(high),
        }
    }
}

pub(super) struct Shown {
    pub(super) configuration: Id,
    pub(super) title: Words,
    pub(super) subtitle: Words,
    /// The picture resolved for the button's symbol configuration, shared by measuring and drawing.
    pub(super) image: Id,
    /// The room the picture or the spinner takes.
    pub(super) picture: Size,
    /// The picture's alignment-rect size, excluding its alignment insets.
    pub(super) picture_aligned: Size,
    /// How the button wants its symbols.
    pub(super) symbols: Id,
    pub(super) spins: bool,
    pub(super) marked: bool,
}

pub(super) fn whole(object: Id, key: &'static str, usual: u64) -> u64 {
    property_get(object, key).unwrap_or(usual)
}

pub(super) fn real(object: Id, key: &'static str, usual: f64) -> f64 {
    property_get(object, key).map_or(usual, f64::from_bits)
}

/// The letters of one of the two texts: the app's block may change the font and color it starts with.
fn letters(configuration: Id, transformer: &'static str, usual: Id) -> (Id, Option<Id>) {
    let block = held(configuration, transformer);
    if block == 0 {
        return (usual, None);
    }
    let attributes = collections::dictionary_from(&[(string::hand_out("NSFont"), usual)]);
    // SAFETY: a `NSDictionary *(^)(NSDictionary *)`.
    let invoke: extern "C" fn(usize, Id) -> Id =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let changed = invoke(block, attributes);
    counted::release(attributes);
    let wanted = collections::dictionary_named(changed, "NSFont");
    let color = collections::dictionary_named(changed, "NSColor");
    (if wanted == 0 { usual } else { wanted }, (color != 0).then_some(color))
}

/// `NSLineBreakMode`: the first two wrap onto more lines, the others keep to one.
fn lines_for(mode: u64) -> isize {
    isize::from(mode >= 2)
}

fn words(button: Id, configuration: Id) -> (Words, Words) {
    // `UIButtonConfigurationSize`: small and mini have smaller letters.
    let small = matches!(whole(configuration, "buttonSize", 0), 1 | 2);
    let (title_points, subtitle_points) = if small { (15.0, 12.0) } else { (17.0, 13.0) };
    let state = control_state(button);
    let mut attributed = held(configuration, "attributedTitle");
    let mut plain_title = held(configuration, "title");
    if attributed == 0 && plain_title == 0 {
        attributed = state_get(button, "attributedTitle", state);
        if attributed == 0 {
            plain_title = state_get(button, "title", state);
        }
    }
    let text = match attributed {
        0 => plain_title,
        text => runtime::send(text, "string", &[]),
    };
    let plain = if text == 0 { String::new() } else { string::get(text) };
    let bold = whole(configuration, FILLING, PLAIN) == PROMINENT_GLASS;
    let usual = font(if bold { BOLD_FONT } else { SYSTEM_FONT }, title_points);
    let (title_font, title_color) = letters(configuration, "titleTextAttributesTransformer", usual);
    let title_mode = whole(configuration, "titleLineBreakMode", 0);
    let title = Words {
        plain,
        attributed,
        font: title_font,
        color: title_color,
        lines: lines_for(title_mode),
        mode: title_mode as isize,
    };
    let attributed = held(configuration, "attributedSubtitle");
    let text = match attributed {
        0 => held(configuration, "subtitle"),
        text => runtime::send(text, "string", &[]),
    };
    let usual = font(SYSTEM_FONT, subtitle_points);
    let (subtitle_font, subtitle_color) = letters(configuration, "subtitleTextAttributesTransformer", usual);
    let mode = whole(configuration, "subtitleLineBreakMode", 0);
    let subtitle = Words {
        plain: if text == 0 { String::new() } else { string::get(text) },
        attributed,
        font: subtitle_font,
        color: subtitle_color,
        lines: lines_for(mode),
        mode: mode as isize,
    };
    (title, subtitle)
}

/// Whether the button shows the mark of a pop-up: asked for, or its menu chooses its title.
fn is_marked(button: Id, configuration: Id) -> bool {
    // `UIButtonConfigurationIndicator`: automatic, none, popup.
    match whole(configuration, "indicator", 0) {
        2 => true,
        1 => false,
        _ => {
            get_id(button, "menu") != 0
                && property_get(button, "changesSelectionAsPrimaryAction") == Some(1)
                && property_get(button, "showsMenuAsPrimaryAction") == Some(1)
        }
    }
}

fn wanted_symbols(configuration: Id, title: &Words) -> Id {
    configured_button_symbol(
        held(configuration, "preferredSymbolConfigurationForImage"),
        title.font,
        !title.plain.is_empty(),
        matches!(whole(configuration, "buttonSize", 0), 1 | 2),
    )
}

/// How a button with this configuration wants its symbols.
pub(in crate::apple::screens::controls) fn configured_symbols(button: Id, configuration: Id) -> Id {
    wanted_symbols(configuration, &words(button, configuration).0)
}

pub(super) fn shown(button: Id, configuration: Id) -> Shown {
    let (title, subtitle) = words(button, configuration);
    let spins = whole(configuration, "showsActivityIndicator", 0) != 0;
    let raw_image = match held(configuration, "image") {
        0 => state_get(button, "image", control_state(button)),
        image => image,
    };
    let symbols = wanted_symbols(configuration, &title);
    let (image, picture, picture_aligned) = if spins {
        let size = Size {
            width: SPINNER_SIDE,
            height: SPINNER_SIDE,
        };
        (0, size, size)
    } else if raw_image != 0 {
        resolved_image_and_sizes(raw_image, symbols)
    } else {
        (0, Size::default(), Size::default())
    };
    Shown {
        configuration,
        title,
        subtitle,
        image,
        picture,
        picture_aligned,
        symbols,
        spins,
        marked: is_marked(button, configuration),
    }
}
