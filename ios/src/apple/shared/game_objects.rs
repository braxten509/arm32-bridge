//! How many holders each of the game's own objects has, one small number per heap address.
//!
//! Used by `super::counted` (which re-exports it) for every keep and release of a game's object,
//! by `crate::apple_objects::runtime` (new objects) and by the 32-bit bridge (its host forms).
//! Uses `crate::apple_system::heap`, which keeps the numbers beside its map of blocks.
//!
//! A number is found from the address alone and changed in one step, without a lock: games
//! keep and release objects many thousands of times a second.
//!
//! Main parts, in order: the layout of a number, the table of game classes, starting and
//! ending an object's number, reading and changing it, and the marks `super::sweeper` sets.

use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::Once;

use super::counted::{add_class, has_class, is_plausible_object};
use super::sweeper::is_swept_class;
use crate::apple_objects::runtime::Id;
use crate::apple_system::heap;

/// Open-addressing slot count for the classes that belong to a game.
const GAME_CLASS_SLOTS: usize = 65536;
/// The part of a number that counts: 0 for no object, else one more than its holders.
const COUNT_MASK: u16 = 0x3fff;
/// A count this high stays: the object is never freed.
const FOREVER: u16 = COUNT_MASK;
const NO_HOLDERS: u16 = 1;
const ONE_HOLDER: u16 = 2;
/// The object already waits for its `-dealloc`.
const NOTED: u16 = 0x8000;
/// Our code stored the object's address without keeping the object.
const NAMED: u16 = 0x4000;
/// What is left of an ended object lies here (`crate::apple_objects::endings`).
const REMAINDER: u16 = NOTED | NAMED;

/// Open-addressing table of the game's classes, filled once per class.
static GAME_CLASSES: [AtomicUsize; GAME_CLASS_SLOTS] = [const { AtomicUsize::new(0) }; GAME_CLASS_SLOTS];
/// Whether every new object of a game class is counted from its first moment (a 64-bit game).
static FROM_BIRTH: AtomicBool = AtomicBool::new(false);

/// What letting go of an object came to.
pub(super) enum Release {
    /// Not one of the game's counted objects.
    NotCounted,
    /// It has this many holders left.
    Left(usize),
    /// Nobody holds it any more, and it must now wait for its `-dealloc`.
    Ended,
}

/// Registers one of the game's classes, so that its objects are counted.
pub fn count_game_class(class: usize) {
    if add_class(&GAME_CLASSES, class) {
        return;
    }
    static FULL: Once = Once::new();
    FULL.call_once(|| crate::log!("counted: more than {GAME_CLASS_SLOTS} game classes; the rest are not counted"));
}

/// Counts the objects of a class made at run time if it is the game's own or lies below one that is.
pub fn note_class(class: usize, parent: usize, from_game: bool, meta: bool) {
    if !meta && (from_game || is_game_class(parent)) {
        count_game_class(class);
    }
}

/// Whether `class` is one of the game's counted classes.
pub fn is_game_class(class: usize) -> bool {
    class != 0 && has_class(&GAME_CLASSES, class)
}

/// From now on `begin_object` counts every new object of a game class.
pub fn count_from_birth() {
    FROM_BIRTH.store(true, Ordering::Release);
}

/// Whether this is a 64-bit game whose objects are counted.
#[inline]
pub fn counts_from_birth() -> bool {
    FROM_BIRTH.load(Ordering::Relaxed)
}

/// A new object lies at this address: it starts with one holder if it is to be counted, and
/// nothing is left of what was noted about an earlier object.
pub fn begin_object(object: Id, class: usize) {
    super::counted::forget_ending(object);
    if counts_from_birth() && (is_game_class(class) || is_swept_class(class)) {
        watch_game_object(object);
    } else {
        end_object(object);
    }
}

/// Starts an object's number with the one reference its `+alloc` gives.
pub fn watch_game_object(object: Id) {
    if let Some(number) = heap::object_number(object, true) {
        number.store(ONE_HOLDER, Ordering::Release);
    }
}

/// Nothing is counted at this address any more.
pub fn end_object(object: Id) {
    if let Some(number) = heap::object_number(object, false) {
        if number.load(Ordering::Relaxed) != 0 {
            number.store(0, Ordering::Release);
        }
    }
}

/// What is left of an ended object lies at this address from now on.
pub fn note_remainder(object: Id) {
    if let Some(number) = heap::object_number(object, false) {
        number.store(REMAINDER, Ordering::Release);
    }
}

/// Whether an ended object's remainder lies at this address. Any number may be asked about.
#[inline]
pub fn is_remainder(address: usize) -> bool {
    counts_from_birth()
        && heap::object_number(address, false).is_some_and(|number| number.load(Ordering::Acquire) == REMAINDER)
}

/// The object, or nil once it has ended: what Apple's weak properties read.
pub fn unless_ended(object: Id) -> Id {
    if is_remainder(object) {
        0
    } else {
        object
    }
}

/// Notes that our code stored the object's address without keeping it (a delegate): the
/// address must never become another object's.
pub fn note_named(object: Id) {
    if let Some(number) = number_of(object) {
        number.fetch_or(NAMED, Ordering::Relaxed);
    }
}

/// Whether `note_named` was told of the object.
pub fn is_named(object: Id) -> bool {
    number_of(object).is_some_and(|number| number.load(Ordering::Relaxed) & NAMED != 0)
}

/// Returns the current reference count of one of the game's counted objects.
pub fn game_count(object: Id) -> Option<usize> {
    let count = number_of(object)?.load(Ordering::Acquire) & COUNT_MASK;
    Some(count as usize - 1)
}

/// Adds a holder and gives the new count; None for an object that is not counted.
pub(super) fn add_holder(object: Id) -> Option<usize> {
    let number = number_of(object)?;
    let before = number
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |value| match value & COUNT_MASK {
            0 | FOREVER => None,
            _ => Some(value + 1),
        })
        .unwrap_or_else(|unchanged| unchanged);
    Some((before & COUNT_MASK) as usize)
}

/// Adds a holder only if the object still has one. None for an object that is not counted.
pub(super) fn add_holder_if_held(object: Id) -> Option<bool> {
    let number = number_of(object)?;
    let changed = number.fetch_update(Ordering::AcqRel, Ordering::Acquire, |value| match value & COUNT_MASK {
        0 | NO_HOLDERS => None,
        FOREVER => Some(value),
        _ => Some(value + 1),
    });
    Some(changed.is_ok())
}

/// Takes a holder away.
pub(super) fn take_holder(object: Id) -> Release {
    let Some(number) = number_of(object) else {
        return Release::NotCounted;
    };
    let changed = number.fetch_update(Ordering::AcqRel, Ordering::Acquire, |value| match value & COUNT_MASK {
        0 | NO_HOLDERS | FOREVER => None,
        ONE_HOLDER => Some((value - 1) | NOTED),
        _ => Some(value - 1),
    });
    match changed {
        Ok(before) if before & COUNT_MASK != ONE_HOLDER => Release::Left((before & COUNT_MASK) as usize - 2),
        Ok(before) if before & NOTED == 0 => Release::Ended,
        // It waits already, or was over before.
        Ok(_) => Release::Left(0),
        Err(_) => Release::NotCounted,
    }
}

/// Whether an object that waited for its `-dealloc` still has no holder. One kept again
/// meanwhile stops waiting.
pub(super) fn still_ended(object: Id) -> bool {
    number_of(object).is_some_and(stops_waiting_if_held)
}

/// Clears the mark of a waiting object that is held again. Says whether it still waits.
fn stops_waiting_if_held(number: &AtomicU16) -> bool {
    let changed = number.fetch_update(Ordering::AcqRel, Ordering::Acquire, |value| {
        (value & COUNT_MASK > NO_HOLDERS).then_some(value & !NOTED)
    });
    changed.is_err_and(|value| value & COUNT_MASK == NO_HOLDERS)
}

/// The number of one of the game's counted objects, read by address and checked by its class.
#[inline]
fn number_of(object: Id) -> Option<&'static AtomicU16> {
    if !is_plausible_object(object) {
        return None;
    }
    let number = heap::object_number(object, false)?;
    if number.load(Ordering::Relaxed) & COUNT_MASK == 0 {
        return None;
    }
    let class = unsafe { *(object as *const usize) };
    (is_game_class(class) || is_swept_class(class)).then_some(number)
}

/// Whether this is a counted object of Apple's that `super::sweeper` frees.
pub(super) fn is_swept(object: Id) -> bool {
    // SAFETY: `number_of` gives a number only for real objects, which start with their class.
    number_of(object).is_some() && is_swept_class(unsafe { *(object as *const usize) })
}

// ----- Objects without holders that `super::sweeper` looks for -----

/// What is left of an object that ended elsewhere: its block may be used again once nothing names it.
pub(super) fn note_unheld(object: Id) {
    if let Some(number) = heap::object_number(object, true) {
        number.store(NO_HOLDERS | NOTED, Ordering::Release);
    }
}

/// Whether nobody holds the object, as when it was offered to the sweeper.
pub(super) fn is_unheld(object: Id) -> bool {
    heap::object_number(object, false).is_some_and(stops_waiting_if_held)
}

/// The search for this object begins: nothing named it yet.
pub(super) fn begin_search(object: Id) {
    if let Some(number) = heap::object_number(object, false) {
        number.fetch_and(!NAMED, Ordering::AcqRel);
    }
}

/// This word stands somewhere in memory. If it is an object that is searched for, it is still known.
pub(super) fn note_found(word: usize) {
    if let Some(number) = heap::object_number(word, false) {
        if number.load(Ordering::Relaxed) == NO_HOLDERS | NOTED {
            number.fetch_or(NAMED, Ordering::AcqRel);
        }
    }
}

/// Whether the search found it.
pub(super) fn was_found(object: Id) -> bool {
    heap::object_number(object, false).is_none_or(|number| number.load(Ordering::Acquire) & NAMED != 0)
}
