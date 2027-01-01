//! CoreText `CTFontDescriptor` creation, matching, and attribute query C APIs.
//!
//! Used by `core_text::register`, `core_text::font`, `core_text::font_tables`, and
//! `core_text::font_manager` to create, copy, match, and inspect `CTFontDescriptorRef` objects.
//!
//! Uses `super::constants`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::drawing`, `crate::apple::shared::counted`, `crate::apple_system::mach`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: matching constants, `DescriptorState` type, `register()`, sibling
//! descriptor helpers, private matching utilities, and all 12 `CTFontDescriptor*` C entry points.

use std::collections::HashSet;
use std::sync::OnceLock;

use super::constants::{
    KEY_FEATURE_SELECTOR_ID, KEY_FEATURE_TYPE_ID, KEY_FONT_FAMILY_NAME, KEY_FONT_FEATURE_SETTINGS, KEY_FONT_NAME,
    KEY_FONT_SIZE, KEY_FONT_STYLE_NAME, KEY_FONT_TRAITS, KEY_FONT_VARIATION, KEY_MATCHING_DESCRIPTORS,
    KEY_MATCHING_PERCENTAGE, KEY_MATCHING_RESULT, KEY_MATCHING_SOURCE,
};
use super::font_faces::{traits_dictionary, traits_of_face};
use super::font_names::{names_of, style_of_name};
use super::{
    define_counted_class, dictionary_entry, dictionary_string, make_counted_object, object_state, retained_copy,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{
    all_available_fonts, families, font_family_of, name_record, names_in, LoadedFace,
};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

const MATCHING_DID_BEGIN: u32 = 0;
const MATCHING_DID_FINISH: u32 = 1;
const MATCHING_DID_MATCH: u32 = 6;

type ProgressBlockInvoke = extern "C" fn(*const BlockHeader, u32, Id) -> u8;

/// Backing storage for `CTFontDescriptorRef`.
pub(super) struct DescriptorState {
    pub(super) attributes: Id,
}

impl Drop for DescriptorState {
    fn drop(&mut self) {
        if self.attributes != 0 {
            counted::release(self.attributes);
        }
    }
}

static DESCRIPTOR_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

/// Registers all 12 `CTFontDescriptor*` C functions.
pub(super) fn register(registry: &mut Registry) {
    ensure_descriptor_class();
    for (name, function) in [
        ("CTFontDescriptorGetTypeID", descriptor_get_type_id as usize),
        (
            "CTFontDescriptorCreateWithNameAndSize",
            descriptor_create_with_name_and_size as usize,
        ),
        (
            "CTFontDescriptorCreateWithAttributes",
            descriptor_create_with_attributes as usize,
        ),
        (
            "CTFontDescriptorCreateCopyWithAttributes",
            descriptor_create_copy_with_attributes as usize,
        ),
        (
            "CTFontDescriptorCreateCopyWithVariation",
            descriptor_create_copy_with_variation as usize,
        ),
        (
            "CTFontDescriptorCreateCopyWithFeature",
            descriptor_create_copy_with_feature as usize,
        ),
        (
            "CTFontDescriptorCreateMatchingFontDescriptors",
            descriptor_create_matching_descriptors as usize,
        ),
        (
            "CTFontDescriptorCreateMatchingFontDescriptor",
            descriptor_create_matching_descriptor as usize,
        ),
        (
            "CTFontDescriptorMatchFontDescriptorsWithProgressHandler",
            descriptor_match_with_progress as usize,
        ),
        ("CTFontDescriptorCopyAttributes", descriptor_copy_attributes as usize),
        ("CTFontDescriptorCopyAttribute", descriptor_copy_attribute as usize),
        (
            "CTFontDescriptorCopyLocalizedAttribute",
            descriptor_copy_localized_attribute as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

/// Creates a new `CTFontDescriptorRef` populated with `(key, value)` pairs.
pub(super) fn make_descriptor_from_pairs(pairs: &[(Id, Id)]) -> Id {
    // The new dictionary's one reference is the descriptor's, which gives it up as it ends.
    let dictionary = collections::dictionary_from(pairs);
    let (class, _) = ensure_descriptor_class();
    make_counted_object(class, DescriptorState { attributes: dictionary })
}

/// Returns the backing `DescriptorState` of `descriptor`, if valid.
pub(super) fn descriptor_state(descriptor: Id) -> Option<&'static DescriptorState> {
    let (class, _) = ensure_descriptor_class();
    object_state::<DescriptorState>(descriptor, class)
}

/// Returns the attributes dictionary of a `CTFontDescriptorRef` or `UIFontDescriptor`.
pub(crate) fn descriptor_attributes(descriptor: Id) -> Option<Id> {
    if let Some(state) = descriptor_state(descriptor) {
        return Some(state.attributes);
    }
    if descriptor != 0 && runtime::responds(descriptor, "fontAttributes") {
        let attributes = runtime::send(descriptor, "fontAttributes", &[]);
        if attributes != 0 {
            return Some(attributes);
        }
    }
    None
}

/// Returns a fresh snapshot of all attributes in `descriptor` as `(key, value)` pairs.
pub(super) fn descriptor_pairs(descriptor: Id) -> Vec<(Id, Id)> {
    descriptor_attributes(descriptor)
        .map(collections::dictionary_pairs)
        .unwrap_or_default()
}

fn available_descriptor(name: &str, family: &str, loaded: Option<LoadedFace>) -> Id {
    let traits = traits_of_face(name, loaded);
    let style = match loaded {
        Some(face) => names_of(name, Some(face))
            .map(|names| names.style)
            .or_else(|| name_record(face, 17).or_else(|| name_record(face, 2)))
            .unwrap_or_else(|| "Regular".to_string()),
        None => style_of_name(name),
    };
    let traits_table = counted::autorelease(traits_dictionary(name, traits, loaded));
    make_descriptor_from_pairs(&[
        (string::hand_out(KEY_FONT_NAME), string::hand_out(name)),
        (string::hand_out(KEY_FONT_FAMILY_NAME), string::hand_out(family)),
        (string::hand_out(KEY_FONT_STYLE_NAME), string::hand_out(&style)),
        (string::hand_out(KEY_FONT_TRAITS), traits_table),
    ])
}

fn required_key_list(mandatory: Id) -> Option<Vec<String>> {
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

fn wanted_query_string(attributes: Id, required: &Option<Vec<String>>, key: &str) -> Option<String> {
    if let Some(required) = required {
        if !required.iter().any(|entry| entry == key) {
            return None;
        }
    }
    dictionary_string(attributes, key)
}

/// Builds descriptors for registered, bundle, and Apple system fonts matching `query` (filtering before building).
fn matching_descriptors(query: Id, mandatory: Id) -> Vec<Id> {
    let required = required_key_list(mandatory);
    let query_attributes = descriptor_state(query).map_or(0, |state| state.attributes);
    let wanted_name = wanted_query_string(query_attributes, &required, KEY_FONT_NAME);
    let wanted_family = wanted_query_string(query_attributes, &required, KEY_FONT_FAMILY_NAME);
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    let mut consider = |name: &str, family: &str, loaded: Option<LoadedFace>| {
        if let Some(ref target) = wanted_name {
            if !name.eq_ignore_ascii_case(target) {
                return;
            }
        }
        if let Some(ref target) = wanted_family {
            if !family.eq_ignore_ascii_case(target) {
                return;
            }
        }
        let candidate = available_descriptor(name, family, loaded);
        if query == 0 || descriptor_matches_query(candidate, query, mandatory) {
            results.push(candidate);
        } else {
            counted::release(candidate);
        }
    };
    for (name, loaded) in all_available_fonts() {
        if seen.insert(name.clone()) {
            let family = font_family_of(&name);
            consider(&name, &family, Some(loaded));
        }
    }
    for family in families() {
        if let Some(ref target) = wanted_family {
            if !family.eq_ignore_ascii_case(target) {
                continue;
            }
        }
        for name in names_in(family) {
            if seen.insert(name.to_string()) {
                consider(name, family, None);
            }
        }
    }
    results
}

/// Builds descriptors for every currently registered, bundle, and Apple system font.
pub(super) fn available_descriptors() -> Vec<Id> {
    matching_descriptors(0, 0)
}

fn ensure_descriptor_class() -> (Class, usize) {
    *DESCRIPTOR_CLASS.get_or_init(|| define_counted_class("CTFontDescriptor"))
}

fn copy_dictionary_pairs(dictionary: Id) -> Id {
    let pairs = if dictionary != 0 && collections::is_dictionary(dictionary) {
        collections::dictionary_pairs(dictionary)
    } else {
        Vec::new()
    };
    collections::dictionary_from(&pairs)
}

fn merged_pairs(base: Id, additions: Id) -> Vec<(Id, Id)> {
    let mut entries = if base != 0 && collections::is_dictionary(base) {
        collections::dictionary_pairs(base)
    } else {
        Vec::new()
    };
    if additions != 0 && collections::is_dictionary(additions) {
        for (new_key, new_value) in collections::dictionary_pairs(additions) {
            let new_key_name = string::is_string(new_key).then(|| string::get(new_key));
            if let Some(position) = entries.iter().position(|(existing_key, _)| {
                if let Some(ref target_name) = new_key_name {
                    string::is_string(*existing_key) && string::get(*existing_key) == *target_name
                } else {
                    *existing_key == new_key
                }
            }) {
                entries[position] = (new_key, new_value);
            } else {
                entries.push((new_key, new_value));
            }
        }
    }
    entries
}

fn descriptor_matches_query(candidate: Id, query: Id, mandatory: Id) -> bool {
    let Some(query_state) = descriptor_state(query) else {
        return true;
    };
    let Some(candidate_state) = descriptor_state(candidate) else {
        return false;
    };
    let required_keys = required_key_list(mandatory);

    for (key, wanted) in collections::dictionary_pairs(query_state.attributes) {
        if !string::is_string(key) {
            continue;
        }
        let key_name = string::get(key);
        if let Some(ref required) = required_keys {
            if !required.contains(&key_name) {
                continue;
            }
        }
        if key_name == KEY_FONT_SIZE {
            continue;
        }
        let actual = dictionary_entry(candidate_state.attributes, &key_name);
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

extern "C" fn descriptor_get_type_id() -> usize {
    ensure_descriptor_class().1
}

extern "C" fn descriptor_create_with_name_and_size(name: Id, size: f64) -> Id {
    let mut pairs = Vec::new();
    if name != 0 && string::is_string(name) {
        pairs.push((string::hand_out(KEY_FONT_NAME), name));
    }
    if size > 0.0 {
        pairs.push((string::hand_out(KEY_FONT_SIZE), collections::number_float(size)));
    }
    make_descriptor_from_pairs(&pairs)
}

extern "C" fn descriptor_create_with_attributes(attributes: Id) -> Id {
    let (class, _) = ensure_descriptor_class();
    let copied = copy_dictionary_pairs(attributes);
    make_counted_object(class, DescriptorState { attributes: copied })
}

extern "C" fn descriptor_create_copy_with_attributes(original: Id, attributes: Id) -> Id {
    let base = descriptor_attributes(original).unwrap_or(0);
    let pairs = merged_pairs(base, attributes);
    make_descriptor_from_pairs(&pairs)
}

extern "C" fn descriptor_create_copy_with_variation(original: Id, identifier: Id, value: f64) -> Id {
    let base = descriptor_attributes(original).unwrap_or(0);
    let existing_variation = dictionary_entry(base, KEY_FONT_VARIATION);
    let mut variation_pairs = if existing_variation != 0 && collections::is_dictionary(existing_variation) {
        collections::dictionary_pairs(existing_variation)
    } else {
        Vec::new()
    };
    if identifier != 0 {
        variation_pairs.push((identifier, collections::number_float(value)));
    }
    let variation_dictionary = counted::autorelease(collections::dictionary_from(&variation_pairs));
    let addition = collections::dictionary_from(&[(string::hand_out(KEY_FONT_VARIATION), variation_dictionary)]);
    let pairs = merged_pairs(base, addition);
    make_descriptor_from_pairs(&pairs)
}

extern "C" fn descriptor_create_copy_with_feature(original: Id, feature_type: Id, feature_selector: Id) -> Id {
    let base = descriptor_attributes(original).unwrap_or(0);
    let existing = dictionary_entry(base, KEY_FONT_FEATURE_SETTINGS);
    let mut settings = if existing != 0 && collections::is_array(existing) {
        collections::array_items(existing)
    } else {
        Vec::new()
    };
    if feature_type != 0 && feature_selector != 0 {
        let entry = collections::dictionary_from(&[
            (string::hand_out(KEY_FEATURE_TYPE_ID), feature_type),
            (string::hand_out(KEY_FEATURE_SELECTOR_ID), feature_selector),
        ]);
        settings.push(counted::autorelease(entry));
    }
    let settings_array = collections::array_autoreleased(&settings);
    let addition = collections::dictionary_from(&[(string::hand_out(KEY_FONT_FEATURE_SETTINGS), settings_array)]);
    let pairs = merged_pairs(base, addition);
    make_descriptor_from_pairs(&pairs)
}

extern "C" fn descriptor_create_matching_descriptors(descriptor: Id, mandatory: Id) -> Id {
    let mut matched = matching_descriptors(descriptor, mandatory);
    if matched.is_empty() && descriptor != 0 {
        if let Some(name) = dictionary_string(descriptor_attributes(descriptor).unwrap_or(0), KEY_FONT_NAME) {
            matched.push(make_descriptor_from_pairs(&[(
                string::hand_out(KEY_FONT_NAME),
                string::hand_out(&name),
            )]));
        }
    }
    let array = collections::array_from(&matched);
    for item in matched {
        counted::release(item);
    }
    array
}

extern "C" fn descriptor_create_matching_descriptor(descriptor: Id, mandatory: Id) -> Id {
    let array = descriptor_create_matching_descriptors(descriptor, mandatory);
    let first = collections::array_items(array).into_iter().next().unwrap_or(0);
    let result = retained_copy(first);
    if array != 0 {
        counted::release(array);
    }
    result
}

extern "C" fn descriptor_match_with_progress(
    descriptors: Id,
    mandatory: Id,
    progress_block: *const BlockHeader,
) -> bool {
    let query_list = if descriptors != 0 && collections::is_array(descriptors) {
        collections::array_items(descriptors)
    } else {
        Vec::new()
    };
    let invoke: Option<ProgressBlockInvoke> = if progress_block.is_null() {
        None
    } else {
        let pointer = unsafe { (*progress_block).invoke };
        (pointer != 0).then(|| unsafe { std::mem::transmute(pointer) })
    };
    if let Some(callback) = invoke {
        let info = collections::dictionary_from(&[(
            string::hand_out(KEY_MATCHING_PERCENTAGE),
            collections::number_float(0.0),
        )]);
        if callback(progress_block, MATCHING_DID_BEGIN, info) == 0 {
            return true;
        }
    }
    let total = query_list.len().max(1);
    for (index, &query) in query_list.iter().enumerate() {
        let matches = descriptor_create_matching_descriptors(query, mandatory);
        let first = collections::array_items(matches).into_iter().next().unwrap_or(0);
        if let Some(callback) = invoke {
            let percentage = ((index + 1) as f64 / total as f64) * 100.0;
            let mut pairs = vec![
                (string::hand_out(KEY_MATCHING_SOURCE), query),
                (string::hand_out(KEY_MATCHING_DESCRIPTORS), matches),
                (
                    string::hand_out(KEY_MATCHING_PERCENTAGE),
                    collections::number_float(percentage),
                ),
            ];
            if first != 0 {
                pairs.push((string::hand_out(KEY_MATCHING_RESULT), first));
            }
            let info = collections::dictionary_from(&pairs);
            let keep_going = callback(progress_block, MATCHING_DID_MATCH, info) != 0;
            counted::release(matches);
            if !keep_going {
                return true;
            }
        } else {
            counted::release(matches);
        }
    }
    if let Some(callback) = invoke {
        let info = collections::dictionary_from(&[(
            string::hand_out(KEY_MATCHING_PERCENTAGE),
            collections::number_float(100.0),
        )]);
        let _ = callback(progress_block, MATCHING_DID_FINISH, info);
    }
    true
}

extern "C" fn descriptor_copy_attributes(descriptor: Id) -> Id {
    let Some(attributes) = descriptor_attributes(descriptor) else {
        return collections::dictionary_from(&[]);
    };
    copy_dictionary_pairs(attributes)
}

extern "C" fn descriptor_copy_attribute(descriptor: Id, attribute: Id) -> Id {
    let Some(attributes) = descriptor_attributes(descriptor) else {
        return 0;
    };
    if attribute == 0 || !string::is_string(attribute) {
        return 0;
    }
    let value = dictionary_entry(attributes, &string::get(attribute));
    retained_copy(value)
}

extern "C" fn descriptor_copy_localized_attribute(descriptor: Id, attribute: Id, language: *mut Id) -> Id {
    if !language.is_null() {
        unsafe { *language = retained_copy(string::make("en")) };
    }
    descriptor_copy_attribute(descriptor, attribute)
}
