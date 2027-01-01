//! Reading strings whose class keeps the text its own way.
//!
//! `NSString` may be subclassed by anything that answers `-length` and `-characterAtIndex:`. Swift
//! does so for every longer string it hands to Objective-C, and has its own reference count where
//! our strings have their text. Such objects are only ever asked through their methods.
//!
//! Used by `super` (`get`, `units`, `plain_units`, `set`) and `super::encoding`. Uses
//! `super::creation` (our own answers), `crate::apple_objects::runtime` and `crate::loader::images`.
//!
//! Main parts, in order: `keeps_our_text` with its memory of classes, `units_by_message`,
//! `replace_by_message`, and `changed_by_own_method`.

use std::cell::RefCell;

use super::{creation, make, Range, CLASSES};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::threads::lasting::Lasting;
use crate::loader::images;

const CHARACTER_MASK: usize = 0xFFFF;

/// Classes other than our three, and whether each uses our storage, as each thread found. There are few.
static KNOWN: Lasting<RefCell<Vec<(Class, bool)>>> = Lasting::new();

/// Whether a string's text is in our storage: its class left one of the two basic methods to us.
pub(super) fn keeps_our_text(object: Id) -> bool {
    let class = unsafe { *(object as *const Class) };
    if CLASSES.get().is_none_or(|ours| ours.contains(&class)) {
        return true;
    }
    let known = KNOWN.with(|known| {
        known
            .borrow()
            .iter()
            .find(|(seen, _)| *seen == class)
            .map(|&(_, ours)| ours)
    });
    known.unwrap_or_else(|| {
        let answers = |name: &str| runtime::imp_for(object, runtime::sel(name));
        let ours = answers("length") == Some(creation::length as usize)
            || answers("characterAtIndex:") == Some(creation::character_at as usize);
        KNOWN.with(|known| known.borrow_mut().push((class, ours)));
        ours
    })
}

/// The text of a string that is not in our storage, asked for as Foundation does.
pub(super) fn units_by_message(object: Id) -> Vec<u16> {
    let length = runtime::send(object, "length", &[]);
    let whole = runtime::imp_for(object, runtime::sel("getCharacters:range:"));
    // A class without its own way to give all at once is asked for one character at a time.
    if whole.is_some_and(images::is_game_code) {
        let mut units = vec![0u16; length];
        runtime::send(
            object,
            "getCharacters:range:",
            &[units.as_mut_ptr() as usize, 0, length],
        );
        return units;
    }
    (0..length)
        .map(|index| (runtime::send(object, "characterAtIndex:", &[index]) & CHARACTER_MASK) as u16)
        .collect()
}

/// Gives a mutable string its new text with the one method such a class must have. Says no if
/// the class has left that method to us.
pub(super) fn replace_by_message(object: Id, value: &[u16]) -> bool {
    const REPLACE: &str = "replaceCharactersInRange:withString:";
    let ours = creation::replace_characters as usize;
    if runtime::imp_for(object, runtime::sel(REPLACE)).is_none_or(|implementation| implementation == ours) {
        return false;
    }
    let text = make("");
    super::set(text, value.to_vec());
    let length = runtime::send(object, "length", &[]);
    runtime::send(object, REPLACE, &[0, length, text]);
    counted::release(text);
    true
}

/// Makes changes to a text through its class's own `replaceCharactersInRange:withString:`, when it
/// has one, as the text of an attributed string does to keep its looks in step. The places are in
/// rising order and don't overlap. False when the class has no such method of its own.
pub(crate) fn changed_by_own_method(object: Id, changes: &[(Range, Vec<u16>)]) -> bool {
    let class = unsafe { *(object as *const Class) };
    if CLASSES.get().is_none_or(|ours| ours.contains(&class)) {
        return false;
    }
    let selector = runtime::sel("replaceCharactersInRange:withString:");
    let Some(found) = runtime::imp_for(object, selector) else {
        return false;
    };
    if found == creation::replace_characters as usize {
        return false;
    }
    let replace: extern "C" fn(Id, Sel, Range, Id) = unsafe { std::mem::transmute(found) };
    // From the end, so that the earlier places stay right.
    for (range, units) in changes.iter().rev() {
        let text = super::make_units(units.clone());
        replace(object, selector, *range, text);
        counted::release(text);
    }
    true
}
