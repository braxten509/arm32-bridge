//! `UIFontDescriptor` class, UIKit descriptor attribute symbols, and `UIFont` descriptor bridges.
//!
//! Used by `controls::register` and `controls::fonts` (`+fontWithDescriptor:size:` and
//! `-fontDescriptor`). Interoperates with CoreText's shared attribute key strings.
//!
//! Uses `super::{dynamic_type, fonts, helpers}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared::{object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: attribute key constants, `register`, `UIFont` bridge helpers,
//! `UIFontDescriptor` class methods, instance methods, and private dictionary/matching helpers.

use super::dynamic_type::text_style_specification;
use super::fonts::{font, system_font, BOLD_FONT, ITALIC_FONT, SYSTEM_FONT};
use super::helpers::{class_is, get_id, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::all_available_fonts;
use crate::apple::graphics::geometry::{Transform, IDENTITY};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const KEY_ATTRIBUTES: &str = "fontDescriptor.attributes";

const ATTRIBUTE_NAME: &str = "NSFontNameAttribute";
const ATTRIBUTE_FAMILY: &str = "NSFontFamilyAttribute";
const ATTRIBUTE_FACE: &str = "NSFontFaceAttribute";
const ATTRIBUTE_VISIBLE_NAME: &str = "NSFontVisibleNameAttribute";
const ATTRIBUTE_SIZE: &str = "NSFontSizeAttribute";
const ATTRIBUTE_MATRIX: &str = "NSFontMatrixAttribute";
const ATTRIBUTE_CHARACTER_SET: &str = "NSCTFontCharacterSetAttribute";
const ATTRIBUTE_CASCADE_LIST: &str = "NSCTFontCascadeListAttribute";
const ATTRIBUTE_TRAITS: &str = "NSCTFontTraitsAttribute";
const ATTRIBUTE_FIXED_ADVANCE: &str = "NSCTFontFixedAdvanceAttribute";
const ATTRIBUTE_FEATURE_SETTINGS: &str = "NSCTFontFeatureSettingsAttribute";
const ATTRIBUTE_TEXT_STYLE: &str = "NSCTFontUIUsageAttribute";
const TRAIT_SYMBOLIC: &str = "NSCTFontSymbolicTrait";
const FEATURE_TYPE_IDENTIFIER: &str = "CTFeatureTypeIdentifier";
const FEATURE_SELECTOR_IDENTIFIER: &str = "CTFeatureSelectorIdentifier";

const CODER_KEY_ATTRIBUTES: &str = "UIFontDescriptorAttributes";
const CODER_KEY_LEGACY_ATTRIBUTES: &str = "NSAttributes";

const SYMBOLIC_TRAIT_ITALIC: u32 = 1 << 0;
const SYMBOLIC_TRAIT_BOLD: u32 = 1 << 1;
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

/// Builds a `UIFontDescriptor` describing a `UIFont` with `name` and `size`.
pub(super) fn descriptor_for_font(name: &str, size: f64) -> Id {
    let family = if name.starts_with('.') {
        ".Helvetica Neue Interface"
    } else {
        name.split('-').next().unwrap_or(name)
    };
    let mut pairs = vec![
        (string::make(ATTRIBUTE_NAME), string::make(name)),
        (string::make(ATTRIBUTE_FAMILY), string::make(family)),
        (string::make(ATTRIBUTE_SIZE), collections::number_float(size)),
    ];
    let traits = inferred_symbolic_traits(name);
    if traits != 0 {
        let traits_dictionary =
            collections::dictionary_from(&[(string::make(TRAIT_SYMBOLIC), collections::number_int(i64::from(traits)))]);
        pairs.push((string::make(ATTRIBUTE_TRAITS), traits_dictionary));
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
    let effective_size = if requested_size > 0.0 {
        requested_size
    } else {
        let stored_size = attribute_float(attributes, ATTRIBUTE_SIZE).unwrap_or(0.0);
        if stored_size > 0.0 {
            stored_size
        } else {
            DEFAULT_FALLBACK_POINT_SIZE
        }
    };
    let traits = symbolic_traits_from_attributes(attributes);
    if let Some(name) = attribute_string(attributes, ATTRIBUTE_NAME) {
        if !name.is_empty() {
            if is_system_font_name(&name) && traits != 0 {
                return system_font(traits as isize, effective_size);
            }
            return font(&name, effective_size);
        }
    }
    if let Some(family) = attribute_string(attributes, ATTRIBUTE_FAMILY) {
        if !family.is_empty() {
            let resolved = if let Some(face) = attribute_string(attributes, ATTRIBUTE_FACE) {
                if !face.is_empty() {
                    format!("{family}-{face}")
                } else {
                    family
                }
            } else if traits & SYMBOLIC_TRAIT_BOLD != 0 && traits & SYMBOLIC_TRAIT_ITALIC != 0 {
                format!("{family}-BoldItalic")
            } else if traits & SYMBOLIC_TRAIT_BOLD != 0 {
                format!("{family}-Bold")
            } else if traits & SYMBOLIC_TRAIT_ITALIC != 0 {
                format!("{family}-Italic")
            } else {
                family
            };
            return font(&resolved, effective_size);
        }
    }
    system_font(traits as isize, effective_size)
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
        pairs.push((string::make(ATTRIBUTE_NAME), name));
    }
    if size > 0.0 {
        pairs.push((string::make(ATTRIBUTE_SIZE), collections::number_float(size)));
    }
    make_autoreleased_descriptor(&pairs)
}

extern "C" fn descriptor_with_name_matrix(_: Class, _: Sel, name: Id, transform: Transform) -> Id {
    let mut pairs = Vec::new();
    if name != 0 && string::is_string(name) {
        pairs.push((string::make(ATTRIBUTE_NAME), name));
    }
    let matrix_value = value_with_transform(transform);
    if matrix_value != 0 {
        pairs.push((string::make(ATTRIBUTE_MATRIX), matrix_value));
    }
    make_autoreleased_descriptor(&pairs)
}

extern "C" fn preferred_descriptor_for_style(_: Class, _: Sel, style: Id) -> Id {
    let (size, semibold) = text_style_specification(style);
    let font_name = if semibold { BOLD_FONT } else { SYSTEM_FONT };
    let mut pairs = vec![
        (string::make(ATTRIBUTE_NAME), string::make(font_name)),
        (string::make(ATTRIBUTE_SIZE), collections::number_float(size)),
    ];
    if style != 0 && string::is_string(style) {
        pairs.push((string::make(ATTRIBUTE_TEXT_STYLE), style));
    }
    if semibold {
        let traits_dictionary = collections::dictionary_from(&[(
            string::make(TRAIT_SYMBOLIC),
            collections::number_int(i64::from(SYMBOLIC_TRAIT_BOLD)),
        )]);
        pairs.push((string::make(ATTRIBUTE_TRAITS), traits_dictionary));
    }
    make_autoreleased_descriptor(&pairs)
}

extern "C" fn preferred_descriptor_for_style_traits(
    class: Class,
    selector: Sel,
    style: Id,
    _trait_collection: Id,
) -> Id {
    preferred_descriptor_for_style(class, selector, style)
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
    symbolic_traits_from_attributes(font_attributes(this, 0))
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

extern "C" fn descriptor_with_symbolic_traits(this: Id, _: Sel, traits: u32) -> Id {
    let current = font_attributes(this, 0);
    let existing_traits = lookup_attribute(current, ATTRIBUTE_TRAITS);
    let mut trait_pairs = dictionary_pairs_safe(existing_traits);
    upsert_pair(
        &mut trait_pairs,
        string::make(TRAIT_SYMBOLIC),
        collections::number_int(i64::from(traits)),
    );
    let mut pairs = dictionary_pairs_safe(current);
    upsert_pair(
        &mut pairs,
        string::make(ATTRIBUTE_TRAITS),
        collections::dictionary_from(&trait_pairs),
    );
    if let Some(name) = attribute_string(current, ATTRIBUTE_NAME) {
        if is_system_font_name(&name) {
            let updated_name = if traits & SYMBOLIC_TRAIT_BOLD != 0 {
                BOLD_FONT
            } else if traits & SYMBOLIC_TRAIT_ITALIC != 0 {
                ITALIC_FONT
            } else {
                SYSTEM_FONT
            };
            upsert_pair(&mut pairs, string::make(ATTRIBUTE_NAME), string::make(updated_name));
        } else if inferred_symbolic_traits(&name) != traits & (SYMBOLIC_TRAIT_BOLD | SYMBOLIC_TRAIT_ITALIC) {
            // The name wins over the traits when the font is made, so name the matching face.
            if let Some(face_name) = family_font_with_traits(&name, traits) {
                upsert_pair(&mut pairs, string::make(ATTRIBUTE_NAME), string::make(&face_name));
            }
        }
    }
    make_autoreleased_descriptor(&pairs)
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
            (string::make(ATTRIBUTE_NAME), string::make(&name)),
            (string::make(ATTRIBUTE_FAMILY), string::make(family)),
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
    collections::array_from(&matched)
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
}

fn make_autoreleased_descriptor(pairs: &[(Id, Id)]) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("UIFontDescriptor"));
    store_attributes(instance, pairs);
    runtime::send(instance, "autorelease", &[])
}

fn dictionary_pairs_safe(dictionary: Id) -> Vec<(Id, Id)> {
    if dictionary != 0 && collections::is_dictionary(dictionary) {
        collections::dictionary_pairs(dictionary)
    } else {
        Vec::new()
    }
}

fn lookup_attribute(dictionary: Id, wanted_key: &str) -> Id {
    for (key, value) in dictionary_pairs_safe(dictionary) {
        if string::is_string(key) && string::get(key) == wanted_key {
            return value;
        }
    }
    0
}

fn attribute_string(dictionary: Id, wanted_key: &str) -> Option<String> {
    let value = lookup_attribute(dictionary, wanted_key);
    (value != 0 && string::is_string(value)).then(|| string::get(value))
}

fn attribute_float(dictionary: Id, wanted_key: &str) -> Option<f64> {
    let value = lookup_attribute(dictionary, wanted_key);
    if value == 0 || !runtime::responds(value, "doubleValue") {
        return None;
    }
    let selector = runtime::sel("doubleValue");
    let implementation = runtime::imp_for(value, selector)?;
    let function: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
    Some(function(value, selector))
}

fn symbolic_traits_from_attributes(attributes: Id) -> u32 {
    let traits_dictionary = lookup_attribute(attributes, ATTRIBUTE_TRAITS);
    if traits_dictionary != 0 {
        let value = lookup_attribute(traits_dictionary, TRAIT_SYMBOLIC);
        if value != 0 && runtime::responds(value, "unsignedIntValue") {
            return runtime::send(value, "unsignedIntValue", &[]) as u32;
        }
        if value != 0 && runtime::responds(value, "integerValue") {
            return runtime::send(value, "integerValue", &[]) as u32;
        }
    }
    0
}

fn merge_attribute_pairs(base: Id, additions: Id) -> Vec<(Id, Id)> {
    let mut entries = dictionary_pairs_safe(base);
    for (key, value) in dictionary_pairs_safe(additions) {
        upsert_pair(&mut entries, key, value);
    }
    entries
}

fn upsert_pair(entries: &mut Vec<(Id, Id)>, new_key: Id, new_value: Id) {
    let target_name = string::is_string(new_key).then(|| string::get(new_key));
    if let Some(position) = entries.iter().position(|(existing_key, _)| {
        if let Some(ref wanted) = target_name {
            string::is_string(*existing_key) && string::get(*existing_key) == *wanted
        } else {
            *existing_key == new_key
        }
    }) {
        entries[position] = (new_key, new_value);
    } else {
        entries.push((new_key, new_value));
    }
}

fn remove_attribute_key(entries: &mut Vec<(Id, Id)>, key_name: &str) {
    entries.retain(|(key, _)| !(string::is_string(*key) && string::get(*key) == key_name));
}

fn mandatory_key_names(mandatory: Id) -> Option<Vec<String>> {
    if mandatory == 0 {
        return None;
    }
    let items = if collections::is_array(mandatory) {
        collections::array_items(mandatory)
    } else if runtime::responds(mandatory, "allObjects") {
        collections::array_items(runtime::send(mandatory, "allObjects", &[]))
    } else {
        Vec::new()
    };
    Some(
        items
            .into_iter()
            .filter(|&item| string::is_string(item))
            .map(string::get)
            .collect(),
    )
}

fn attributes_match_query(candidate: Id, query: Id, required_keys: Option<&[String]>) -> bool {
    for (key, wanted) in dictionary_pairs_safe(query) {
        if !string::is_string(key) {
            continue;
        }
        let key_name = string::get(key);
        if let Some(required) = required_keys {
            if !required.iter().any(|entry| entry == &key_name) {
                continue;
            }
        }
        if key_name == ATTRIBUTE_SIZE {
            continue;
        }
        let actual = lookup_attribute(candidate, &key_name);
        if actual == 0 {
            return false;
        }
        if string::is_string(wanted)
            && string::is_string(actual)
            && !string::get(actual).eq_ignore_ascii_case(&string::get(wanted))
        {
            return false;
        }
    }
    true
}

fn value_with_transform(transform: Transform) -> Id {
    let value_class = runtime::class_named("NSValue");
    let selector = runtime::sel("valueWithCGAffineTransform:");
    match runtime::imp_for(value_class, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Class, Sel, Transform) -> Id = unsafe { std::mem::transmute(implementation) };
            function(value_class, selector, transform)
        }
        None => 0,
    }
}

fn transform_from_value(value: Id) -> Option<Transform> {
    if value == 0 || !runtime::responds(value, "CGAffineTransformValue") {
        return None;
    }
    let selector = runtime::sel("CGAffineTransformValue");
    let implementation = runtime::imp_for(value, selector)?;
    let function: extern "C" fn(Id, Sel) -> Transform = unsafe { std::mem::transmute(implementation) };
    Some(function(value, selector))
}

fn is_system_font_name(name: &str) -> bool {
    name == SYSTEM_FONT || name == BOLD_FONT || name == ITALIC_FONT || name.starts_with(".HelveticaNeueInterface")
}

/// The available font of `name`'s family whose bold and italic are the ones `traits` ask for.
fn family_font_with_traits(name: &str, traits: u32) -> Option<String> {
    let family = name.split('-').next().unwrap_or(name);
    let wanted = traits & (SYMBOLIC_TRAIT_BOLD | SYMBOLIC_TRAIT_ITALIC);
    all_available_fonts()
        .into_iter()
        .map(|(candidate, _)| candidate)
        .filter(|candidate| {
            candidate.split('-').next() == Some(family) && inferred_symbolic_traits(candidate) == wanted
        })
        // The shortest is the plain face, not a condensed or light variation of it.
        .min_by_key(|candidate| (candidate.len(), candidate.clone()))
}

fn inferred_symbolic_traits(name: &str) -> u32 {
    let mut traits = 0u32;
    if name.contains("Italic") || name.contains("Oblique") {
        traits |= SYMBOLIC_TRAIT_ITALIC;
    }
    if name.contains("Bold")
        || name.contains("MediumP4")
        || name.contains("Semibold")
        || name.contains("Heavy")
        || name.contains("Black")
    {
        traits |= SYMBOLIC_TRAIT_BOLD;
    }
    traits
}
