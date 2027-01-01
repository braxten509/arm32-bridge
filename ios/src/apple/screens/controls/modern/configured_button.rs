//! A button that has a `UIButtonConfiguration`: what it measures, and how its parts are placed and colored.
//!
//! Used by `controls::{button_layout, auto_layout}`. Uses `super::{button_contents, button_looks}`,
//! `controls::{configurations, helpers, button_layout}`, `graphics`, `screens::{traits, views}` and `apple_objects::runtime`.
//!
//! From back to front: the background configuration (through `_UISystemBackgroundView`), the picture or the
//! spinner, the title and subtitle, and the pop-up mark.
//!
//! Main parts, in order: measuring, the public size, colors, and laying out.

use super::button_contents::{ceil_pixel, real, shown, whole, Shown, Words};
use super::button_looks::{
    held, room, CLEAR_GLASS, CONFIGURATION, FILLED, FILLING, GLASS, GRAY, PLAIN, PROMINENT_CLEAR_GLASS,
    PROMINENT_GLASS, TINTED,
};
use crate::apple::core_data::string;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::drawing::{color_rgba, make_color, symbol_picture};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::button_layout::{button_picture_view, button_title_view};
use crate::apple::screens::controls::configurations::{background_view, color_changes};
use crate::apple::screens::controls::control::{control_state, has_own, state_get};
use crate::apple::screens::controls::helpers::{frame_of, get_id, new_view_named, reads_leftwards, set_frame, Insets};
use crate::apple::screens::traits::is_dark_for;
use crate::apple::screens::views::{image_changed, image_info};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};

const STATE_HIGHLIGHTED: usize = 1;
const STATE_DISABLED: usize = 2;
const STATE_SELECTED: usize = 4;
const MARK_WIDTH: f64 = 10.0;
const MARK_GAP: f64 = 4.0;
/// `UIImageRenderingModeAutomatic` and `AlwaysTemplate`.
const AS_USUAL: i64 = 0;
const TEMPLATE: i64 = 2;
/// Our parts, kept by the button.
const BACKGROUND: &str = "configuredBackground";
const SUBTITLE: &str = "configuredSubtitle";
const SPINNER: &str = "configuredSpinner";
const MARK_UP: &str = "configuredMarkUp";
const MARK_DOWN: &str = "configuredMarkDown";

// ----- Measuring -----

struct Measured {
    title: Size,
    subtitle: Size,
    picture: Size,
    words: Size,
    content: Size,
    picture_gap: f64,
    between: f64,
    /// The picture is above or below the words, not beside them.
    stacked: bool,
}

/// `NSDirectionalRectEdge`: top 1, leading 2, bottom 4, trailing 8.
fn placement(shown: &Shown) -> u64 {
    whole(shown.configuration, "imagePlacement", 2)
}

fn measure(shown: &Shown, most_width: f64) -> Measured {
    let configuration = shown.configuration;
    let stacked = matches!(placement(shown), 1 | 4);
    let reserved = real(configuration, "imageReservation", 0.0).max(0.0);
    let mut picture = shown.picture;
    if reserved > 0.0 {
        if stacked {
            picture.height = picture.height.max(reserved);
        } else {
            picture.width = picture.width.max(reserved);
        }
    }
    let has_picture = picture.width > 0.0 || picture.height > 0.0;
    let has_words = !shown.title.plain.is_empty() || !shown.subtitle.plain.is_empty();
    let padding = real(configuration, "imagePadding", 0.0);
    let picture_gap = if has_picture && has_words { padding } else { 0.0 };
    let mark = if shown.marked { MARK_WIDTH + MARK_GAP } else { 0.0 };
    let taken = if stacked {
        mark
    } else {
        mark + picture.width + picture_gap
    };
    let room = (most_width - taken).max(1.0);
    let title = shown.title.size(room);
    let subtitle = shown.subtitle.size(room);
    let both = !shown.title.plain.is_empty() && !shown.subtitle.plain.is_empty();
    let between = if both {
        real(configuration, "titlePadding", 1.0)
    } else {
        0.0
    };
    let words = Size {
        width: title.width.max(subtitle.width),
        height: title.height + subtitle.height + between,
    };
    let content = if stacked {
        Size {
            width: picture.width.max(words.width) + mark,
            height: picture.height + picture_gap + words.height,
        }
    } else {
        Size {
            width: picture.width + picture_gap + words.width + mark,
            height: picture.height.max(words.height),
        }
    };
    Measured {
        title,
        subtitle,
        picture,
        words,
        content,
        picture_gap,
        between,
        stacked,
    }
}

// ----- The size -----

/// The size a configured button asks for; `None` for a button without a configuration.
pub(in crate::apple::screens::controls) fn configured_size(button: Id) -> Option<Size> {
    let configuration = held(button, CONFIGURATION);
    if configuration == 0 {
        return None;
    }
    let shown = shown(button, configuration);
    let measured = measure(&shown, f64::from(u16::MAX));
    let insets = room(configuration, 0);
    let aligned_height = if measured.stacked {
        shown.picture_aligned.height + measured.picture_gap + measured.words.height
    } else {
        shown.picture_aligned.height.max(measured.words.height)
    };
    Some(Size {
        width: ceil_pixel(measured.content.width + insets.left + insets.right),
        height: ceil_pixel((aligned_height + insets.top + insets.bottom).max(measured.content.height)),
    })
}

// ----- Colors -----

struct Colors {
    front: Id,
    title_front: Id,
    fill: Id,
    stroke: Option<Id>,
    glass: bool,
}

fn system(name: &str) -> Id {
    runtime::send(runtime::class_named("UIColor"), name, &[])
}

fn color(rgba: [f64; 4]) -> Id {
    counted::autorelease(make_color(rgba))
}

fn faded(of: Id, alpha: f64) -> Id {
    let [red, green, blue, own] = color_rgba(of).unwrap_or([0.0, 0.0, 0.0, 1.0]);
    color([red, green, blue, own * alpha])
}

fn colors(button: Id, configuration: Id) -> Colors {
    let state = control_state(button);
    let tint = match runtime::send(button, "tintColor", &[]) {
        0 => system("systemBlueColor"),
        tint => tint,
    };
    let dark = is_dark_for(button);
    let mut filling = whole(configuration, FILLING, PLAIN);
    // A chosen button of a toggle stands out more.
    if state & STATE_SELECTED != 0 && whole(configuration, "automaticallyUpdateForSelection", 1) != 0 {
        filling = match filling {
            PLAIN | GRAY => TINTED,
            TINTED => FILLED,
            GLASS | CLEAR_GLASS => PROMINENT_GLASS,
            other => other,
        };
    }
    let base = held(configuration, "baseBackgroundColor");
    let behind = if base == 0 { tint } else { base };
    let mut fill = match filling {
        FILLED => behind,
        TINTED => faded(behind, 0.18),
        GRAY if base != 0 => base,
        GRAY => color([0.47, 0.47, 0.50, 0.16]),
        GLASS if base != 0 => faded(base, 0.55),
        GLASS if dark => color([0.45, 0.45, 0.47, 0.35]),
        GLASS => color([0.98, 0.98, 1.0, 0.72]),
        PROMINENT_GLASS => faded(behind, 0.9),
        CLEAR_GLASS => color([1.0, 1.0, 1.0, if dark { 0.08 } else { 0.22 }]),
        PROMINENT_CLEAR_GLASS => faded(behind, 0.55),
        _ if base != 0 => base,
        _ => color([0.0; 4]),
    };
    let wanted = held(configuration, "baseForegroundColor");
    let mut front = match filling {
        _ if wanted != 0 => wanted,
        FILLED | PROMINENT_GLASS | PROMINENT_CLEAR_GLASS => system("whiteColor"),
        GLASS | CLEAR_GLASS => system("labelColor"),
        _ => tint,
    };
    let state_title_color = if wanted == 0 && filling == PLAIN {
        state_get(button, "titleColor", state)
    } else {
        0
    };
    let mut title_front = if state_title_color != 0 {
        state_title_color
    } else {
        front
    };
    let own_title_color = state_title_color != 0 && has_own(button, "titleColor", state);
    let glass = filling >= GLASS;
    if state & STATE_DISABLED != 0 {
        front = color([0.55, 0.55, 0.58, 0.6]);
        if !own_title_color {
            title_front = front;
        }
        if filling != PLAIN {
            fill = color([0.47, 0.47, 0.50, 0.12]);
        }
    } else if state & STATE_HIGHLIGHTED != 0 {
        if filling == PLAIN {
            front = faded(front, 0.35);
            if !own_title_color {
                title_front = faded(title_front, 0.35);
            }
        } else {
            fill = faded(fill, 0.72);
        }
    }
    let stroke = glass.then(|| color([1.0, 1.0, 1.0, if dark { 0.16 } else { 0.65 }]));
    Colors {
        front,
        title_front,
        fill,
        stroke,
        glass,
    }
}

// ----- Laying out -----

/// The view of ours kept under `key`, made and put into the button the first time.
fn own_part(button: Id, key: &'static str, class: &str) -> Id {
    let known = get_id(button, key);
    if known != 0 {
        return known;
    }
    let view = new_view_named(class, Rect::default());
    runtime::send(view, "setUserInteractionEnabled:", &[0]);
    property_set_object(button, key, view);
    counted::release(view);
    runtime::send(button, "addSubview:", &[view]);
    view
}

fn hide(button: Id, key: &'static str) {
    let view = get_id(button, key);
    if view != 0 {
        runtime::send(view, "setHidden:", &[1]);
    }
}

fn corner_radius(configuration: Id, background: Id, size: Size, glass: bool) -> f64 {
    let own = real(background, "cornerRadius", 0.0);
    let height = size.height;
    // `UIButtonConfigurationCornerStyle`: fixed -1, dynamic, small, medium, large, capsule.
    let radius = match whole(configuration, "cornerStyle", 0) as i64 {
        -1 => own,
        1 => 4.5,
        2 => 5.95,
        3 => 8.75,
        4 => height / 2.0,
        _ if glass => height / 2.0,
        _ if own > 0.0 => own,
        // From iOS 26 on a button that asks for nothing else is a capsule.
        _ if newer_looks() => height / 2.0,
        _ => 5.95,
    };
    radius.min(height / 2.0)
}

fn lay_background(button: Id, configuration: Id, colors: &Colors, size: Size) {
    let asked = runtime::send(configuration, "background", &[]);
    let settings = runtime::send(asked, "copy", &[]);
    if property_get(asked, "backgroundColor").is_none_or(|color| color == 0) {
        runtime::send(settings, "setBackgroundColor:", &[colors.fill]);
    }
    let radius = corner_radius(configuration, asked, size, colors.glass);
    send_struct(settings, "setCornerRadius:", radius);
    if let Some(stroke) = colors.stroke {
        if real(asked, "strokeWidth", 0.0) == 0.0 {
            send_struct(settings, "setStrokeWidth:", 0.5f64);
            runtime::send(settings, "setStrokeColor:", &[stroke]);
        }
        let shadow = runtime::send(settings, "shadowProperties", &[]);
        send_struct(shadow, "setOpacity:", 0.12f64);
        send_struct(shadow, "setRadius:", 8.0f64);
        send_struct(
            shadow,
            "setOffset:",
            Size {
                width: 0.0,
                height: 2.0,
            },
        );
    }
    let mut view = get_id(button, BACKGROUND);
    if view == 0 {
        view = background_view::made(settings, Rect::default());
        property_set_object(button, BACKGROUND, view);
        counted::release(view);
    } else {
        runtime::send(view, "setConfiguration:", &[settings]);
    }
    counted::release(settings);
    runtime::send(button, "insertSubview:atIndex:", &[view, 0]);
    set_frame(view, Rect::new(0.0, 0.0, size.width, size.height));
}

fn set_if_new(label: Id, getter: &str, setter: &str, value: usize) {
    if runtime::send(label, getter, &[]) != value {
        runtime::send(label, setter, &[value]);
    }
}

fn write(label: Id, words: &Words, color: Id, alignment: u64) {
    // Only what changes is set: the title label tells its button of each setting, which lays out again.
    set_if_new(label, "numberOfLines", "setNumberOfLines:", words.lines as usize);
    set_if_new(label, "lineBreakMode", "setLineBreakMode:", words.mode as usize);
    set_if_new(label, "font", "setFont:", words.font);
    set_if_new(label, "textAlignment", "setTextAlignment:", alignment as usize);
    runtime::send(label, "setTextColor:", &[words.color.unwrap_or(color)]);
    if words.attributed != 0 {
        runtime::send(label, "setAttributedText:", &[words.attributed]);
    } else {
        runtime::send(label, "setText:", &[string::hand_out(&words.plain)]);
    }
}

fn show_spinner(button: Id, configuration: Id, front: Id, place: Rect) {
    let spinner = own_part(button, SPINNER, "UIActivityIndicatorView");
    let tint = color_changes::changed(held(configuration, "activityIndicatorColorTransformer"), front);
    runtime::send(spinner, "setColor:", &[tint]);
    runtime::send(spinner, "setHidden:", &[0]);
    set_frame(spinner, place);
    runtime::send(spinner, "startAnimating", &[]);
}

fn show_picture(button: Id, shown: &Shown, front: Id, place: Rect) {
    let mut image = shown.image;
    if image_info(image).is_some_and(|info| info.rendering_mode == AS_USUAL) {
        image = image_changed(image, |info| info.rendering_mode = TEMPLATE);
    }
    let view = button_picture_view(button);
    let tint = color_changes::changed(held(shown.configuration, "imageColorTransformer"), front);
    runtime::send(view, "setTintColor:", &[tint]);
    runtime::send(view, "setPreferredSymbolConfiguration:", &[shown.symbols]);
    runtime::send(view, "setImage:", &[image]);
    runtime::send(view, "setHidden:", &[0]);
    set_frame(view, place);
}

fn show_mark(button: Id, configuration: Id, front: Id, left: f64, middle: f64) {
    let tint = color_changes::changed(held(configuration, "indicatorColorTransformer"), front);
    for (key, name, top) in [
        (MARK_UP, "chevron.up", middle - 8.0),
        (MARK_DOWN, "chevron.down", middle),
    ] {
        let view = own_part(button, key, "UIImageView");
        runtime::send(view, "setImage:", &[symbol_picture(name, 8.0, 1.0)]);
        runtime::send(view, "setTintColor:", &[tint]);
        runtime::send(view, "setHidden:", &[0]);
        set_frame(view, Rect::new(left, top, MARK_WIDTH, 8.0));
    }
}

/// Where the whole content starts along one side, as the control's alignment says.
fn start(alignment: u64, before: f64, after: f64, long: f64, content: f64) -> f64 {
    match alignment {
        1 => before,
        2 => long - after - content,
        _ => before + (long - before - after - content) / 2.0,
    }
}

/// Lays out a configured button; false for a button without a configuration.
pub(in crate::apple::screens::controls) fn lay_out_configured(button: Id) -> bool {
    let configuration = held(button, CONFIGURATION);
    if configuration == 0 {
        hide(button, BACKGROUND);
        return false;
    }
    property_set(button, "background", 0);
    let size = frame_of(button).size;
    let turned = reads_leftwards(button);
    let asked = room(configuration, 0);
    let insets = Insets {
        left: if turned { asked.right } else { asked.left },
        right: if turned { asked.left } else { asked.right },
        ..asked
    };
    let shown = shown(button, configuration);
    let measured = measure(&shown, size.width - insets.left - insets.right);
    let colors = colors(button, configuration);
    lay_background(button, configuration, &colors, size);

    // `UIControlContentHorizontalAlignment`: center, left, right, fill, leading, trailing.
    let across = match property_get(button, "contentHorizontalAlignment").unwrap_or(0) {
        4 if turned => 2,
        4 => 1,
        5 if turned => 1,
        5 => 2,
        other => other,
    };
    let down = property_get(button, "contentVerticalAlignment").unwrap_or(0);
    let content = measured.content;
    let left = start(across, insets.left, insets.right, size.width, content.width);
    let top = start(down, insets.top, insets.bottom, size.height, content.height);
    let mark = if shown.marked { MARK_WIDTH + MARK_GAP } else { 0.0 };
    let edge = placement(&shown);
    // The picture comes first: on top, or at the left once the direction is counted.
    let picture_first = match edge {
        1 => true,
        4 => false,
        2 => !turned,
        _ => turned,
    };
    let (picture, words) = (measured.picture, measured.words);
    let (picture_place, words_left, words_top) = if measured.stacked {
        let wide = content.width - mark;
        let picture_top = if picture_first {
            top
        } else {
            top + words.height + measured.picture_gap
        };
        let words_top = if picture_first {
            top + picture.height + measured.picture_gap
        } else {
            top
        };
        let place = (left + (wide - picture.width) / 2.0, picture_top);
        (place, left + (wide - words.width) / 2.0, words_top)
    } else {
        let picture_left = if picture_first {
            left
        } else {
            left + words.width + measured.picture_gap
        };
        let words_left = if picture_first {
            left + picture.width + measured.picture_gap
        } else {
            left
        };
        let place = (picture_left, top + (content.height - picture.height) / 2.0);
        (place, words_left, top + (content.height - words.height) / 2.0)
    };

    let own = shown.picture;
    let place = Rect::new(
        picture_place.0 + (picture.width - own.width) / 2.0,
        picture_place.1 + (picture.height - own.height) / 2.0,
        own.width,
        own.height,
    );
    if shown.spins {
        hide(button, "imageView");
        show_spinner(button, configuration, colors.front, place);
    } else {
        hide(button, SPINNER);
        if shown.image != 0 {
            show_picture(button, &shown, colors.front, place);
        } else {
            hide(button, "imageView");
        }
    }

    // `UIButtonConfigurationTitleAlignment`: automatic, leading, center, trailing.
    let alignment = match whole(configuration, "titleAlignment", 0) {
        0 if measured.stacked || picture.width == 0.0 => 2,
        0 => 1,
        other => other,
    };
    let text_alignment = match (alignment, turned) {
        (2, _) => 1,
        (1, false) | (3, true) => 0,
        _ => 2,
    };
    if shown.title.plain.is_empty() {
        hide(button, "titleLabel");
    } else {
        let label = button_title_view(button);
        write(label, &shown.title, colors.title_front, text_alignment);
        runtime::send(label, "setHidden:", &[0]);
        set_frame(
            label,
            Rect::new(words_left, words_top, words.width, measured.title.height),
        );
    }
    if shown.subtitle.plain.is_empty() {
        hide(button, SUBTITLE);
    } else {
        let label = own_part(button, SUBTITLE, "UILabel");
        write(label, &shown.subtitle, faded(colors.front, 0.85), text_alignment);
        runtime::send(label, "setHidden:", &[0]);
        let below = words_top + measured.title.height + measured.between;
        set_frame(
            label,
            Rect::new(words_left, below, words.width, measured.subtitle.height),
        );
    }
    if shown.marked {
        let mark_left = if turned {
            left - mark
        } else {
            left + content.width - MARK_WIDTH
        };
        show_mark(button, configuration, colors.front, mark_left, size.height / 2.0);
    } else {
        hide(button, MARK_UP);
        hide(button, MARK_DOWN);
    }
    true
}
