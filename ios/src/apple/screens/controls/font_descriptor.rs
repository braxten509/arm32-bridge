//! `UIFontDescriptor` class, UIKit descriptor attribute symbols, and `UIFont` descriptor bridges.
//!
//! Used by `controls::register` and `controls::fonts` (`+fontWithDescriptor:size:` and
//! `-fontDescriptor`). Interoperates with CoreText's shared attribute key strings.
//!
//! Uses `super::{dynamic_type, font_descriptor_traits, fonts, helpers, text_styles}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared::{object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: attribute key constants, `register`, `UIFont` bridge helpers,
//! `UIFontDescriptor` class methods, instance methods, and private dictionary/matching helpers.

use super::dynamic_type::{line_share_of_style, preferred};
use super::font_descriptor_matching::{
    attribute_float, attribute_string, attributes_match_query, dictionary_pairs_safe, lookup_attribute,
    mandatory_key_names, merge_attribute_pairs, remove_attribute_key, symbolic_traits_from_attributes,
    transform_from_value, upsert_pair, value_with_transform,
};
use super::font_descriptor_traits::{
    attributes_with_design, attributes_with_traits, font_of_attributes, traits_of_attributes,
};
use super::fonts::{family_name_of, font, font_name_and_size, font_with_style, SYSTEM_FONT};
use super::helpers::{class_is, get_id, text_of, OBJECT_INSTANCE_SIZE};
use super::text_styles::{StyleForm, LINE_STEP};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::core_text::{even_digit_settings, wants_even_digits};
use crate::apple::graphics::drawing::{
    all_available_fonts, has_even_digits, plain_name, symbolic_traits as traits_of_font, tells_slant, with_even_digits,
    with_line_share, with_told_slant, SystemFace, ITALIC_TRAIT, LOOSE_LINES_TRAIT, TIGHT_LINES_TRAIT,
};
use crate::apple::graphics::geometry::{Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const KEY_ATTRIBUTES: &str = "fontDescriptor.attributes";

pub(super) const ATTRIBUTE_NAME: &str = "NSFontNameAttribute";
pub(super) const ATTRIBUTE_FAMILY: &str = "NSFontFamilyAttribute";
pub(super) const ATTRIBUTE_FACE: &str = "NSFontFaceAttribute";
const ATTRIBUTE_VISIBLE_NAME: &str = "NSFontVisibleNameAttribute";
pub(super) const ATTRIBUTE_SIZE: &str = "NSFontSizeAttribute";
const ATTRIBUTE_MATRIX: &str = "NSFontMatrixAttribute";
const ATTRIBUTE_CHARACTER_SET: &str = "NSCTFontCharacterSetAttribute";
const ATTRIBUTE_CASCADE_LIST: &str = "NSCTFontCascadeListAttribute";
pub(super) const ATTRIBUTE_TRAITS: &str = "NSCTFontTraitsAttribute";
const ATTRIBUTE_FIXED_ADVANCE: &str = "NSCTFontFixedAdvanceAttribute";
const ATTRIBUTE_FEATURE_SETTINGS: &str = "NSCTFontFeatureSettingsAttribute";
pub(super) const ATTRIBUTE_TEXT_STYLE: &str = "NSCTFontUIUsageAttribute";
pub(super) const TRAIT_SYMBOLIC: &str = "NSCTFontSymbolicTrait";
const FEATURE_TYPE_IDENTIFIER: &str = "CTFeatureTypeIdentifier";
const FEATURE_SELECTOR_IDENTIFIER: &str = "CTFeatureSelectorIdentifier";

const CODER_KEY_ATTRIBUTES: &str = "UIFontDescriptorAttributes";
const CODER_KEY_LEGACY_ATTRIBUTES: &str = "NSAttributes";

const DEFAULT_FALLBACK_POINT_SIZE: f64 = 12.0;

/// UIKit descriptor constants not already published by `graphics::core_text::constants`.
const EXTRA_DESCRIPTOR_CONSTANTS: [(&str, &str); 10] = [
    ("UIFontDescriptorFaceAttribute", ATTRIBUTE_FACE),
    ("UIFontDescriptorVisibleNameAttribute", ATTRIBUTE_VISIBLE_NAME),
    ("UIFontDescriptorMatrixAttribute", ATTRIBUTE_MATRIX),
    ("UIFontDescriptorCharacterSetAttribute", ATTRIBUTE_CHARACTER_SET),
    ("UIFontDescriptorCascadeListAttribute", ATTRIBUTE_CASCADE_LIST),
    ("UIFontDescriptorFixedAdvanceAttribute", ATTRIBUTE_FIXED_ADVANCE),
    ("UIFontDescriptorFeatureSettingsAttribute", ATTRIBUTE_FEATURE_SETTINGS),
    ("UIFontDescriptorTextStyleAttribute", ATTRIBUTE_TEXT_STYLE),
    ("UIFontFeatureTypeIdentifierKey", FEATURE_TYPE_IDENTIFIER),
    ("UIFontFeatureSelectorIdentifierKey", FEATURE_SELECTOR_IDENTIFIER),
];

/// Registers `UIFontDescriptor` and the additional UIKit font-descriptor string constants.
pub(super) fn register(registry: &mut Registry) {
    for (symbol_name, string_value) in EXTRA_DESCRIPTOR_CONSTANTS {
        registry.data(symbol_name, leak(string::make(string_value)));
    }
    let descriptor_class = define_class("UIFontDescriptor", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        descriptor_class,
        &[
            ("fontDescriptorWithFontAttributes:", descriptor_with_attributes as usize),
            ("fontDescriptorWithName:size:", descriptor_with_name_size as usize),
            ("fontDescriptorWithName:matrix:", descriptor_with_name_matrix as usize),
            (
                "preferredFontDescriptorWithTextStyle:",
                preferred_descriptor_for_style as usize,
            ),
            (
                "preferredFontDescriptorWithTextStyle:compatibleWithTraitCollection:",
                preferred_descriptor_for_style_traits as usize,
            ),
            ("supportsSecureCoding", supports_secure_coding as usize),
        ],
    );
    methods(
        descriptor_class,
        &[
            ("init", init as usize),
            ("initWithFontAttributes:", init_with_attributes as usize),
            ("fontAttributes", font_attributes as usize),
            ("postscriptName", postscript_name as usize),
            ("pointSize", point_size as usize),
            ("matrix", matrix as usize),
            ("symbolicTraits", symbolic_traits as usize),
            ("objectForKey:", object_for_key as usize),
            (
                "fontDescriptorByAddingAttributes:",
                descriptor_by_adding_attributes as usize,
            ),
            (
                "fontDescriptorWithSymbolicTraits:",
                descriptor_with_symbolic_traits as usize,
            ),
            ("fontDescriptorWithDesign:", descriptor_with_design as usize),
            ("fontDescriptorWithSize:", descriptor_with_size as usize),
            ("fontDescriptorWithMatrix:", descriptor_with_matrix as usize),
            ("fontDescriptorWithFace:", descriptor_with_face as usize),
            ("fontDescriptorWithFamily:", descriptor_with_family as usize),
            (
                "matchingFontDescriptorsWithMandatoryKeys:",
                matching_descriptors as usize,
            ),
            ("copyWithZone:", copy_with_zone as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("encodeWithCoder:", encode_with_coder as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", description as usize),
        ],
    );
}

/// Builds a `UIFontDescriptor` describing a `UIFont` with `name`, `size`, and optional `text_style`.
pub(super) fn descriptor_for_font(name: &str, size: f64, text_style: &str) -> Id {
    let (name, even_digits, told_slant) = (plain_name(name), has_even_digits(name), tells_slant(name));
    let family = if name.starts_with('.') {
        family_name_of(name)
    } else {
        name.split('-').next().unwrap_or(name)
    };
    let mut pairs = vec![
        (string::hand_out(ATTRIBUTE_NAME), string::hand_out(name)),
        (string::hand_out(ATTRIBUTE_FAMILY), string::hand_out(family)),
        (string::hand_out(ATTRIBUTE_SIZE), collections::number_float(size)),
    ];
    let form = StyleForm::of_name(text_style);
    let usage = match form {
        Some(_) => Some(text_style.to_string()),
        None => SystemFace::of_name(name).and_then(|face| {
            let demi = SystemFace::of_usage_name(text_style).is_some_and(|asked| asked.demi);
            SystemFace { demi, ..face }.usage_name()
        }),
    };
    if let Some(usage) = usage {
        pairs.push((string::hand_out(ATTRIBUTE_TEXT_STYLE), string::hand_out(&usage)));
    }
    if even_digits {
        pairs.push((string::hand_out(ATTRIBUTE_FEATURE_SETTINGS), even_digit_settings()));
    }
    // A text style's font tells the traits of its face and of its lines; its face may have other than its name says.
    let traits = match form {
        Some(form) => {
            SystemFace::of_name(name).map_or_else(|| form.symbolic_traits(), |face| form.traits_with_face(face))
        }
        None => traits_of_font(name),
    };
    let traits = traits | if told_slant { ITALIC_TRAIT } else { 0 };
    // No traits need saying so where the face's own name says otherwise, as with a condensed text style.
    if traits != 0 || traits_of_font(name) != 0 {
        pairs.push((string::hand_out(ATTRIBUTE_TRAITS), traits_dictionary(traits)));
    }
    make_autoreleased_descriptor(&pairs)
}

/// Resolves a `UIFont` from a `UIFontDescriptor` and requested `size` (`0.0` uses descriptor size).
pub(super) fn font_from_descriptor(descriptor: Id, requested_size: f64) -> Id {
    if descriptor == 0 {
        let size = if requested_size > 0.0 {
            requested_size
        } else {
            DEFAULT_FALLBACK_POINT_SIZE
        };
        return font(SYSTEM_FONT, size);
    }
    let attributes = if runtime::responds(descriptor, "fontAttributes") {
        runtime::send(descriptor, "fontAttributes", &[])
    } else {
        crate::apple::graphics::core_text::descriptor_attributes(descriptor).unwrap_or(0)
    };
    let is_size = |size: f64| size > 0.0 && size.is_finite();
    let effective_size = if is_size(requested_size) {
        requested_size
    } else {
        let stored_size = attribute_float(attributes, ATTRIBUTE_SIZE).unwrap_or(0.0);
        if is_size(stored_size) {
            stored_size
        } else {
            DEFAULT_FALLBACK_POINT_SIZE
        }
    };
    let found = font_of_attributes(attributes, effective_size);
    let (name, size) = font_name_and_size(found);
    // Only the system's fonts have digits of two kinds, and lines as a text style wants them.
    let text_style = attribute_string(attributes, ATTRIBUTE_TEXT_STYLE).unwrap_or_default();
    let form = StyleForm::of_name(&text_style);
    let even_digits = wants_even_digits(attributes) == Some(true);
    if !name.starts_with('.') || (!even_digits && form.is_none()) {
        return found;
    }
    let mut name = with_even_digits(&name, even_digits);
    let mut kept = text_of(get_id(found, "textStyle"));
    if let Some(form) = form {
        let share = line_share_of_style(&text_style, size);
        // The short and tall forms have their lines in the name already.
        let more = if form.tight || form.loose {
            0.0
        } else {
            closer_lines(attributes)
        };
        // A tiny size would put the lines endlessly far apart.
        let added = more / size;
        name = with_line_share(&name, share + if added.is_finite() { added } else { 0.0 });
        if form.is_condensed() && traits_of_attributes(attributes) & ITALIC_TRAIT != 0 {
            name = with_told_slant(&name);
        }
        kept = text_style;
    }
    font_with_style(&name, size, &kept)
}

/// How many points closer or wider than usual the traits want lines.
fn closer_lines(attributes: Id) -> f64 {
    let traits = symbolic_traits_from_attributes(attributes);
    if traits & TIGHT_LINES_TRAIT != 0 {
        -LINE_STEP
    } else if traits & LOOSE_LINES_TRAIT != 0 {
        LINE_STEP
    } else {
        0.0
    }
}

extern "C" fn supports_secure_coding(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn descriptor_with_attributes(class: Class, _: Sel, attributes: Id) -> Id {
    let instance = runtime::send(class, "alloc", &[]);
    let initialized = runtime::send(instance, "initWithFontAttributes:", &[attributes]);
    runtime::send(initialized, "autorelease", &[])
}

extern "C" fn descriptor_with_name_size(_: Class, _: Sel, name: Id, size: f64) -> Id {
    let mut pairs = Vec::new();
    if name != 0 && string::is_string(name) {
        pairs.push((string::hand_out(ATTRIBUTE_NAME), name));
    }
    if size > 0.0 {
        pairs.push((string::hand_out(ATTRIBUTE_SIZE), collections::number_float(size)));
    }
    make_autoreleased_descriptor(&pairs)
}

extern "C" fn descriptor_with_name_matrix(_: Class, _: Sel, name: Id, transform: Transform) -> Id {
    let mut pairs = Vec::new();
    if name != 0 && string::is_string(name) {
        pairs.push((string::hand_out(ATTRIBUTE_NAME), name));
    }
    let matrix_value = value_with_transform(transform);
    if matrix_value != 0 {
        pairs.push((string::hand_out(ATTRIBUTE_MATRIX), matrix_value));
    }
    make_autoreleased_descriptor(&pairs)
}

extern "C" fn preferred_descriptor_for_style(class: Class, selector: Sel, style: Id) -> Id {
    preferred_descriptor_for_style_traits(class, selector, style, 0)
}

extern "C" fn preferred_descriptor_for_style_traits(_: Class, _: Sel, style: Id, traits: Id) -> Id {
    let wanted = preferred(style, traits);
    let mut pairs = vec![
        (string::hand_out(ATTRIBUTE_NAME), string::hand_out(&wanted.face)),
        (string::hand_out(ATTRIBUTE_SIZE), collections::number_float(wanted.size)),
    ];
    if let Some(name) = wanted.style.as_ref().filter(|_| style != 0) {
        pairs.push((string::hand_out(ATTRIBUTE_TEXT_STYLE), string::hand_out(name)));
    }
    if wanted.traits != 0 {
        pairs.push((string::hand_out(ATTRIBUTE_TRAITS), traits_dictionary(wanted.traits)));
    }
    make_autoreleased_descriptor(&pairs)
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    store_attributes(this, &[]);
    this
}

extern "C" fn init_with_attributes(this: Id, _: Sel, attributes: Id) -> Id {
    let pairs = dictionary_pairs_safe(attributes);
    store_attributes(this, &pairs);
    this
}

extern "C" fn font_attributes(this: Id, _: Sel) -> Id {
    let stored = get_id(this, KEY_ATTRIBUTES);
    if stored != 0 {
        stored
    } else {
        collections::dictionary_from(&[])
    }
}

extern "C" fn postscript_name(this: Id, _: Sel) -> Id {
    let attributes = font_attributes(this, 0);
    let exact = lookup_attribute(attributes, ATTRIBUTE_NAME);
    if exact != 0 {
        return exact;
    }
    lookup_attribute(attributes, ATTRIBUTE_FAMILY)
}

extern "C" fn point_size(this: Id, _: Sel) -> f64 {
    attribute_float(font_attributes(this, 0), ATTRIBUTE_SIZE).unwrap_or(0.0)
}

extern "C" fn matrix(this: Id, _: Sel) -> Transform {
    let value = lookup_attribute(font_attributes(this, 0), ATTRIBUTE_MATRIX);
    transform_from_value(value).unwrap_or(IDENTITY)
}

extern "C" fn symbolic_traits(this: Id, _: Sel) -> u32 {
    traits_of_attributes(font_attributes(this, 0))
}

extern "C" fn object_for_key(this: Id, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    let attributes = font_attributes(this, 0);
    if string::is_string(key) {
        lookup_attribute(attributes, &string::get(key))
    } else {
        runtime::send(attributes, "objectForKey:", &[key])
    }
}

extern "C" fn descriptor_by_adding_attributes(this: Id, _: Sel, additions: Id) -> Id {
    let merged = merge_attribute_pairs(font_attributes(this, 0), additions);
    make_autoreleased_descriptor(&merged)
}

/// Nil where the font's family has no face with these traits.
extern "C" fn descriptor_with_symbolic_traits(this: Id, _: Sel, traits: u32) -> Id {
    attributes_with_traits(font_attributes(this, 0), traits).map_or(0, |pairs| make_autoreleased_descriptor(&pairs))
}

/// Nil for another font than the system's.
extern "C" fn descriptor_with_design(this: Id, _: Sel, design: Id) -> Id {
    attributes_with_design(font_attributes(this, 0), design).map_or(0, |pairs| make_autoreleased_descriptor(&pairs))
}

extern "C" fn descriptor_with_size(this: Id, _: Sel, size: f64) -> Id {
    let mut pairs = dictionary_pairs_safe(font_attributes(this, 0));
    upsert_pair(
        &mut pairs,
        string::make(ATTRIBUTE_SIZE),
        collections::number_float(size),
    );
    make_autoreleased_descriptor(&pairs)
}

extern "C" fn descriptor_with_matrix(this: Id, _: Sel, transform: Transform) -> Id {
    let mut pairs = dictionary_pairs_safe(font_attributes(this, 0));
    let matrix_value = value_with_transform(transform);
    if matrix_value != 0 {
        upsert_pair(&mut pairs, string::make(ATTRIBUTE_MATRIX), matrix_value);
    }
    make_autoreleased_descriptor(&pairs)
}

extern "C" fn descriptor_with_face(this: Id, _: Sel, face: Id) -> Id {
    let mut pairs = dictionary_pairs_safe(font_attributes(this, 0));
    remove_attribute_key(&mut pairs, ATTRIBUTE_NAME);
    if face != 0 {
        upsert_pair(&mut pairs, string::make(ATTRIBUTE_FACE), face);
    } else {
        remove_attribute_key(&mut pairs, ATTRIBUTE_FACE);
    }
    make_autoreleased_descriptor(&pairs)
}

extern "C" fn descriptor_with_family(this: Id, _: Sel, family: Id) -> Id {
    let mut pairs = dictionary_pairs_safe(font_attributes(this, 0));
    remove_attribute_key(&mut pairs, ATTRIBUTE_NAME);
    remove_attribute_key(&mut pairs, ATTRIBUTE_FACE);
    if family != 0 {
        upsert_pair(&mut pairs, string::make(ATTRIBUTE_FAMILY), family);
    } else {
        remove_attribute_key(&mut pairs, ATTRIBUTE_FAMILY);
    }
    make_autoreleased_descriptor(&pairs)
}

extern "C" fn matching_descriptors(this: Id, _: Sel, mandatory_keys: Id) -> Id {
    let query_attributes = font_attributes(this, 0);
    let required_keys = mandatory_key_names(mandatory_keys);
    let mut matched = Vec::new();
    for (name, _) in all_available_fonts() {
        let family = name.split('-').next().unwrap_or(&name);
        let candidate_pairs = [
            (string::hand_out(ATTRIBUTE_NAME), string::hand_out(&name)),
            (string::hand_out(ATTRIBUTE_FAMILY), string::hand_out(family)),
        ];
        let candidate_dictionary = collections::dictionary_from(&candidate_pairs);
        if attributes_match_query(candidate_dictionary, query_attributes, required_keys.as_deref()) {
            matched.push(make_autoreleased_descriptor(&candidate_pairs));
        }
    }
    if matched.is_empty() {
        let fallback_pairs = dictionary_pairs_safe(query_attributes);
        if !fallback_pairs.is_empty() {
            matched.push(make_autoreleased_descriptor(&fallback_pairs));
        }
    }
    collections::array_autoreleased(&matched)
}

extern "C" fn copy_with_zone(this: Id, _: Sel, _zone: usize) -> Id {
    let copy = runtime::alloc_instance(runtime::class_named("UIFontDescriptor"));
    let pairs = dictionary_pairs_safe(font_attributes(this, 0));
    store_attributes(copy, &pairs);
    copy
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    if coder == 0 || !runtime::responds(coder, "decodeObjectForKey:") {
        store_attributes(this, &[]);
        return this;
    }
    let mut decoded = runtime::send(coder, "decodeObjectForKey:", &[string::make(CODER_KEY_ATTRIBUTES)]);
    if decoded == 0 {
        decoded = runtime::send(
            coder,
            "decodeObjectForKey:",
            &[string::make(CODER_KEY_LEGACY_ATTRIBUTES)],
        );
    }
    let pairs = dictionary_pairs_safe(decoded);
    store_attributes(this, &pairs);
    this
}

extern "C" fn encode_with_coder(this: Id, _: Sel, coder: Id) {
    if coder == 0 || !runtime::responds(coder, "encodeObject:forKey:") {
        return;
    }
    let attributes = font_attributes(this, 0);
    runtime::send(
        coder,
        "encodeObject:forKey:",
        &[attributes, string::make(CODER_KEY_ATTRIBUTES)],
    );
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 || !class_is(other, "UIFontDescriptor") {
        return false;
    }
    let left = font_attributes(this, 0);
    let right = font_attributes(other, 0);
    runtime::send(left, "isEqual:", &[right]) & 0xFF != 0
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    runtime::send(font_attributes(this, 0), "hash", &[])
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let text = string::describe(font_attributes(this, 0));
    string::make(&format!("UIFontDescriptor <{this:#x}> {text}"))
}

fn store_attributes(this: Id, pairs: &[(Id, Id)]) {
    let dictionary = collections::dictionary_from(pairs);
    property_set_object(this, KEY_ATTRIBUTES, dictionary);
    counted::release(dictionary);
}

/// The traits dictionary of a new descriptor's pairs, let go with the pool.
fn traits_dictionary(traits: u32) -> Id {
    let symbolic = (
        string::hand_out(TRAIT_SYMBOLIC),
        collections::number_int(i64::from(traits)),
    );
    counted::autorelease(collections::dictionary_from(&[symbolic]))
}

fn make_autoreleased_descriptor(pairs: &[(Id, Id)]) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("UIFontDescriptor"));
    store_attributes(instance, pairs);
    runtime::send(instance, "autorelease", &[])
}
