//! Where the parts of a `UIContentUnavailableView` lie, and which of them go when there is little room.
//!
//! Used by `super::unavailable_view`. Uses `super::unavailable`, `controls::{helpers, modern}`, `shared` and
//! `apple_objects::runtime`.
//!
//! In a low view the picture goes first, then the second text, then the buttons instead of it, at last the text.
//!
//! Main parts, in order: `Shown`, sizes, the room around, `arrange`, and what fits.

use super::unavailable::margins;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::helpers::{get_id, Insets};
use crate::apple::screens::controls::modern::button_ground;
use crate::apple::screens::views::screen_points;
use crate::apple::shared::asking::ask;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Where the view keeps its configuration.
pub(super) const SETTINGS: &str = "configuration";
/// The parts from top to bottom.
const PARTS: [&str; 6] = ["spinner", "picture", "text", "second", "button", "secondButton"];
/// What stays, in the order it is tried as the room gets less.
const CHOICES: [&[&str]; 6] = [
    &PARTS,
    WITHOUT_PICTURE,
    &["text", "button", "secondButton"],
    &["text", "second"],
    &["text"],
    &[],
];
const WITHOUT_PICTURE: &[&str] = &["text", "second", "button", "secondButton"];

/// A part with its place, and whether there is room for it.
pub(super) struct Shown {
    pub(super) view: Id,
    pub(super) place: Rect,
    pub(super) fits: bool,
}

/// A part with its size, and how far its room lies inside of it: a button without a ground counts by its content.
struct Measured {
    name: &'static str,
    view: Id,
    size: Size,
    inside: Insets,
}

/// The places of all parts, and the size of what is shown with the room around it.
pub(super) struct Places {
    pub(super) parts: Vec<Shown>,
    pub(super) size: Size,
}

// ----- Sizes -----

fn needed(view: Id, width: f64) -> Size {
    let selector = runtime::sel("sizeThatFits:");
    let Some(function) = runtime::imp_for(view, selector) else {
        return Size::default();
    };
    let fits: extern "C" fn(Id, Sel, Size) -> Size = unsafe { std::mem::transmute(function) };
    let height = f64::MAX;
    let size = fits(view, selector, Size { width, height });
    Size {
        width: size.width.min(width),
        ..size
    }
}

/// The size of the picture, neither side longer than the configuration allows.
fn picture_size(settings: Id, view: Id) -> Size {
    let own: Size = ask(view, "intrinsicContentSize");
    let looks = runtime::send(settings, "imageProperties", &[]);
    let most: Size = ask(looks, "maximumSize");
    let limited = |side: f64, most: f64| if most > 0.0 { side.min(most) } else { side };
    Size {
        width: limited(own.width, most.width),
        height: limited(own.height, most.height),
    }
}

/// The room at the sides of a button's content, where nothing is painted behind it.
fn unpainted(view: Id, name: &str) -> Insets {
    if !["button", "secondButton"].contains(&name) {
        return Insets::default();
    }
    let looks = runtime::send(view, "configuration", &[]);
    if looks == 0 || button_ground(looks) {
        return Insets::default();
    }
    ask(looks, "contentInsets")
}

fn measured(this: Id, width: f64) -> Vec<Measured> {
    let settings = get_id(this, SETTINGS);
    let measure = |name: &'static str| {
        let view = get_id(this, name);
        (view != 0).then(|| Measured {
            name,
            view,
            size: match name {
                "picture" => picture_size(settings, view),
                _ => needed(view, width),
            },
            inside: unpainted(view, name),
        })
    };
    PARTS.into_iter().filter_map(measure).collect()
}

// ----- The room around -----

/// The configuration's own margins, or those of the view around where they are larger and shall be kept.
fn around(this: Id) -> Insets {
    /// `UIAxisHorizontal` and `UIAxisVertical`
    const ACROSS: u64 = 1;
    const DOWN: u64 = 2;
    let settings = get_id(this, SETTINGS);
    let mut room = margins(settings, 0);
    let host = runtime::send(this, "superview", &[]);
    if host == 0 {
        return room;
    }
    let axes = property_get(settings, "axesPreservingSuperviewLayoutMargins").unwrap_or(ACROSS);
    let outer: Insets = ask(host, "layoutMargins");
    if axes & ACROSS != 0 {
        room.left = room.left.max(outer.left);
        room.right = room.right.max(outer.right);
    }
    if axes & DOWN != 0 {
        room.top = room.top.max(outer.top);
        room.bottom = room.bottom.max(outer.bottom);
    }
    room
}

// ----- Arranging -----

fn gap(settings: Id, last: &str, name: &str) -> f64 {
    let key = match (last, name) {
        ("", _) => return 0.0,
        ("spinner" | "picture", _) => "imageToTextPadding",
        (_, "second") => "textToSecondaryTextPadding",
        ("button", _) => "buttonToSecondaryButtonPadding",
        ("second", "secondButton") => "buttonToSecondaryButtonPadding",
        _ => "textToButtonPadding",
    };
    ask(settings, key)
}

/// The parts one below the other from 0 down, the ones without room where they would come, and the height of the rest.
fn stacked(settings: Id, parts: &[Measured], stay: &[&str]) -> (Vec<f64>, f64) {
    let (mut bottom, mut last, mut tops) = (0.0, "", Vec::new());
    for part in parts {
        let top = bottom + gap(settings, last, part.name) - part.inside.top;
        tops.push(top);
        if stay.contains(&part.name) {
            bottom = top + part.size.height - part.inside.bottom;
            last = part.name;
        }
    }
    (tops, bottom)
}

/// The parts of `this` in a view of `whole`; a height of 0 or less means as high as it likes.
pub(super) fn arrange(this: Id, whole: Size, scrolls: bool) -> Places {
    let settings = get_id(this, SETTINGS);
    let room = around(this);
    let width = (whole.width - room.left - room.right).max(0.0);
    let parts = measured(this, width);
    let free = whole.height - room.top - room.bottom;
    let mut stay: &[&str] = CHOICES[0];
    if whole.height > 0.0 {
        let fits = |names: &&&[&str]| stacked(settings, &parts, names).1 <= free;
        stay = match CHOICES.iter().find(fits) {
            Some(names) if !scrolls || names.len() == PARTS.len() => names,
            _ if scrolls => WITHOUT_PICTURE,
            _ => &[],
        };
    }
    let (tops, height) = stacked(settings, &parts, stay);
    let scale = screen_points().2.max(1.0);
    let sharp = |value: f64| (value * scale).round() / scale;
    let above = room.top + ((free - height) / 2.0).max(0.0);
    // `UIContentUnavailableAlignmentCenter`
    let is_centered = property_get(settings, "alignment").unwrap_or(0) == 0;
    let widest = parts
        .iter()
        .filter(|part| stay.contains(&part.name))
        .map(|part| part.size.width - part.inside.left - part.inside.right)
        .fold(0.0, f64::max);
    let place = |(part, top): (&Measured, f64)| {
        let content = part.size.width - part.inside.left - part.inside.right;
        let shift = if is_centered { (width - content) / 2.0 } else { 0.0 };
        let left = room.left + shift - part.inside.left;
        Shown {
            view: part.view,
            place: Rect::new(sharp(left), sharp(above + top), part.size.width, part.size.height),
            fits: stay.contains(&part.name),
        }
    };
    Places {
        parts: parts.iter().zip(tops).map(place).collect(),
        size: Size {
            width: widest + room.left + room.right,
            height: height + room.top + room.bottom,
        },
    }
}
