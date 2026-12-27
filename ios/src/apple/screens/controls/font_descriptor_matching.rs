//! Attribute dictionary helpers, query matching, and transform boxing for `UIFontDescriptor`.
//!
//! Used by `super::{font_descriptor, font_descriptor_traits}` to read, merge, query, and match descriptor
//! attribute dictionaries. Uses `core_data::{collections, string}`, `graphics::geometry`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: attribute dictionary lookups and mutations, descriptor query matching, and
//! `CGAffineTransform` boxing.

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Transform;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const ATTRIBUTE_SIZE: &str = "NSFontSizeAttribute";
const ATTRIBUTE_TRAITS: &str = "NSCTFontTraitsAttribute";
const TRAIT_SYMBOLIC: &str = "NSCTFontSymbolicTrait";

pub(super) fn dictionary_pairs_safe(dictionary: Id) -> Vec<(Id, Id)> {
    if dictionary != 0 && collections::is_dictionary(dictionary) {
        collections::dictionary_pairs(dictionary)
    } else {
        Vec::new()
    }
}

pub(super) fn lookup_attribute(dictionary: Id, wanted_key: &str) -> Id {
    for (key, value) in dictionary_pairs_safe(dictionary) {
        if string::is_string(key) && string::get(key) == wanted_key {
            return value;
        }
    }
    0
}

pub(super) fn attribute_string(dictionary: Id, wanted_key: &str) -> Option<String> {
    let value = lookup_attribute(dictionary, wanted_key);
    (value != 0 && string::is_string(value)).then(|| string::get(value))
}

pub(super) fn attribute_float(dictionary: Id, wanted_key: &str) -> Option<f64> {
    let value = lookup_attribute(dictionary, wanted_key);
    if value == 0 || !runtime::responds(value, "doubleValue") {
        return None;
    }
    let selector = runtime::sel("doubleValue");
    let implementation = runtime::imp_for(value, selector)?;
    let function: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
    Some(function(value, selector))
}

pub(super) fn symbolic_traits_from_attributes(attributes: Id) -> u32 {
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

pub(super) fn merge_attribute_pairs(base: Id, additions: Id) -> Vec<(Id, Id)> {
    let mut entries = dictionary_pairs_safe(base);
    for (key, value) in dictionary_pairs_safe(additions) {
        upsert_pair(&mut entries, key, value);
    }
    entries
}

pub(super) fn upsert_pair(entries: &mut Vec<(Id, Id)>, new_key: Id, new_value: Id) {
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

pub(super) fn remove_attribute_key(entries: &mut Vec<(Id, Id)>, key_name: &str) {
    entries.retain(|(key, _)| !(string::is_string(*key) && string::get(*key) == key_name));
}

pub(super) fn mandatory_key_names(mandatory: Id) -> Option<Vec<String>> {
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

pub(super) fn attributes_match_query(candidate: Id, query: Id, required_keys: Option<&[String]>) -> bool {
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

pub(super) fn value_with_transform(transform: Transform) -> Id {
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

pub(super) fn transform_from_value(value: Id) -> Option<Transform> {
    if value == 0 || !runtime::responds(value, "CGAffineTransformValue") {
        return None;
    }
    let selector = runtime::sel("CGAffineTransformValue");
    let implementation = runtime::imp_for(value, selector)?;
    let function: extern "C" fn(Id, Sel) -> Transform = unsafe { std::mem::transmute(implementation) };
    Some(function(value, selector))
}
