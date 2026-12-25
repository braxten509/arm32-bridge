//! Small newer or rare calls of Foundation and Core Animation classes.
//!
//! Used by `super::register`. Uses `core_data::{collections, string}`, `shared::{object, counted, properties}`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, where a file is to a folder, letters, predicates with their variables filled
//! in, and layers and views.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSURLRelationshipContains`, same and other.
const CONTAINS: isize = 0;
const SAME: isize = 1;
const OTHER: isize = 2;

pub(super) fn register() {
    methods(
        runtime::class_named("NSFileManager"),
        &[(
            "getRelationship:ofDirectoryAtURL:toItemAtURL:error:",
            relationship as usize,
        )],
    );
    class_methods(
        runtime::class_named("NSCharacterSet"),
        &[("characterSetWithContentsOfFile:", letters_in_file as usize)],
    );
    methods(
        runtime::class_named("NSLocale"),
        &[("exemplarCharacterSet", letters as usize)],
    );
    methods(
        runtime::class_named("NSPredicate"),
        &[("predicateWithSubstitutionVariables:", with_variables as usize)],
    );
    let filled = define_class("NSFilledPredicate", "NSPredicate", 16);
    methods(
        filled,
        &[
            ("evaluateWithObject:", evaluate as usize),
            ("evaluateWithObject:substitutionVariables:", evaluate_with as usize),
            ("predicateFormat", format as usize),
        ],
    );
    class_methods(
        runtime::class_named("CALayer"),
        &[("layerWithLayer:", layer_like as usize)],
    );
    methods(
        runtime::class_named("MTKView"),
        &[("preferredDrawableSize", drawable_size as usize)],
    );
}

fn plain_path(url: Id) -> String {
    let path = runtime::send(url, "path", &[]);
    string::get(runtime::send(path, "stringByStandardizingPath", &[]))
}

extern "C" fn relationship(_: Id, _: Sel, answer: *mut isize, folder: Id, item: Id, error: *mut Id) -> bool {
    let (folder, item) = (plain_path(folder), plain_path(item));
    let found = if folder == item {
        SAME
    } else if item.starts_with(&format!("{}/", folder.trim_end_matches('/'))) {
        CONTAINS
    } else {
        OTHER
    };
    if !answer.is_null() {
        unsafe { *answer = found };
    }
    if !error.is_null() {
        unsafe { *error = 0 };
    }
    true
}

extern "C" fn letters_in_file(this: Class, _: Sel, path: Id) -> Id {
    let data = runtime::send(runtime::class_named("NSData"), "dataWithContentsOfFile:", &[path]);
    match data {
        0 => 0,
        data => runtime::send(this, "characterSetWithBitmapRepresentation:", &[data]),
    }
}

/// Every letter: which ones a language uses isn't known here.
extern "C" fn letters(_: Id, _: Sel) -> Id {
    runtime::send(runtime::class_named("NSCharacterSet"), "letterCharacterSet", &[])
}

extern "C" fn with_variables(this: Id, _: Sel, variables: Id) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("NSFilledPredicate"));
    property_set_object(made, "filledPredicate", this);
    property_set_object(made, "filledVariables", variables);
    counted::autorelease(made)
}

fn held(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

extern "C" fn evaluate(this: Id, selector: Sel, object: Id) -> bool {
    evaluate_with(this, selector, object, 0)
}

extern "C" fn evaluate_with(this: Id, _: Sel, object: Id, _variables: Id) -> bool {
    let variables = held(this, "filledVariables");
    let answer = runtime::send(
        held(this, "filledPredicate"),
        "evaluateWithObject:substitutionVariables:",
        &[object, variables],
    );
    answer & 0xFF != 0
}

extern "C" fn format(this: Id, _: Sel) -> Id {
    runtime::send(held(this, "filledPredicate"), "predicateFormat", &[])
}

extern "C" fn layer_like(class: Class, _: Sel, layer: Id) -> Id {
    let made = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithLayer:", &[layer]))
}

/// As many pixels as the view covers on the screen.
extern "C" fn drawable_size(this: Id, _: Sel) -> Size {
    let get_bounds = runtime::imp_for(this, runtime::sel("bounds"));
    let get_scale = runtime::imp_for(this, runtime::sel("contentScaleFactor"));
    let (Some(get_bounds), Some(get_scale)) = (get_bounds, get_scale) else {
        return Size::default();
    };
    let get_bounds: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(get_bounds) };
    let get_scale: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(get_scale) };
    let bounds = get_bounds(this, runtime::sel("bounds"));
    let scale = get_scale(this, runtime::sel("contentScaleFactor"));
    Size {
        width: bounds.size.width * scale,
        height: bounds.size.height * scale,
    }
}
