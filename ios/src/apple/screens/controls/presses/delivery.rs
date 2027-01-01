//! A key from the phone, on its way: shortcuts first, then `pressesBegan:withEvent:` along the responder chain.
//!
//! Used by `loader::java_text` through `super::hardware_key`. Uses `super::{commands, objects, text_keys, usage}`,
//! `screens::{typing, views}`, `services::extras`, `shared`, `media::media::media_player` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: what the phone tells, `register`, a key going down, repeating and coming up,
//! recognizers, and the default responder methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use super::commands;
use super::modifiers::{ALTERNATE, CAPS_LOCK, COMMAND, CONTROL, NUMERIC_PAD, SHIFT};
use super::objects::{self, BEGAN, CANCELLED, CHANGED, ENDED};
use super::{text_keys, usage};
use crate::apple::core_data::{collections, run_loop};
use crate::apple::media::media::media_player;
use crate::apple::screens::controls::writing;
use crate::apple::screens::typing;
use crate::apple::screens::views::{has_focus, key_target, key_window, pass_touch, retained_first_responder};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Android's meta state bits.
const META_SHIFT: u32 = 0x1;
const META_ALT: u32 = 0x2;
const META_CONTROL: u32 = 0x1000;
const META_COMMAND: u32 = 0x1_0000;
const META_CAPS_LOCK: u32 = 0x10_0000;
/// Android marks an accent that waits for its letter with the highest bit.
const DEAD_KEY: u32 = 0x8000_0000;
/// `UIGestureRecognizerStateEnded` and `UIGestureRecognizerStatePossible`.
const RECOGNIZED: usize = 3;
const POSSIBLE: usize = 0;

/// One key event as Android tells it.
pub struct KeyFromPhone {
    pub code: i32,
    pub down: bool,
    /// The key is held down and says so again.
    pub repeated: bool,
    /// The system took the key back, so it did not really come up.
    pub cancelled: bool,
    pub meta: u32,
    /// What it writes with all modifiers, and with Shift alone.
    pub letter: u32,
    pub plain: u32,
}

/// What a key writes, as `UIKey` says it.
pub(super) struct Typed {
    pub(super) usage: u32,
    pub(super) flags: isize,
    pub(super) characters: String,
    pub(super) ignoring: String,
}

struct Held {
    press: Id,
    /// Who was told the key went down; held until it comes up.
    target: Id,
    /// Whether a shortcut took the key (if so, no responder hears of it).
    was_shortcut: bool,
}

static HELD: Mutex<Option<HashMap<u32, Held>>> = Mutex::new(None);
/// Whether a real keyboard has sent a key since the program started.
static SEEN: AtomicBool = AtomicBool::new(false);

fn take(code: u32) -> Option<Held> {
    let mut held = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    held.as_mut()?.remove(&code)
}

fn keep(code: u32, key: Held) {
    let mut held = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    held.get_or_insert_with(HashMap::new).insert(code, key);
}

pub(super) fn register() {
    methods(
        runtime::class_named("UIResponder"),
        &[
            ("pressesBegan:withEvent:", began as usize),
            ("pressesChanged:withEvent:", changed as usize),
            ("pressesEnded:withEvent:", ended as usize),
            ("pressesCancelled:withEvent:", cancelled as usize),
        ],
    );
}

fn flags_of(meta: u32) -> isize {
    let bits = [
        (META_SHIFT, SHIFT),
        (META_ALT, ALTERNATE),
        (META_CONTROL, CONTROL),
        (META_COMMAND, COMMAND),
        (META_CAPS_LOCK, CAPS_LOCK),
    ];
    bits.iter()
        .filter(|(android, _)| meta & android != 0)
        .fold(0, |flags, (_, ours)| flags | ours)
}

fn letter_text(letter: u32) -> String {
    char::from_u32(letter & !DEAD_KEY)
        .filter(|&letter| !letter.is_control())
        .map_or_else(String::new, String::from)
}

fn typed_by(key: &KeyFromPhone, code: u32) -> Typed {
    let mut flags = flags_of(key.meta);
    if usage::is_keypad(code) {
        flags |= NUMERIC_PAD;
    }
    let (characters, ignoring) = match usage::special_input(code) {
        Some(special) => (special.clone(), special),
        None => {
            let plain = letter_text(key.plain);
            let letter = letter_text(key.letter);
            (if letter.is_empty() { plain.clone() } else { letter }, plain)
        }
    };
    Typed {
        usage: code,
        flags,
        characters,
        ignoring,
    }
}

pub(crate) fn keyboard_seen() -> bool {
    SEEN.load(Ordering::Relaxed)
}

/// Takes one key event of a real keyboard. Call it on the main thread.
pub fn hardware_key(key: KeyFromPhone) {
    if media_player::media_key(key.code, key.down, key.repeated) {
        return;
    }
    if writing::stylus_key(key.code, key.down, key.repeated, key.cancelled) {
        return;
    }
    SEEN.store(true, Ordering::Relaxed);
    let code = usage::of_android(key.code);
    objects::set_held_modifiers(flags_of(key.meta));
    if code == 0 {
        return;
    }
    let typed = typed_by(&key, code);
    if !key.down {
        key_up(code, key.cancelled);
    } else if key.repeated {
        key_again(&typed);
    } else {
        key_down(&typed);
    }
}

/// The first responder, or else what is in front; retained.
fn responder_of_keys() -> Id {
    let window = key_window();
    if window == 0 {
        return 0;
    }
    let first = retained_first_responder(window);
    if first != 0 {
        return first;
    }
    match key_target(window) {
        (target, true) => target,
        (target, false) => counted::retain(target),
    }
}

/// Cancels and releases every key, modifier flag, and stylus squeeze still marked as held.
#[cfg(target_os = "android")]
pub fn cancel_all() {
    objects::set_held_modifiers(0);
    writing::cancel_stylus();
    let codes: Vec<u32> = {
        let held = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        held.as_ref()
            .map(|map| map.keys().copied().collect())
            .unwrap_or_default()
    };
    for code in codes {
        key_up(code, true);
    }
}

fn key_down(typed: &Typed) {
    // A key that never came up, because another program took the keyboard.
    key_up(typed.usage, true);
    let (window, target) = (key_window(), responder_of_keys());
    if target == 0 {
        return;
    }
    let stamp = run_loop::media_time();
    let key = objects::make_key(typed.usage, &typed.characters, &typed.ignoring, typed.flags);
    let press = objects::make_press(typed.usage, key, window, target, stamp);
    counted::release(key);
    let event = objects::make_event(&[press], stamp);
    let writes = typing::accepts_keyboard(target) && text_keys::is_for_text(typed);
    let shortcut = commands::find(target, typed).filter(|found| found.first || !writes);
    if let Some(found) = shortcut {
        keep(
            typed.usage,
            Held {
                press,
                target,
                was_shortcut: true,
            },
        );
        commands::perform(&found, event);
        return;
    }
    keep(
        typed.usage,
        Held {
            press,
            target,
            was_shortcut: false,
        },
    );
    let presses = extras::set_from(&[press]);
    tell_recognizers(target, press, "pressesBegan:withEvent:", presses, event);
    runtime::send(target, "pressesBegan:withEvent:", &[presses, event]);
    counted::release(presses);
}

/// A held key repeats its shortcut, or what it did to the text.
fn key_again(typed: &Typed) {
    let found = {
        let held = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        held.as_ref()
            .and_then(|held| held.get(&typed.usage))
            .map(|key| (key.press, key.target, key.was_shortcut))
    };
    let Some((press, target, was_shortcut)) = found else {
        return;
    };
    let stamp = run_loop::media_time();
    objects::update_press(press, CHANGED, stamp);
    if was_shortcut {
        let live_target = responder_of_keys();
        if live_target != 0 {
            if let Some(resolved) = commands::find(live_target, typed) {
                commands::perform(&resolved, objects::make_event(&[press], stamp));
            }
            counted::release(live_target);
        }
    } else if has_focus(target) && typing::accepts_keyboard(target) {
        text_keys::handle(target, typed);
    }
}

fn key_up(code: u32, was_cancelled: bool) {
    let Some(held) = take(code) else {
        return;
    };
    let stamp = run_loop::media_time();
    let (phase, name) = match was_cancelled {
        true => (CANCELLED, "pressesCancelled:withEvent:"),
        false => (ENDED, "pressesEnded:withEvent:"),
    };
    objects::update_press(held.press, phase, stamp);
    if !held.was_shortcut {
        let event = objects::make_event(&[held.press], stamp);
        let presses = extras::set_from(&[held.press]);
        tell_recognizers(held.target, held.press, name, presses, event);
        runtime::send(held.target, name, &[presses, event]);
        counted::release(presses);
    }
    counted::release(held.press);
    counted::release(held.target);
}

// ----- Recognizers -----

fn wants(recognizer: Id, kind: usize) -> bool {
    let kinds = runtime::send(recognizer, "allowedPressTypes", &[]);
    kinds != 0
        && collections::array_items(kinds)
            .iter()
            .any(|&wanted| runtime::send(wanted, "integerValue", &[]) == kind)
}

/// Tells the recognizers of the views in the chain that ask for this kind of press.
fn tell_recognizers(target: Id, press: Id, name: &str, presses: Id, event: Id) {
    let kind = runtime::send(press, "type", &[]);
    let view_class = runtime::class_named("UIView");
    for responder in commands::chain_from(target) {
        if !runtime::is_kind_of(responder, view_class) {
            continue;
        }
        let recognizers = runtime::send(responder, "gestureRecognizers", &[]);
        if recognizers == 0 {
            continue;
        }
        for recognizer in collections::array_items(recognizers) {
            if !wants(recognizer, kind) || runtime::send(recognizer, "isEnabled", &[]) & 0xFF == 0 {
                continue;
            }
            runtime::send(recognizer, name, &[presses, event]);
            let tap = runtime::class_named("UITapGestureRecognizer");
            if name == "pressesEnded:withEvent:" && runtime::is_kind_of(recognizer, tap) {
                runtime::send(recognizer, "setState:", &[RECOGNIZED]);
                runtime::send(recognizer, "setState:", &[POSSIBLE]);
            }
        }
    }
}

// ----- What a responder does that does not take keys itself -----

/// The first responder of a text takes the key; anything else passes it on.
extern "C" fn began(this: Id, _: Sel, presses: Id, event: Id) {
    if has_focus(this) && typing::accepts_keyboard(this) && edits(this, presses) {
        return;
    }
    pass_touch(this, "pressesBegan:withEvent:", presses, event);
}

fn edits(view: Id, presses: Id) -> bool {
    let mut used = false;
    for press in collections::array_items(runtime::send(presses, "allObjects", &[])) {
        if runtime::send(press, "phase", &[]) as isize != BEGAN {
            continue;
        }
        let key = runtime::send(press, "key", &[]);
        if key == 0 {
            continue;
        }
        let text = |name: &str| crate::apple::core_data::string::get(runtime::send(key, name, &[]));
        let typed = Typed {
            usage: runtime::send(key, "keyCode", &[]) as u32,
            flags: runtime::send(key, "modifierFlags", &[]) as isize,
            characters: text("characters"),
            ignoring: text("charactersIgnoringModifiers"),
        };
        used |= text_keys::handle(view, &typed);
    }
    used
}

extern "C" fn changed(this: Id, _: Sel, presses: Id, event: Id) {
    pass_touch(this, "pressesChanged:withEvent:", presses, event);
}

extern "C" fn ended(this: Id, _: Sel, presses: Id, event: Id) {
    pass_touch(this, "pressesEnded:withEvent:", presses, event);
}

extern "C" fn cancelled(this: Id, _: Sel, presses: Id, event: Id) {
    pass_touch(this, "pressesCancelled:withEvent:", presses, event);
}
