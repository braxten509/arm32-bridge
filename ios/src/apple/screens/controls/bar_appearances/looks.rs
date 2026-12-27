//! Which appearance a bar shows right now, and what it says about the bar's parts.
//!
//! Used by `controls::{bar_layout, bar_items, tab_bar}`. Uses `super` (the classes), `controls::helpers`,
//! `core_data::collections`, `screens::{traits, views}` and `apple_objects::runtime`.
//!
//! The item on top has its say before the bar; a scroll edge appearance holds while nothing is under the
//! bar. With no appearance set, the callers keep the bar's older settings.
//!
//! Main parts, in order: `of` and `object`, the background and edge, buttons, titles, and tab items.

use super::{attributes_of, BACK, BUTTON, DISABLED, DONE, INLINE, NORMAL, PROMINENT, SELECTED, STACKED};
use crate::apple::core_data::collections;
use crate::apple::screens::controls::bar_items::large_titles;
use crate::apple::screens::controls::helpers::{class_is, colored, get_flag, get_id};
use crate::apple::screens::traits::is_dark_for;
use crate::apple::screens::views::{built_for_ios6, screen_points};
use crate::apple_objects::runtime::{self, Id};

const CLEAR: [f64; 4] = [0.0, 0.0, 0.0, 0.0];
const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
/// A phone on its side is lower than this many points.
const COMPACT_HEIGHT: f64 = 500.0;

/// The words of a navigation bar.
#[derive(Clone, Copy)]
pub(in crate::apple::screens::controls) enum Part {
    Title,
    Subtitle,
    LargeTitle,
    LargeSubtitle,
}

/// The kinds of a bar's buttons.
#[derive(Clone, Copy, PartialEq)]
pub(in crate::apple::screens::controls) enum Button {
    Plain,
    Done,
    Back,
}

fn top_item(bar: Id) -> Id {
    match class_is(bar, "UINavigationBar") {
        true => collections::array_items(get_id(bar, "items"))
            .last()
            .copied()
            .unwrap_or(0),
        false => 0,
    }
}

fn is_compact() -> bool {
    let (width, height, _) = screen_points();
    width > height && height < COMPACT_HEIGHT
}

/// The appearance the bar shows now, or 0 for a bar that was given none.
pub(in crate::apple::screens::controls) fn of(bar: Id) -> Id {
    let item = top_item(bar);
    // `barScrolled` is kept by whoever watches the content: something is under the bar.
    let at_edge = !get_flag(bar, "barScrolled", false);
    let compact = is_compact();
    let order = [
        (at_edge && compact, "compactScrollEdgeAppearance"),
        (at_edge, "scrollEdgeAppearance"),
        (compact, "compactAppearance"),
        (true, "standardAppearance"),
    ];
    for (holds, key) in order {
        if !holds {
            continue;
        }
        for owner in [item, bar] {
            let look = if owner == 0 { 0 } else { get_id(owner, key) };
            if look != 0 {
                return look;
            }
        }
    }
    0
}

/// The object an appearance keeps under `key`, or 0.
pub(in crate::apple::screens::controls) fn object(look: Id, key: &'static str) -> Id {
    match look {
        0 => 0,
        look => get_id(look, key),
    }
}

/// Whether a large title at the scroll edge stands on the content's own background.
///
/// So it is for a bar given no scroll edge appearance and no color of its own.
fn stands_clear(bar: Id) -> bool {
    if built_for_ios6() || get_flag(bar, "barScrolled", false) || !large_titles::shows_large(bar) {
        return false;
    }
    let item = top_item(bar);
    let has_edge = [item, bar]
        .iter()
        .any(|&owner| owner != 0 && get_id(owner, "scrollEdgeAppearance") != 0);
    !has_edge && get_id(bar, "barTintColor") == 0 && get_id(bar, "barPicture") == 0
}

/// The fill the appearance asks for, or `None` for the bar's usual one.
pub(in crate::apple::screens::controls) fn background_color(bar: Id) -> Option<Id> {
    if stands_clear(bar) {
        return Some(colored(CLEAR));
    }
    let look = of(bar);
    if look == 0 {
        return None;
    }
    match (get_id(look, "backgroundColor"), get_id(look, "backgroundEffect")) {
        (0, 0) => Some(colored(CLEAR)),
        (0, _) => None,
        (color, _) => Some(color),
    }
}

/// The color of the line along the bar's edge (0 for none), or `None` for the usual one.
pub(in crate::apple::screens::controls) fn edge_color(bar: Id) -> Option<Id> {
    if stands_clear(bar) {
        return Some(0);
    }
    let look = of(bar);
    (look != 0).then(|| get_id(look, "shadowColor"))
}

/// The settings of an appearance's buttons of this kind in their usual state, or 0.
pub(in crate::apple::screens::controls) fn button_state(bar: Id, kind: Button) -> Id {
    let look = of(bar);
    let keys: &[&'static str] = match kind {
        Button::Plain => &[BUTTON],
        Button::Done => &[PROMINENT, DONE, BUTTON],
        Button::Back => &[BACK, BUTTON],
    };
    keys.iter()
        .map(|&key| object(object(look, key), NORMAL))
        .find(|&state| state != 0)
        .unwrap_or(0)
}

/// The font and color in a dictionary of text attributes, 0 for those it doesn't have.
fn font_and_color(attributes: Id) -> (Id, Id) {
    if attributes == 0 {
        return (0, 0);
    }
    let found = |key: &str| collections::dictionary_named(attributes, key);
    (found("NSFont"), found("NSColor"))
}

/// The font and color the appearance gives a bar's buttons, 0 for those it leaves alone.
pub(in crate::apple::screens::controls) fn button_look(bar: Id, kind: Button) -> (Id, Id) {
    match button_state(bar, kind) {
        0 => (0, 0),
        state => font_and_color(attributes_of(state, "titleTextAttributes")),
    }
}

/// A title's font and color, and whether the app chose that color.
pub(in crate::apple::screens::controls) fn title_look(bar: Id, part: Part, usual_font: Id) -> (Id, (Id, bool)) {
    let (key, of_the_bar) = match part {
        Part::Title => ("titleTextAttributes", Some("titleTextAttributes")),
        Part::LargeTitle => ("largeTitleTextAttributes", Some("largeTitleTextAttributes")),
        Part::Subtitle => ("subtitleTextAttributes", None),
        Part::LargeSubtitle => ("largeSubtitleTextAttributes", None),
    };
    let look = of(bar);
    let mut attributes = if look == 0 { 0 } else { attributes_of(look, key) };
    if attributes == 0 {
        attributes = of_the_bar.map_or(0, |key| attributes_of(bar, key));
    }
    let (font, color) = font_and_color(attributes);
    let font = if font == 0 { usual_font } else { font };
    if color != 0 {
        return (font, (color, true));
    }
    let dark_old_bar = built_for_ios6() && (get_id(bar, "barStyle") != 0 || is_dark_for(bar));
    let usual = match dark_old_bar {
        true => colored(WHITE),
        false => runtime::send(runtime::class_named("UIColor"), "labelColor", &[]),
    };
    (font, (usual, false))
}

/// What an appearance says about tab items in one state, or 0.
pub(in crate::apple::screens::controls) fn tab_state(look: Id, inline: bool, selected: bool, enabled: bool) -> Id {
    let layout = object(look, if inline { INLINE } else { STACKED });
    let state = match (enabled, selected) {
        (false, _) => DISABLED,
        (true, true) => SELECTED,
        (true, false) => NORMAL,
    };
    object(layout, state)
}
