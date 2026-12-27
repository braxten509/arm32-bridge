//! Shared `NSCoder` message wrappers, framework-method dispatch, and property helpers for decoders.
//!
//! Used by `super::view_decoders`, `super::control_decoders`, `super::scenes`, `super::segues`,
//! `super::launch`, and `crate::apple::screens::gestures` so every `-initWithCoder:` reads coders
//! purely through Objective-C messages and can target framework methods or subclass overrides.
//!
//! Uses `crate::apple::core_data::string`, `crate::apple::graphics::geometry`,
//! `crate::apple::screens::{controls::Insets, views::property_get}`,
//! `crate::apple::shared::bridge_hooks`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: traversal constants, `NSCoder` typed decoding helpers, framework-only
//! message dispatch (`framework_imp`, `own_send*`, `super_init_with_coder`), and property helpers.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::Insets;
use crate::apple::screens::views::property_get;
use crate::apple::shared::bridge_hooks;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

const MAX_SUPERCLASS_DEPTH: usize = 256;

// ----- reading a coder: NSCoder messages only -----

pub(super) fn contains(coder: Id, key: &str) -> bool {
    coder_call::<bool>(coder, "containsValueForKey:", key).unwrap_or(false)
}

pub(super) fn decode_object(coder: Id, key: &str) -> Id {
    coder_call::<Id>(coder, "decodeObjectForKey:", key).unwrap_or(0)
}

pub(super) fn decode_bool(coder: Id, key: &str) -> bool {
    coder_call::<bool>(coder, "decodeBoolForKey:", key).unwrap_or(false)
}

pub(super) fn decode_integer(coder: Id, key: &str) -> isize {
    coder_call::<isize>(coder, "decodeIntegerForKey:", key).unwrap_or(0)
}

pub(super) fn decode_double(coder: Id, key: &str) -> f64 {
    coder_call::<f64>(coder, "decodeDoubleForKey:", key).unwrap_or(0.0)
}

pub(super) fn decode_point(coder: Id, key: &str) -> Point {
    coder_call::<Point>(coder, "decodeCGPointForKey:", key).unwrap_or_default()
}

pub(super) fn decode_size(coder: Id, key: &str) -> Size {
    coder_call::<Size>(coder, "decodeCGSizeForKey:", key).unwrap_or_default()
}

pub(super) fn decode_rect(coder: Id, key: &str) -> Rect {
    coder_call::<Rect>(coder, "decodeCGRectForKey:", key).unwrap_or_default()
}

pub(super) fn decode_insets(coder: Id, key: &str) -> Insets {
    coder_call::<Insets>(coder, "decodeUIEdgeInsetsForKey:", key).unwrap_or_default()
}

pub(super) fn bundle(coder: Id) -> Id {
    if runtime::responds(coder, "gamebridgeNibBundle") {
        runtime::send(coder, "gamebridgeNibBundle", &[])
    } else {
        0
    }
}

/// Returns the object stored for `key` when `coder` contains a value for it.
pub(in crate::apple::screens) fn object_for(coder: Id, key: &str) -> Option<Id> {
    contains(coder, key).then(|| decode_object(coder, key))
}

pub(super) fn text_for(coder: Id, key: &str) -> Option<String> {
    object_for(coder, key)
        .filter(|&text| text != 0 && string::is_string(text))
        .map(string::get)
}

pub(in crate::apple::screens) fn bool_for(coder: Id, key: &str) -> Option<bool> {
    contains(coder, key).then(|| decode_bool(coder, key))
}

pub(in crate::apple::screens) fn integer_for(coder: Id, key: &str) -> Option<isize> {
    contains(coder, key).then(|| decode_integer(coder, key))
}

pub(in crate::apple::screens) fn float_for(coder: Id, key: &str) -> Option<f64> {
    contains(coder, key).then(|| {
        coder_call::<f32>(coder, "decodeFloatForKey:", key)
            .map(f64::from)
            .unwrap_or_else(|| decode_double(coder, key))
    })
}

pub(in crate::apple::screens) fn double_for(coder: Id, key: &str) -> Option<f64> {
    contains(coder, key).then(|| decode_double(coder, key))
}

// ----- sending to our own (framework) methods -----

/// Looks up our own framework method on `object`, skipping game subclass overrides.
pub(super) fn framework_imp(object: Id, name: &str) -> Option<(usize, Sel)> {
    let class = framework_class(object);
    let selector = runtime::sel(name);
    let implementation = lock().lookup(class, selector)?;
    Some((implementation, selector))
}

pub(in crate::apple::screens) fn own_send(object: Id, name: &str, arguments: &[usize]) {
    let Some((implementation, selector)) = framework_imp(object, name) else {
        return;
    };
    match arguments {
        [] => unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel)>(implementation)(object, selector) },
        [first] => unsafe {
            std::mem::transmute::<usize, extern "C" fn(Id, Sel, usize)>(implementation)(object, selector, *first)
        },
        [first, second] => unsafe {
            std::mem::transmute::<usize, extern "C" fn(Id, Sel, usize, usize)>(implementation)(
                object, selector, *first, *second,
            )
        },
        _ => unreachable!("own_send takes up to two arguments"),
    }
}

pub(in crate::apple::screens) fn own_send_bool(object: Id, name: &str, value: bool) {
    if let Some((implementation, selector)) = framework_imp(object, name) {
        unsafe {
            std::mem::transmute::<usize, extern "C" fn(Id, Sel, u8)>(implementation)(object, selector, u8::from(value))
        }
    }
}

pub(in crate::apple::screens) fn own_send_double(object: Id, name: &str, value: f64) {
    if let Some((implementation, selector)) = framework_imp(object, name) {
        unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel, f64)>(implementation)(object, selector, value) }
    }
}

pub(super) fn own_send_size(object: Id, name: &str, value: Size) {
    if let Some((implementation, selector)) = framework_imp(object, name) {
        unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel, Size)>(implementation)(object, selector, value) }
    }
}

pub(super) fn own_send_insets(object: Id, name: &str, value: Insets) {
    if let Some((implementation, selector)) = framework_imp(object, name) {
        unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel, Insets)>(implementation)(object, selector, value) }
    }
}

pub(super) fn own_send_float(object: Id, name: &str, value: f32) {
    if let Some((implementation, selector)) = framework_imp(object, name) {
        unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel, f32)>(implementation)(object, selector, value) }
    }
}

/// Sends a single-argument message through normal Objective-C dispatch so overrides run.
pub(super) fn send_with<Arg>(object: Id, name: &str, value: Arg) {
    let selector = runtime::sel(name);
    if let Some(implementation) = runtime::imp_for(object, selector) {
        unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel, Arg)>(implementation)(object, selector, value) }
    }
}

/// Sends a decoder setter either via normal dispatch (overrides run) or directly to our framework class.
pub(super) fn decoder_send(object: Id, name: &str, arguments: &[usize], by_message: bool) {
    if by_message {
        if runtime::imp_for(object, runtime::sel(name)).is_some() {
            runtime::send(object, name, arguments);
        }
    } else {
        own_send(object, name, arguments);
    }
}

/// Invokes `[super initWithCoder:coder]` starting from `class`'s superclass.
pub(in crate::apple::screens) fn super_init_with_coder(this: Id, class: &str, coder: Id) -> Id {
    let selector = runtime::sel("initWithCoder:");
    let class = runtime::class_named(class); // before taking the lock: it locks too
    let implementation = {
        let mut runtime_lock = lock();
        let parent = runtime_lock
            .classes
            .get(&class)
            .map(|record| record.superclass)
            .unwrap_or(0);
        runtime_lock.lookup(parent, selector)
    };
    match implementation {
        Some(implementation) => unsafe {
            std::mem::transmute::<usize, extern "C" fn(Id, Sel, Id) -> Id>(implementation)(this, selector, coder)
        },
        None => this,
    }
}

pub(super) fn get_id(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

pub(super) fn get_text(object: Id, key: &'static str) -> String {
    match get_id(object, key) {
        0 => String::new(),
        text => string::get(text),
    }
}

pub(super) fn is_kind_of(object: Id, class_name: &str) -> bool {
    let class = runtime::class_named(class_name);
    object != 0 && class != 0 && {
        let runtime_lock = lock();
        runtime_lock.is_subclass(runtime_lock.class_of(object), class)
    }
}

/// Sends an `NSCoder` message taking one key, returning `None` if `coder` does not respond.
fn coder_call<ResultType>(coder: Id, name: &str, key: &str) -> Option<ResultType> {
    let selector = runtime::sel(name);
    let implementation = runtime::imp_for(coder, selector)?;
    let function: extern "C" fn(Id, Sel, Id) -> ResultType = unsafe { std::mem::transmute(implementation) };
    let key = string::make(key);
    let decoded = function(coder, selector, key);
    crate::apple::shared::counted::release(key);
    Some(decoded)
}

/// Returns whether `class` comes from the loaded 64-bit game or a 32-bit guest mirror.
fn is_game_class(class: Class) -> bool {
    let from_game = lock().classes.get(&class).is_some_and(|record| record.from_game);
    from_game || bridge_hooks::is_mirror_class(class)
}

/// Returns `object`'s nearest framework superclass above any game-defined subclasses.
fn framework_class(object: Id) -> Class {
    let mut class = lock().class_of(object);
    for _ in 0..MAX_SUPERCLASS_DEPTH {
        if class == 0 || !is_game_class(class) {
            break;
        }
        class = lock().classes.get(&class).map(|record| record.superclass).unwrap_or(0);
    }
    class
}
