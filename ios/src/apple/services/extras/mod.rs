//! Core Foundation and Foundation value types: sets, UUIDs, dates, errors, URLs, and NSNull.
//!
//! Used by `crate::apple::register`, `crate::apple::shared::object`, `crate::fw` frameworks,
//! `crate::apple::audio`, `crate::apple::media`, and sibling `services` modules.
//!
//! Uses `crate::apple::shared::object`, `crate::apple_objects::runtime`,
//! `crate::fw::{collections, string}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations and public re-exports, `NSNull` singleton,
//! `register`, and Objective-C class/selector name C functions.

mod cocoa_error_texts;
mod counted_sets;
pub mod dates;
mod error_providers;
mod error_texts;
pub mod errors;
pub mod sets;
mod url_components;
mod url_extras;
mod url_file_links;
mod url_grammar;
mod url_host_names;
mod url_text;
mod urls;
pub mod uuids;

#[cfg(feature = "own_tests")]
mod extras_tests;

use std::sync::OnceLock;

use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const PROTOCOL_NAME_OFFSET: usize = 8;

pub use dates::{date, date_from_unix_seconds, date_value, now_since_2001};
pub use errors::{error, error_autoreleased, error_in, error_with_debug_description};
pub use sets::{counted_set_from, set_autoreleased, set_from};
pub use uuids::{random_uuid_bytes, uuid_from_string, uuid_text, UuidBytes};

static NULL: OnceLock<Id> = OnceLock::new();

/// Registers Foundation set, UUID, null, date, error, URL, and class/selector lookup symbols.
pub fn register(registry: &mut Registry) {
    sets::register();
    uuids::register(registry);

    let null = define_class("NSNull", "NSObject", 8);
    // There is only ever one: making another gives the same object.
    class_methods(
        null,
        &[
            ("null", null_object as usize),
            ("alloc", null_object as usize),
            ("allocWithZone:", null_object as usize),
            ("new", null_object as usize),
        ],
    );
    methods(
        null,
        &[
            ("description", null_description as usize),
            ("copyWithZone:", null_copy as usize),
        ],
    );
    // kCFNull is the one NSNull (toll-free bridged).
    registry.data("kCFNull", leak(null_object(0, 0)));

    dates::register(registry);
    errors::register();
    urls::register();
    url_components::register(registry);

    registry.function("NSClassFromString", class_from_string as usize);
    registry.function("NSStringFromClass", string_from_class as usize);
    registry.function("NSSelectorFromString", selector_from_string as usize);
    registry.function("NSStringFromSelector", string_from_selector as usize);
    registry.function("NSProtocolFromString", protocol_from_string as usize);
    registry.function("NSStringFromProtocol", string_from_protocol as usize);
    registry.function("NSStringFromRange", string_from_range as usize);
    registry.function("NSRangeFromString", range_from_string as usize);
    for (name, object, value) in [
        ("kCFBooleanTrue", "__kCFBooleanTrue", true),
        ("kCFBooleanFalse", "__kCFBooleanFalse", false),
    ] {
        let boolean = collections::number_bool(value);
        registry.data(name, leak(boolean));
        // A literal `@YES` in a newer game points at the object itself.
        registry.data(object, boolean);
    }
    registry.data("kCFAllocatorDefault", leak(0usize));
}

extern "C" fn null_object(_: Class, _: Sel) -> Id {
    *NULL.get_or_init(|| runtime::alloc_instance(runtime::class_named("NSNull")))
}

extern "C" fn null_copy(this: Id, _: Sel, _zone: usize) -> Id {
    this
}

extern "C" fn null_description(_: Id, _: Sel) -> Id {
    string::make("<null>")
}

extern "C" fn class_from_string(name: Id) -> Class {
    if name == 0 {
        return 0;
    }
    let name = std::ffi::CString::new(string::get(name)).unwrap_or_default();
    let class = crate::apple_objects::reflect::look_up_class(name.as_ptr());
    if class != 0
        && lock()
            .classes
            .get(&class)
            .map(|record| record.placeholder)
            .unwrap_or(false)
    {
        return 0;
    }
    class
}

extern "C" fn string_from_class(class: Class) -> Id {
    if class == 0 {
        return 0;
    }
    string::make(&crate::apple_objects::swift_bridge::class_name(class))
}

extern "C" fn selector_from_string(name: Id) -> Sel {
    if name == 0 {
        return 0;
    }
    runtime::sel(&string::get(name))
}

extern "C" fn string_from_selector(selector: Sel) -> Id {
    if selector == 0 {
        return 0;
    }
    let name = lock().sel_name(selector);
    string::make(&name)
}

extern "C" fn protocol_from_string(name: Id) -> usize {
    if name == 0 {
        return 0;
    }
    runtime::protocol_or_apples(&string::get(name))
}

extern "C" fn string_from_protocol(protocol: usize) -> Id {
    if protocol == 0 {
        return 0;
    }
    let name = unsafe { runtime::cstr(*((protocol + PROTOCOL_NAME_OFFSET) as *const usize)) };
    string::make(&name)
}

extern "C" fn string_from_range(range: Range) -> Id {
    string::make(&format!("{{{}, {}}}", range.location, range.length))
}

extern "C" fn range_from_string(text: Id) -> Range {
    if text == 0 {
        return Range { location: 0, length: 0 };
    }
    let [location, length] = geometry::numbers(&string::get(text));
    Range {
        location: location.max(0.0) as usize,
        length: length.max(0.0) as usize,
    }
}
