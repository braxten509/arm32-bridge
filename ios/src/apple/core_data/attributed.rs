//! `NSAttributedString`, `NSMutableAttributedString`, `NSParagraphStyle`, and `NSMutableParagraphStyle`.
//!
//! Used by `crate::apple::register` to register the attributed-string and paragraph-style classes
//! plus attribute-name symbols, and by text-drawing and label code to read plain text and styles.
//!
//! Uses `super::{collections, string}`, `crate::apple::shared::{object, properties}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach::BlockHeader`, and `crate::loader::symbols`.
//!
//! Main parts, in order: attribute-name constants, public registration and query helpers, storage
//! helpers, `NSAttributedString` / `NSMutableAttributedString` methods, and `NSParagraphStyle` methods.

use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::{leak, Registry};

/// Instance size (8-byte `isa` pointer; text and attributes live in shared property storage).
const ATTRIBUTED_INSTANCE_SIZE: usize = 8;
const PARAGRAPH_WRITING_NATURAL: isize = -1;
const PARAGRAPH_KEYS: [&str; 13] = [
    "ps.alignment",
    "ps.lineBreakMode",
    "ps.writingDirection",
    "ps.lineSpacing",
    "ps.paragraphSpacing",
    "ps.spacingBefore",
    "ps.firstIndent",
    "ps.headIndent",
    "ps.tailIndent",
    "ps.minHeight",
    "ps.maxHeight",
    "ps.heightMultiple",
    "ps.hyphenation",
];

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
            (
                "attributesAtIndex:longestEffectiveRange:inRange:",
                attributes_at_longest as usize,
            ),
            ("attribute:atIndex:effectiveRange:", attribute_at as usize),
            (
                "attribute:atIndex:longestEffectiveRange:inRange:",
                attribute_at_longest as usize,
            ),
            ("attributedSubstringFromRange:", attributed_substring as usize),
            (
                "enumerateAttributesInRange:options:usingBlock:",
                enumerate_attributes as usize,
            ),
            (
                "enumerateAttribute:inRange:options:usingBlock:",
                enumerate_attribute as usize,
            ),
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
            ("insertAttributedString:atIndex:", insert_attributed as usize),
            ("deleteCharactersInRange:", delete_characters as usize),
            ("replaceCharactersInRange:withString:", replace_characters as usize),
            (
                "replaceCharactersInRange:withAttributedString:",
                replace_characters_attributed as usize,
            ),
            ("setAttributedString:", set_attributed as usize),
            ("beginEditing", editing_noop as usize),
            ("endEditing", editing_noop as usize),
            ("mutableString", mutable_string as usize),
        ],
    );
    register_paragraph_styles();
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

fn clamp_range(this: Id, limit: Range) -> Range {
    let total = length(this, 0);
    let end = limit.location.saturating_add(limit.length).min(total);
    let start = limit.location.min(end);
    Range {
        location: start,
        length: end - start,
    }
}

extern "C" fn attributes_at_longest(this: Id, _: Sel, _index: usize, range: *mut Range, limit: Range) -> Id {
    if !range.is_null() {
        unsafe { *range = clamp_range(this, limit) };
    }
    match attributes_of(this) {
        0 => collections::dictionary_from(&[]),
        attributes => attributes,
    }
}

extern "C" fn attribute_at_longest(this: Id, _: Sel, name: Id, _index: usize, range: *mut Range, limit: Range) -> Id {
    if !range.is_null() {
        unsafe { *range = clamp_range(this, limit) };
    }
    attribute(this, &string::get(name))
}

extern "C" fn attributed_substring(this: Id, _: Sel, range: Range) -> Id {
    let units: Vec<u16> = text(this).encode_utf16().collect();
    let end = range.location.saturating_add(range.length).min(units.len());
    let start = range.location.min(end);
    let slice = String::from_utf16_lossy(&units[start..end]);
    let copy = runtime::alloc_instance(runtime::class_named("NSAttributedString"));
    store(copy, string::make(&slice), attributes_of(this));
    copy
}

extern "C" fn enumerate_attributes(this: Id, _: Sel, range: Range, _options: usize, block: usize) {
    if block == 0 {
        return;
    }
    let span = clamp_range(this, range);
    if span.length == 0 {
        return;
    }
    let attributes = match attributes_of(this) {
        0 => collections::dictionary_from(&[]),
        existing => existing,
    };
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Range, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    invoke(block, attributes, span, &mut stop);
}

extern "C" fn enumerate_attribute(this: Id, _: Sel, name: Id, range: Range, _options: usize, block: usize) {
    if block == 0 {
        return;
    }
    let span = clamp_range(this, range);
    if span.length == 0 {
        return;
    }
    let value = attribute(this, &string::get(name));
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Range, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    invoke(block, value, span, &mut stop);
}

extern "C" fn insert_attributed(this: Id, _: Sel, other: Id, index: usize) {
    if other == 0 {
        return;
    }
    let units: Vec<u16> = text(this).encode_utf16().collect();
    let at = index.min(units.len());
    let mut joined = String::from_utf16_lossy(&units[..at]);
    joined += &text(other);
    joined += &String::from_utf16_lossy(&units[at..]);
    let attributes = if attributes_of(this) == 0 {
        attributes_of(other)
    } else {
        attributes_of(this)
    };
    store(this, string::make(&joined), attributes);
}

extern "C" fn delete_characters(this: Id, selector: Sel, range: Range) {
    replace_characters(this, selector, range, string::make(""));
}

extern "C" fn replace_characters_attributed(this: Id, _: Sel, range: Range, other: Id) {
    let replacement = if other == 0 { String::new() } else { text(other) };
    replace_characters(this, 0, range, string::make(&replacement));
    if attributes_of(this) == 0 && other != 0 {
        set_attributes(this, attributes_of(other));
    }
}

extern "C" fn set_attributed(this: Id, _: Sel, other: Id) {
    if other == 0 {
        store(this, 0, 0);
    } else {
        store(this, string::make(&text(other)), attributes_of(other));
    }
}

extern "C" fn editing_noop(_this: Id, _: Sel) {}

fn register_paragraph_styles() {
    let style = define_class("NSParagraphStyle", "NSObject", ATTRIBUTED_INSTANCE_SIZE);
    let mutable = define_class("NSMutableParagraphStyle", "NSParagraphStyle", ATTRIBUTED_INSTANCE_SIZE);
    class_methods(style, &[("defaultParagraphStyle", paragraph_default as usize)]);
    methods(
        style,
        &[
            ("init", paragraph_init as usize),
            ("alignment", paragraph_get_alignment as usize),
            ("lineBreakMode", paragraph_get_line_break as usize),
            ("baseWritingDirection", paragraph_get_writing_direction as usize),
            ("lineSpacing", paragraph_get_line_spacing as usize),
            ("paragraphSpacing", paragraph_get_paragraph_spacing as usize),
            ("paragraphSpacingBefore", paragraph_get_spacing_before as usize),
            ("firstLineHeadIndent", paragraph_get_first_indent as usize),
            ("headIndent", paragraph_get_head_indent as usize),
            ("tailIndent", paragraph_get_tail_indent as usize),
            ("minimumLineHeight", paragraph_get_min_height as usize),
            ("maximumLineHeight", paragraph_get_max_height as usize),
            ("lineHeightMultiple", paragraph_get_height_multiple as usize),
            ("hyphenationFactor", paragraph_get_hyphenation as usize),
            ("copyWithZone:", paragraph_copy as usize),
            ("mutableCopyWithZone:", paragraph_mutable_copy as usize),
        ],
    );
    methods(
        mutable,
        &[
            ("setAlignment:", paragraph_set_alignment as usize),
            ("setLineBreakMode:", paragraph_set_line_break as usize),
            ("setBaseWritingDirection:", paragraph_set_writing_direction as usize),
            ("setLineSpacing:", paragraph_set_line_spacing as usize),
            ("setParagraphSpacing:", paragraph_set_paragraph_spacing as usize),
            ("setParagraphSpacingBefore:", paragraph_set_spacing_before as usize),
            ("setFirstLineHeadIndent:", paragraph_set_first_indent as usize),
            ("setHeadIndent:", paragraph_set_head_indent as usize),
            ("setTailIndent:", paragraph_set_tail_indent as usize),
            ("setMinimumLineHeight:", paragraph_set_min_height as usize),
            ("setMaximumLineHeight:", paragraph_set_max_height as usize),
            ("setLineHeightMultiple:", paragraph_set_height_multiple as usize),
            ("setHyphenationFactor:", paragraph_set_hyphenation as usize),
            ("setParagraphStyle:", paragraph_set_style as usize),
        ],
    );
}

fn paragraph_float(this: Id, key: &'static str) -> f64 {
    property_get(this, key).map_or(0.0, f64::from_bits)
}

fn paragraph_clone(this: Id, class_name: &str) -> Id {
    let copy = runtime::alloc_instance(runtime::class_named(class_name));
    for key in PARAGRAPH_KEYS {
        if let Some(value) = property_get(this, key) {
            property_set(copy, key, value);
        }
    }
    copy
}

extern "C" fn paragraph_default(_class: Class, _: Sel) -> Id {
    let style = runtime::alloc_instance(runtime::class_named("NSParagraphStyle"));
    property_set(style, "ps.writingDirection", PARAGRAPH_WRITING_NATURAL as u64);
    style
}

extern "C" fn paragraph_init(this: Id, _: Sel) -> Id {
    property_set(this, "ps.writingDirection", PARAGRAPH_WRITING_NATURAL as u64);
    this
}

extern "C" fn paragraph_copy(this: Id, _: Sel, _zone: usize) -> Id {
    paragraph_clone(this, "NSParagraphStyle")
}

extern "C" fn paragraph_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    paragraph_clone(this, "NSMutableParagraphStyle")
}

extern "C" fn paragraph_set_style(this: Id, _: Sel, other: Id) {
    if other == 0 {
        return;
    }
    for key in PARAGRAPH_KEYS {
        if let Some(value) = property_get(other, key) {
            property_set(this, key, value);
        }
    }
}

extern "C" fn paragraph_get_alignment(this: Id, _: Sel) -> isize {
    property_get(this, "ps.alignment").unwrap_or(0) as isize
}
extern "C" fn paragraph_set_alignment(this: Id, _: Sel, value: isize) {
    property_set(this, "ps.alignment", value as u64);
}
extern "C" fn paragraph_get_line_break(this: Id, _: Sel) -> isize {
    property_get(this, "ps.lineBreakMode").unwrap_or(0) as isize
}
extern "C" fn paragraph_set_line_break(this: Id, _: Sel, value: isize) {
    property_set(this, "ps.lineBreakMode", value as u64);
}
extern "C" fn paragraph_get_writing_direction(this: Id, _: Sel) -> isize {
    property_get(this, "ps.writingDirection").unwrap_or(PARAGRAPH_WRITING_NATURAL as u64) as isize
}
extern "C" fn paragraph_set_writing_direction(this: Id, _: Sel, value: isize) {
    property_set(this, "ps.writingDirection", value as u64);
}
extern "C" fn paragraph_get_line_spacing(this: Id, _: Sel) -> f64 {
    paragraph_float(this, "ps.lineSpacing")
}
extern "C" fn paragraph_set_line_spacing(this: Id, _: Sel, value: f64) {
    property_set(this, "ps.lineSpacing", value.to_bits());
}
extern "C" fn paragraph_get_paragraph_spacing(this: Id, _: Sel) -> f64 {
    paragraph_float(this, "ps.paragraphSpacing")
}
extern "C" fn paragraph_set_paragraph_spacing(this: Id, _: Sel, value: f64) {
    property_set(this, "ps.paragraphSpacing", value.to_bits());
}
extern "C" fn paragraph_get_spacing_before(this: Id, _: Sel) -> f64 {
    paragraph_float(this, "ps.spacingBefore")
}
extern "C" fn paragraph_set_spacing_before(this: Id, _: Sel, value: f64) {
    property_set(this, "ps.spacingBefore", value.to_bits());
}
extern "C" fn paragraph_get_first_indent(this: Id, _: Sel) -> f64 {
    paragraph_float(this, "ps.firstIndent")
}
extern "C" fn paragraph_set_first_indent(this: Id, _: Sel, value: f64) {
    property_set(this, "ps.firstIndent", value.to_bits());
}
extern "C" fn paragraph_get_head_indent(this: Id, _: Sel) -> f64 {
    paragraph_float(this, "ps.headIndent")
}
extern "C" fn paragraph_set_head_indent(this: Id, _: Sel, value: f64) {
    property_set(this, "ps.headIndent", value.to_bits());
}
extern "C" fn paragraph_get_tail_indent(this: Id, _: Sel) -> f64 {
    paragraph_float(this, "ps.tailIndent")
}
extern "C" fn paragraph_set_tail_indent(this: Id, _: Sel, value: f64) {
    property_set(this, "ps.tailIndent", value.to_bits());
}
extern "C" fn paragraph_get_min_height(this: Id, _: Sel) -> f64 {
    paragraph_float(this, "ps.minHeight")
}
extern "C" fn paragraph_set_min_height(this: Id, _: Sel, value: f64) {
    property_set(this, "ps.minHeight", value.to_bits());
}
extern "C" fn paragraph_get_max_height(this: Id, _: Sel) -> f64 {
    paragraph_float(this, "ps.maxHeight")
}
extern "C" fn paragraph_set_max_height(this: Id, _: Sel, value: f64) {
    property_set(this, "ps.maxHeight", value.to_bits());
}
extern "C" fn paragraph_get_height_multiple(this: Id, _: Sel) -> f64 {
    paragraph_float(this, "ps.heightMultiple")
}
extern "C" fn paragraph_set_height_multiple(this: Id, _: Sel, value: f64) {
    property_set(this, "ps.heightMultiple", value.to_bits());
}
extern "C" fn paragraph_get_hyphenation(this: Id, _: Sel) -> f32 {
    paragraph_float(this, "ps.hyphenation") as f32
}
extern "C" fn paragraph_set_hyphenation(this: Id, _: Sel, value: f32) {
    property_set(this, "ps.hyphenation", (value as f64).to_bits());
}
