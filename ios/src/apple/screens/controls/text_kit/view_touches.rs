//! Touches in a text view: a tap puts the caret there, two take a word, three a paragraph; links go to the delegate.
//!
//! Used by `super::view`. Uses `super::{view_found, view_places, view_showing}`, `core_data` and `screens::typing`.
//!
//! Main parts, in order: `register`, taps, links and pictures, and words.

use std::ops::Range as Units;

use super::items;
use super::view::parts;
use super::view_found::link_at;
use super::view_places::Shown;
use super::view_showing::show_range;
use crate::apple::core_data::run_loop;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::controls::helpers::get_flag;
use crate::apple::screens::controls::menus;
use crate::apple::screens::typing;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UITextItemInteractionInvokeDefaultAction`
const INTERACTION: usize = 0;
/// A finger that rests this long asks for the commands.
const REST_SECONDS: f64 = 0.5;
const DOWN_AT: &str = "touchDownAt";
const WAS_OFFERED: &str = "commandsWereOffered";
/// `UITextItemTagAttributeName`
const TAG_ATTRIBUTE: &str = "UITextItemTagAttribute";

pub(super) fn register(class: Class) {
    methods(
        class,
        &[
            ("touchesBegan:withEvent:", touches_began as usize),
            ("touchesMoved:withEvent:", nothing as usize),
            ("touchesCancelled:withEvent:", nothing as usize),
            ("touchesEnded:withEvent:", touches_ended as usize),
        ],
    );
}

/// A touch that is not over yet does nothing to the text, nor to the views behind it.
extern "C" fn nothing(_: Id, _: Sel, _touches: Id, _event: Id) {}

// ----- Taps -----

fn place_of(touch: Id, view: Id) -> Option<Point> {
    let selector = runtime::sel("locationInView:");
    let imp = runtime::imp_for(touch, selector)?;
    let method: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(imp) };
    Some(method(touch, selector, view))
}

/// Notes when the finger came and whether the bar of commands was there; that touch hides it.
extern "C" fn touches_began(this: Id, _: Sel, _touches: Id, _event: Id) {
    property_set(this, DOWN_AT, run_loop::media_time().to_bits());
    property_set(this, WAS_OFFERED, menus::is_offered().into());
}

extern "C" fn touches_ended(this: Id, _: Sel, touches: Id, _event: Id) {
    let touch = runtime::send(touches, "anyObject", &[]);
    let Some(point) = place_of(touch, this).filter(|_| touch != 0) else {
        return;
    };
    let shown = Shown::of(this);
    let down = property_get(this, DOWN_AT).map_or(f64::INFINITY, f64::from_bits);
    let rested = run_loop::media_time() - down >= REST_SECONDS;
    let was_edited = typing::is_edited(this);
    let selectable = get_flag(this, "selectable", true);
    let editable = get_flag(this, "editable", true);
    if selectable && !typing::is_edited(this) {
        if rested && !editable && item_at(this, &shown, point).is_some_and(|found| items::held(this, &shown, &found)) {
            return;
        }
        if open_item(this, &shown, point) {
            return;
        }
    }
    if editable && !typing::is_edited(this) && runtime::send(this, "becomeFirstResponder", &[]) & 0xFF == 0 {
        return;
    }
    if !(editable || selectable) {
        return;
    }
    let offset = shown.offset_near(point);
    let units = &shown.settled.rich.units;
    let before = typing::selection(this, units);
    let chosen = match runtime::send(touch, "tapCount", &[]) {
        _ if rested && !editable => word_around(units, shown.letter_at(point).unwrap_or(offset)),
        2 => word_around(units, shown.letter_at(point).unwrap_or(offset)),
        3 => paragraph_around(units, offset),
        _ => offset..offset,
    };
    if editable || !chosen.is_empty() {
        let is_again = was_edited && chosen == before && property_get(this, WAS_OFFERED) != Some(1);
        typing::store_selection(this, chosen.clone());
        show_range(this, chosen.clone());
        if rested || is_again || !chosen.is_empty() {
            menus::offer(this);
        }
    }
}

// ----- Links and pictures -----

/// What an attribute says of the letter at `unit`, and how far it goes.
fn attribute(store: Id, name: &str, unit: usize) -> Option<(Id, Range)> {
    let mut range = Range { location: 0, length: 0 };
    let key = counted::autorelease(string::make(name));
    let whole = runtime::send(store, "length", &[]);
    let place = &mut range as *mut Range as usize;
    let value = runtime::send(
        store,
        "attribute:atIndex:longestEffectiveRange:inRange:",
        &[key, unit, place, 0, whole],
    );
    (value != 0).then_some((value, range))
}

/// Asks a delegate about an item under both names the question has had; None if it has neither.
fn asked(view: Id, names: [&str; 2], item: Id, range: Range) -> Option<bool> {
    let delegate = runtime::send(view, "delegate", &[]);
    if delegate == 0 {
        return None;
    }
    let told = [view, item, range.location, range.length, INTERACTION];
    let [newer, older] = names;
    if runtime::responds(delegate, newer) {
        return Some(runtime::send(delegate, newer, &told) & 0xFF != 0);
    }
    let answer = || runtime::send(delegate, older, &told[..4]) & 0xFF != 0;
    runtime::responds(delegate, older).then(answer)
}

/// Opens `opens`, unless the delegate says no to `link`.
fn follow(view: Id, link: Id, opens: Id, range: Range) {
    let names = [
        "textView:shouldInteractWithURL:inRange:interaction:",
        "textView:shouldInteractWithURL:inRange:",
    ];
    if link != 0 && opens != 0 && asked(view, names, link, range).unwrap_or(true) {
        let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
        runtime::send(application, "openURL:options:completionHandler:", &[opens, 0, 0]);
    }
}

/// The link, picture or tagged stretch at a point, as a `UITextItem` would name it.
fn item_at(view: Id, shown: &Shown, point: Point) -> Option<items::Found> {
    let unit = shown.letter_at(point)?;
    let store = parts(view).store;
    let found = |kind, value, range: Range| items::Found {
        kind,
        value,
        units: range.location..range.location + range.length,
    };
    if let Some((link, range)) = attribute(store, "NSLink", unit) {
        let link = match runtime::is_kind_of(link, runtime::class_named("NSURL")) {
            true => link,
            false => runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[link]),
        };
        return Some(found(items::LINK, link, range));
    }
    if let Some(link) = link_at(view, unit) {
        return Some(found(items::LINK, link.told, link.range));
    }
    if let Some((picture, range)) = attribute(store, "NSAttachment", unit) {
        return Some(found(items::ATTACHMENT, picture, range));
    }
    attribute(store, TAG_ATTRIBUTE, unit).map(|(tag, range)| found(items::TAG, tag, range))
}

/// Follows the link or picture at a point, if there is one the program does not take care of itself.
fn open_item(view: Id, shown: &Shown, point: Point) -> bool {
    let Some(found) = item_at(view, shown, point) else {
        return false;
    };
    if items::tapped(view, &found) {
        return true;
    }
    let range = Range {
        location: found.units.start,
        length: found.units.len(),
    };
    match found.kind {
        items::LINK => {
            // A detected number or date opens something else than what the delegate hears of.
            match link_at(view, found.units.start).filter(|link| link.told == found.value) {
                Some(link) => follow(view, link.told, link.opens, range),
                None => follow(view, found.value, found.value, range),
            }
            true
        }
        items::ATTACHMENT => {
            let names = [
                "textView:shouldInteractWithTextAttachment:inRange:interaction:",
                "textView:shouldInteractWithTextAttachment:inRange:",
            ];
            asked(view, names, found.value, range).is_some()
        }
        _ => false,
    }
}

// ----- Words -----

fn is_word_unit(unit: u16) -> bool {
    match char::from_u32(u32::from(unit)) {
        Some(letter) => letter.is_alphanumeric() || letter == '\'' || letter == '_',
        // Half of a letter beyond the first plane.
        None => true,
    }
}

/// The word at a place, or the one letter there if it is in none.
pub(crate) fn word_around(units: &[u16], at: usize) -> Units<usize> {
    let at = at.min(units.len().saturating_sub(1));
    if units.get(at).is_none_or(|&unit| !is_word_unit(unit)) {
        return at..(at + 1).min(units.len());
    }
    let before = units[..at].iter().rposition(|&unit| !is_word_unit(unit));
    let after = units[at..].iter().position(|&unit| !is_word_unit(unit));
    before.map_or(0, |place| place + 1)..after.map_or(units.len(), |place| at + place)
}

fn paragraph_around(units: &[u16], at: usize) -> Units<usize> {
    let ends = |unit: &u16| matches!(unit, 0x0A | 0x0D | 0x2029);
    let before = units[..at].iter().rposition(ends);
    let after = units[at..].iter().position(ends);
    before.map_or(0, |place| place + 1)..after.map_or(units.len(), |place| at + place)
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::{paragraph_around, word_around};

    #[own_test]
    fn taps_take_whole_words_and_paragraphs() {
        let units: Vec<u16> = "One, two\nthree".encode_utf16().collect();
        assert_eq!(word_around(&units, 1), 0..3);
        assert_eq!(word_around(&units, 7), 5..8);
        assert_eq!(word_around(&units, 14), 9..14);
        assert_eq!(paragraph_around(&units, 2), 0..8);
        assert_eq!(paragraph_around(&units, 14), 9..14);
    }
}
