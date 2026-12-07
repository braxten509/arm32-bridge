//! `NSParagraphStyle` and `NSMutableParagraphStyle` text layout properties.
//!
//! Used by `super::attributed::register` at startup so games configuring line spacing, alignment,
//! indents, wrapping mode, or hyphenation via `NSParagraphStyleAttributeName` share Apple defaults.
//!
//! Uses `crate::apple::shared::{object, properties}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: default writing-direction and property-key constants, `register`, float
//! and clone helpers, and Objective-C getters and setters.

use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const PARAGRAPH_INSTANCE_SIZE: usize = 8;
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

/// Registers `NSParagraphStyle` and `NSMutableParagraphStyle` and their accessors.
pub(super) fn register() {
    let style = define_class("NSParagraphStyle", "NSObject", PARAGRAPH_INSTANCE_SIZE);
    let mutable = define_class("NSMutableParagraphStyle", "NSParagraphStyle", PARAGRAPH_INSTANCE_SIZE);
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
