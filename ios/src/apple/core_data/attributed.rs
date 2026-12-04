//! `NSAttributedString` and `NSMutableAttributedString` stand-ins with whole-string attributes.
//!
//! Used by `crate::apple::register` to register the attributed-string classes and attribute-name
//! symbols, and by text-drawing and label code to read plain text and font/color attributes.
//!
//! Uses `super::{collections, string}`, `crate::apple::shared::{object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: attribute-name constants, public registration and query helpers, storage
//! helpers, `NSAttributedString` methods, and `NSMutableAttributedString` mutation methods.

use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// Instance size (8-byte `isa` pointer; text and attributes live in shared property storage).
const ATTRIBUTED_INSTANCE_SIZE: usize = 8;

/// Attribute key symbols and their string values, matching Apple's Foundation constants.
const ATTRIBUTE_NAMES: [(&str, &str); 6] = [
    ("NSFontAttributeName", "NSFont"),
    ("NSForegroundColorAttributeName", "NSColor"),
    ("NSBackgroundColorAttributeName", "NSBackgroundColor"),
    ("NSShadowAttributeName", "NSShadow"),
    ("NSParagraphStyleAttributeName", "NSParagraphStyle"),
    ("NSKernAttributeName", "NSKern"),
];

/// Registers `NSAttributedString`, `NSMutableAttributedString`, and their attribute-name symbols.
pub fn register(registry: &mut Registry) {
    let class = define_class("NSAttributedString", "NSObject", ATTRIBUTED_INSTANCE_SIZE);
    let mutable = define_class(
        "NSMutableAttributedString",
        "NSAttributedString",
        ATTRIBUTED_INSTANCE_SIZE,
    );
    methods(
        class,
        &[
            ("init", init as usize),
            ("initWithString:", init_with_string as usize),
            ("initWithString:attributes:", init_with_string_attributes as usize),
            ("initWithAttributedString:", init_with_attributed as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("string", get_string as usize),
            ("length", length as usize),
            ("attributesAtIndex:effectiveRange:", attributes_at as usize),
            ("attribute:atIndex:effectiveRange:", attribute_at as usize),
            ("copyWithZone:", copy_with_zone as usize),
            ("mutableCopyWithZone:", mutable_copy_with_zone as usize),
            ("isEqual:", is_equal as usize),
            ("isEqualToAttributedString:", is_equal as usize),
            ("description", description as usize),
        ],
    );
    methods(
        mutable,
        &[
            ("addAttribute:value:range:", add_attribute as usize),
            ("addAttributes:range:", add_attributes as usize),
            ("setAttributes:range:", set_attributes_range as usize),
            ("removeAttribute:range:", remove_attribute as usize),
            ("appendAttributedString:", append as usize),
            ("replaceCharactersInRange:withString:", replace_characters as usize),
            ("mutableString", mutable_string as usize),
        ],
    );
    for (name, value) in ATTRIBUTE_NAMES {
        registry.data(name, leak(string::make(value)));
    }
}

/// Returns the attribute named `name` (`"NSFont"`, `"NSColor"`, ...) of an attributed string, or 0.
pub fn attribute(text: Id, name: &str) -> Id {
    let attributes = attributes_of(text);
    if attributes == 0 {
        return 0;
    }
    runtime::send(attributes, "objectForKey:", &[string::make(name)])
}

/// Returns the plain text stored inside an attributed string.
pub fn text(text: Id) -> String {
    match property_get(text, "string") {
        Some(stored) if stored != 0 => string::get(stored as Id),
        _ => String::new(),
    }
}

fn attributes_of(text: Id) -> Id {
    property_get(text, "attributes").unwrap_or(0) as Id
}

/// Stores copies of `text`'s plain string and attribute dictionary (`0` for none).
fn store(this: Id, text: Id, attributes: Id) {
    let plain = if text == 0 { String::new() } else { string::get(text) };
    property_set(this, "string", string::make(&plain) as u64);
    set_attributes(this, attributes);
}

fn set_attributes(this: Id, attributes: Id) {
    let copy = if attributes == 0 {
        0
    } else {
        runtime::send(attributes, "mutableCopyWithZone:", &[0])
    };
    property_set(this, "attributes", copy as u64);
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    store(this, 0, 0);
    this
}

extern "C" fn init_with_string(this: Id, _: Sel, text: Id) -> Id {
    store(this, text, 0);
    this
}

extern "C" fn init_with_string_attributes(this: Id, _: Sel, text: Id, attributes: Id) -> Id {
    store(this, text, attributes);
    this
}

extern "C" fn init_with_attributed(this: Id, _: Sel, other: Id) -> Id {
    if other == 0 {
        store(this, 0, 0);
    } else {
        store(
            this,
            property_get(other, "string").unwrap_or(0) as Id,
            attributes_of(other),
        );
    }
    this
}

/// Decodes an attributed string from a nib (`NSString` and `NSAttributes`, single dict or array).
extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let decode = |key: &str| runtime::send(coder, "decodeObjectForKey:", &[string::make(key)]);
    let mut attributes = decode("NSAttributes");
    if attributes != 0 && !runtime::responds(attributes, "objectForKey:") {
        attributes = if runtime::responds(attributes, "objectAtIndex:") && runtime::send(attributes, "count", &[]) > 0 {
            runtime::send(attributes, "objectAtIndex:", &[0])
        } else {
            0
        };
    }
    store(this, decode("NSString"), attributes);
    this
}

extern "C" fn get_string(this: Id, _: Sel) -> Id {
    property_get(this, "string").unwrap_or(0) as Id
}

extern "C" fn length(this: Id, _: Sel) -> usize {
    text(this).encode_utf16().count()
}

/// Returns the attributes at an index; one attribute map spans the whole string.
extern "C" fn attributes_at(this: Id, _: Sel, _index: usize, range: *mut Range) -> Id {
    if !range.is_null() {
        unsafe {
            *range = Range {
                location: 0,
                length: length(this, runtime::sel("length")),
            }
        };
    }
    match attributes_of(this) {
        0 => collections::dictionary_from(&[]),
        attributes => attributes,
    }
}

extern "C" fn attribute_at(this: Id, _: Sel, name: Id, _index: usize, range: *mut Range) -> Id {
    if !range.is_null() {
        unsafe {
            *range = Range {
                location: 0,
                length: length(this, runtime::sel("length")),
            }
        };
    }
    attribute(this, &string::get(name))
}

fn copy_into(this: Id, class: Class) -> Id {
    let copy = runtime::send(class, "alloc", &[]);
    init_with_attributed(copy, runtime::sel("initWithAttributedString:"), this)
}

extern "C" fn copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    copy_into(this, runtime::class_named("NSAttributedString"))
}

extern "C" fn mutable_copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    copy_into(this, runtime::class_named("NSMutableAttributedString"))
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    other != 0 && runtime::responds(other, "attributesAtIndex:effectiveRange:") && text(this) == text(other)
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    string::make(&text(this))
}

fn mutable_attributes(this: Id) -> Id {
    if attributes_of(this) == 0 {
        set_attributes(this, collections::dictionary_from(&[]));
    }
    attributes_of(this)
}

extern "C" fn add_attribute(this: Id, _: Sel, name: Id, value: Id, _range: Range) {
    runtime::send(mutable_attributes(this), "setObject:forKey:", &[value, name]);
}

extern "C" fn add_attributes(this: Id, _: Sel, attributes: Id, _range: Range) {
    if attributes != 0 {
        runtime::send(mutable_attributes(this), "addEntriesFromDictionary:", &[attributes]);
    }
}

extern "C" fn set_attributes_range(this: Id, _: Sel, attributes: Id, _range: Range) {
    set_attributes(this, attributes);
}

extern "C" fn remove_attribute(this: Id, _: Sel, name: Id, _range: Range) {
    runtime::send(mutable_attributes(this), "removeObjectForKey:", &[name]);
}

extern "C" fn append(this: Id, _: Sel, other: Id) {
    let joined = text(this) + &if other == 0 { String::new() } else { text(other) };
    let attributes = attributes_of(this);
    let attributes = if attributes == 0 && other != 0 {
        attributes_of(other)
    } else {
        attributes
    };
    store(this, string::make(&joined), attributes);
}

extern "C" fn replace_characters(this: Id, _: Sel, range: Range, with: Id) {
    let units: Vec<u16> = text(this).encode_utf16().collect();
    let start = range.location.min(units.len());
    let end = (range.location + range.length).min(units.len());
    let mut joined = String::from_utf16_lossy(&units[..start]);
    joined += &if with == 0 { String::new() } else { string::get(with) };
    joined += &String::from_utf16_lossy(&units[end..]);
    store(this, string::make(&joined), attributes_of(this));
}

extern "C" fn mutable_string(this: Id, _: Sel) -> Id {
    get_string(this, runtime::sel("string"))
}
