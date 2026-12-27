//! Plain stored settings of Apple classes: a getter and a setter that only remember a value.
//!
//! Many settings have no effect here (a phone's radio choice, say) but games read them back, so
//! they must be remembered. One table entry per setting replaces a pair of handlers.
//!
//! Used by `crate::apple::{core_data, media, screens, services}`. Uses `super::{object, properties}`
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Setting`, the tables behind it, public `stored_settings` and
//! `copy_settings`, and the handlers, which find their setting by the method name they were called with.

use std::sync::RwLock;

use rustc_hash::FxHashMap;

use super::counted;
use super::object::methods;
use super::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

/// What a setting holds, with its value before anyone sets it.
#[derive(Clone, Copy)]
pub enum Setting {
    Flag(bool),
    Integer(isize),
    Number(f64),
    /// The same as a 32-bit `float`.
    Single(f32),
    /// An object that is kept; `nil` at first.
    Object,
    /// An object that is copied when set; `nil` at first.
    Copied,
    /// An object that is not kept, such as a delegate; `nil` at first.
    Weak,
}

/// Where a setting goes whose name is not known.
const UNKNOWN: &str = "unknownSetting";

/// Method name to the setting's key, which is the first getter's name.
static KEYS: RwLock<Option<FxHashMap<Sel, &'static str>>> = RwLock::new(None);
/// First values other than zero, for the class that registered them.
static DEFAULTS: RwLock<Option<FxHashMap<(Class, &'static str), u64>>> = RwLock::new(None);
/// Which setting each class registered for a getter or setter selector, for method type encodings.
static KINDS: RwLock<Option<FxHashMap<(Class, Sel), Setting>>> = RwLock::new(None);

/// Gives `class` a getter and a setter for each `(getter, setting)`.
///
/// The setter's name follows Apple's rule: `isPaused` and `paused` are both set by `setPaused:`.
pub fn stored_settings(class: Class, list: &[(&'static str, Setting)]) {
    for &(getter, setting) in list {
        let (get, set, first) = match setting {
            Setting::Flag(first) => (word as usize, set_flag as usize, first as u64),
            Setting::Integer(first) => (word as usize, set_integer as usize, first as u64),
            Setting::Number(first) => (number as usize, set_number as usize, first.to_bits()),
            Setting::Single(first) => (single as usize, set_single as usize, f64::from(first).to_bits()),
            Setting::Object => (word as usize, set_object as usize, 0),
            Setting::Copied => (word as usize, set_copied as usize, 0),
            Setting::Weak => (word as usize, set_integer as usize, 0),
        };
        let setter = setter_name(getter);
        let getter_selector = runtime::sel(getter);
        let setter_selector = runtime::sel(&setter);
        methods(class, &[(getter, get), (&setter, set)]);
        {
            let mut kinds = KINDS.write().unwrap();
            let kinds = kinds.get_or_insert_with(FxHashMap::default);
            kinds.insert((class, getter_selector), setting);
            kinds.insert((class, setter_selector), setting);
        }
        let mut keys = KEYS.write().unwrap();
        let keys = keys.get_or_insert_with(FxHashMap::default);
        // `isPaused` and `paused` share a setter, so they share a key.
        let key = *keys.entry(setter_selector).or_insert(getter);
        keys.insert(getter_selector, key);
        if first != 0 {
            let mut defaults = DEFAULTS.write().unwrap();
            defaults
                .get_or_insert_with(FxHashMap::default)
                .insert((class, key), first);
        }
    }
}

/// Objective-C 64-bit type encoding for a getter or setter registered via [`stored_settings`].
pub fn wide_encoding(class: Class, selector: Sel) -> Option<String> {
    let setting = {
        let kinds = KINDS.read().unwrap();
        let kinds = kinds.as_ref()?;
        let state = lock();
        let mut current = class;
        let mut found = None;
        while current != 0 {
            if let Some(&setting) = kinds.get(&(current, selector)) {
                found = Some(setting);
                break;
            }
            current = state.classes.get(&current)?.superclass;
        }
        found?
    };
    let letter = match setting {
        Setting::Flag(_) => "B",
        Setting::Integer(_) => "q",
        Setting::Number(_) => "d",
        Setting::Single(_) => "f",
        Setting::Object | Setting::Copied | Setting::Weak => "@",
    };
    if lock().sel_name(selector).ends_with(':') {
        Some(format!("v@:{letter}"))
    } else {
        Some(format!("{letter}@:"))
    }
}

/// What was set on `object` for the setting that `getter` reads; `None` while it has its first value.
pub fn stored_setting(object: Id, getter: &str) -> Option<u64> {
    property_get(object, key(runtime::sel(getter)))
}

/// Gives `to` the settings of `list` that were set on `from`.
pub fn copy_settings(from: Id, to: Id, list: &[(&'static str, Setting)]) {
    for &(getter, setting) in list {
        let key = key(runtime::sel(getter));
        match (property_get(from, key), setting) {
            (Some(object), Setting::Object | Setting::Copied) => property_set_object(to, key, object as Id),
            (Some(value), _) => property_set(to, key, value),
            (None, _) => {}
        }
    }
}

fn setter_name(getter: &str) -> String {
    let after_is = getter
        .strip_prefix("is")
        .filter(|rest| rest.starts_with(|letter: char| letter.is_ascii_uppercase()));
    let name = after_is.unwrap_or(getter);
    let (first, rest) = name.split_at(1);
    format!("set{}{rest}:", first.to_ascii_uppercase())
}

/// The key of the setting a handler was called for.
fn key(selector: Sel) -> &'static str {
    let known = |selector: Sel| {
        KEYS.read()
            .unwrap()
            .as_ref()
            .and_then(|keys| keys.get(&selector).copied())
    };
    known(selector)
        // A game's own copy of the method name.
        .or_else(|| {
            let name = lock().sel_name(selector);
            known(runtime::sel(&name))
        })
        // A game may have swapped a method with one of its own, whose name is then used here.
        .unwrap_or_else(|| {
            let name = lock().sel_name(selector);
            crate::log!("a remembered setting was reached as {name}; it has no value");
            UNKNOWN
        })
}

fn first_value(this: Id, key: &'static str) -> u64 {
    let state = lock();
    let defaults = DEFAULTS.read().unwrap();
    let Some(defaults) = defaults.as_ref() else { return 0 };
    let mut class = state.class_of(this);
    while class != 0 {
        if let Some(&first) = defaults.get(&(class, key)) {
            return first;
        }
        class = state.classes.get(&class).map_or(0, |record| record.superclass);
    }
    0
}

extern "C" fn word(this: Id, selector: Sel) -> u64 {
    let key = key(selector);
    property_get(this, key).unwrap_or_else(|| first_value(this, key))
}

extern "C" fn number(this: Id, selector: Sel) -> f64 {
    f64::from_bits(word(this, selector))
}

extern "C" fn single(this: Id, selector: Sel) -> f32 {
    f64::from_bits(word(this, selector)) as f32
}

extern "C" fn set_single(this: Id, selector: Sel, value: f32) {
    property_set(this, key(selector), f64::from(value).to_bits());
}

extern "C" fn set_flag(this: Id, selector: Sel, value: u8) {
    property_set(this, key(selector), (value != 0) as u64);
}

extern "C" fn set_integer(this: Id, selector: Sel, value: isize) {
    property_set(this, key(selector), value as u64);
}

extern "C" fn set_number(this: Id, selector: Sel, value: f64) {
    property_set(this, key(selector), value.to_bits());
}

extern "C" fn set_object(this: Id, selector: Sel, value: Id) {
    property_set_object(this, key(selector), value);
}

extern "C" fn set_copied(this: Id, selector: Sel, value: Id) {
    let copy = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    property_set_object(this, key(selector), copy);
    counted::release_extra_copy(copy);
}
