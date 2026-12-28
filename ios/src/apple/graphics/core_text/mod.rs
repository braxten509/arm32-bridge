//! Apple CoreText framework: fonts, descriptors, paragraph styles, runs, lines, and frames.
//!
//! Used by `crate::apple::register` to expose all 150 public iOS `CT*` functions and all 119
//! `kCT*` string constants for both 64-bit and 32-bit iPhone games.
//!
//! Uses `crate::apple::core_data::{attributed, collections, data, string}`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared::{counted, object,
//! type_ids}`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodules, layout constants, shared `CfRange` and `GraphicsFontState`
//! types, public `register` and `CGFont` interop helpers, and shared counted-object/dictionary
//! utilities.

mod constants;
mod descriptor;
mod extra_symbols;
mod font;
mod font_faces;
mod font_manager;
mod font_metrics;
mod font_names;
mod font_tables;
mod frame;
mod kept_attributes;
mod letter_outlines;
mod line;
mod outline_builders;
mod paragraph;
mod run;
mod setting;

#[cfg(feature = "own_tests")]
mod core_text_tests;

use std::sync::OnceLock;

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::LoadedFace;
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, lock, Class, Id};
use crate::loader::symbols::Registry;

pub(crate) use descriptor::descriptor_attributes;

/// Whether a font has a shape of its own for `character`, as the font picker asks about languages.
pub(crate) fn font_covers(font: crate::apple_objects::runtime::Id, character: char) -> bool {
    font::resolve_font_state(font).is_some_and(|state| font_metrics::glyph_for_character(&state, character) != 0)
}
pub(crate) use font_metrics::postscript_name_to_character;
pub(crate) use font_names::{even_digit_settings, wants_even_digits};
pub(crate) use font_tables::sfnt_tables;
pub(crate) use letter_outlines::{text_outlines, Cut, Setting, Way};

/// The PostScript name and point size of a `CTFontRef` or `UIFont`.
pub(crate) fn font_name_and_point_size(font: crate::apple_objects::runtime::Id) -> (String, f64) {
    let state = font::resolve_font_state(font).unwrap_or_else(font::default_font_state);
    (state.name, state.size)
}

const INSTANCE_SIZE: usize = 16;
const PAYLOAD_OFFSET: usize = 8;

/// CoreFoundation `CFRange` value type (`CFIndex location; CFIndex length`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CfRange {
    pub location: isize,
    pub length: isize,
}

/// Backing state for lightweight counted `CGFont` instances shared between CoreText and CoreGraphics.
#[derive(Clone)]
pub(crate) struct GraphicsFontState {
    pub(crate) name: String,
    pub(crate) loaded: Option<LoadedFace>,
}

static GRAPHICS_FONT_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

/// Registers all CoreText classes, functions, and `kCT*` constants.
pub fn register(registry: &mut Registry) {
    ensure_graphics_font_class();
    constants::register(registry);
    descriptor::register(registry);
    font_manager::register(registry);
    font::register(registry);
    font_faces::register(registry);
    font_tables::register(registry);
    font_metrics::register(registry);
    paragraph::register(registry);
    run::register(registry);
    line::register(registry);
    frame::register(registry);
    extra_symbols::register(registry);
}

/// Returns the `(Class, CFTypeID)` pair for counted `CGFont` objects, initializing it once.
pub(crate) fn ensure_graphics_font_class() -> (Class, usize) {
    *GRAPHICS_FONT_CLASS.get_or_init(|| {
        let class = define_class("CGFont", "NSObject", INSTANCE_SIZE);
        let type_id = type_ids::bind_counted_class(class);
        (class, type_id)
    })
}

/// Creates a new reference-counted `CGFont` wrapping `name` and an optional `LoadedFace`.
pub(crate) fn make_graphics_font(name: String, loaded: Option<LoadedFace>) -> Id {
    let (class, _) = ensure_graphics_font_class();
    make_counted_object(class, GraphicsFontState { name, loaded })
}

/// Returns the backing `GraphicsFontState` for a `CGFont` object, or `None` if invalid.
pub(crate) fn graphics_font_state(object: Id) -> Option<&'static GraphicsFontState> {
    let (class, _) = ensure_graphics_font_class();
    object_state::<GraphicsFontState>(object, class)
}

/// Defines a counted CoreText Objective-C wrapper class and returns `(Class, CFTypeID)`.
pub(super) fn define_counted_class(name: &str) -> (Class, usize) {
    let class = define_class(name, "NSObject", INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    (class, type_id)
}

/// Allocates a tracked instance of `class` holding boxed `state`, freed when refcount hits zero.
pub(super) fn make_counted_object<StateType>(class: Class, state: StateType) -> Id {
    let object = runtime::alloc_instance(class);
    let boxed = Box::into_raw(Box::new(state)) as usize;
    unsafe { *((object + PAYLOAD_OFFSET) as *mut usize) = boxed };
    counted::track(object, drop_counted_state::<StateType>);
    object
}

/// Returns a reference to `StateType` stored on `object` if it is a live instance of `class`.
pub(super) fn object_state<StateType>(object: Id, class: Class) -> Option<&'static StateType> {
    if !is_instance(object, class) {
        return None;
    }
    let pointer = unsafe { *((object + PAYLOAD_OFFSET) as *const *const StateType) };
    if pointer.is_null() {
        return None;
    }
    Some(unsafe { &*pointer })
}

/// Reports whether `object` is a live instance of `class` (or a subclass).
pub(super) fn is_instance(object: Id, class: Class) -> bool {
    if object == 0 || !counted::is_tracked(object) {
        return false;
    }
    let runtime_state = lock();
    runtime_state.is_subclass(runtime_state.class_of(object), class)
}

/// Clamps a CoreText `CFRange` against `total` elements (`length == 0` means to the end when `open_end`).
pub(super) fn clamp_range(range: CfRange, total: usize, open_end: bool) -> (usize, usize) {
    let start = range.location.max(0) as usize;
    if start >= total {
        return (total, total);
    }
    let end = if range.length <= 0 && open_end {
        total
    } else if range.length <= 0 {
        start
    } else {
        start.saturating_add(range.length as usize).min(total)
    };
    (start, end)
}

/// Looks up `key_name` inside an optional `CFDictionaryRef`, returning `0` if absent.
pub(super) fn dictionary_entry(dictionary: Id, key_name: &str) -> Id {
    if dictionary == 0 || !collections::is_dictionary(dictionary) {
        return 0;
    }
    for (key, value) in collections::dictionary_pairs(dictionary) {
        if string::is_string(key) && string::get(key) == key_name {
            return value;
        }
    }
    0
}

/// Reads an optional string value for `key_name` from a `CFDictionaryRef`.
pub(super) fn dictionary_string(dictionary: Id, key_name: &str) -> Option<String> {
    let value = dictionary_entry(dictionary, key_name);
    if value == 0 || !string::is_string(value) {
        return None;
    }
    Some(string::get(value))
}

/// Reads an optional floating-point value for `key_name` from a `CFDictionaryRef`.
pub(super) fn dictionary_f64(dictionary: Id, key_name: &str) -> Option<f64> {
    let value = dictionary_entry(dictionary, key_name);
    if value == 0 {
        return None;
    }
    if collections::is_number(value) {
        return Some(collections::number_as_f64(value));
    }
    if string::is_string(value) {
        return string::get(value).trim().parse::<f64>().ok();
    }
    None
}

/// Reads an optional boolean value for `key_name` from a `CFDictionaryRef`.
pub(super) fn dictionary_bool(dictionary: Id, key_name: &str) -> Option<bool> {
    let value = dictionary_entry(dictionary, key_name);
    if value == 0 {
        return None;
    }
    if collections::is_number(value) {
        return Some(collections::number_as_i64(value) != 0 || collections::number_as_f64(value) != 0.0);
    }
    if runtime::responds(value, "boolValue") {
        return Some((runtime::send(value, "boolValue", &[]) & 0xFF) != 0);
    }
    None
}

/// Extracts a local filesystem path from an `NSURL`/`CFURL`, returning `None` for non-file URLs.
pub(super) fn file_url_path(url: Id) -> Option<String> {
    if url == 0 {
        return None;
    }
    if runtime::responds(url, "isFileURL") && (runtime::send(url, "isFileURL", &[]) & 0xFF) == 0 {
        return None;
    }
    if !runtime::responds(url, "path") {
        return None;
    }
    let path_object = runtime::send(url, "path", &[]);
    if path_object == 0 {
        return None;
    }
    let path = string::get(path_object);
    (!path.is_empty()).then_some(path)
}

/// Retains an object returned under the CoreFoundation Create/Copy rule.
pub(super) fn retained_copy(object: Id) -> Id {
    if object != 0 {
        counted::retain(object);
    }
    object
}

fn drop_counted_state<StateType>(object: Id) {
    let slot = (object + PAYLOAD_OFFSET) as *mut *mut StateType;
    let pointer = unsafe { std::mem::replace(&mut *slot, std::ptr::null_mut()) };
    if !pointer.is_null() {
        unsafe { drop(Box::from_raw(pointer)) };
    }
}
