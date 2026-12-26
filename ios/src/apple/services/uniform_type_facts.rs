//! CoreServices `UTType` questions: sameness, declared and dynamic types, descriptions, and all tags.
//!
//! Used by `crate::apple::register` and `super::file_types`. Uses the tables of
//! `super::{file_types, uniform_types}` and `crate::apple::core_data::{collections, string}`.
//!
//! Main parts, in order: `register` and the C functions.

use super::file_types::{is_under, known_type};
use super::uniform_types::{identifier_for_tag, tags_of, TYPES};
use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const DYNAMIC_START: &str = "dyn.";
/// Registers the functions.
pub fn register(registry: &mut Registry) {
    registry.function("UTTypeEqual", equal as usize);
    registry.function("UTTypeConformsTo", conforms_to as usize);
    registry.function("UTTypeIsDynamic", is_dynamic as usize);
    registry.function("UTTypeIsDeclared", is_declared as usize);
    registry.function("UTTypeCopyDescription", description as usize);
    registry.function("UTTypeCreateAllIdentifiersForTag", all_identifiers as usize);
    registry.function("UTTypeCopyAllTagsWithClass", all_tags as usize);
}

extern "C" fn equal(first: Id, second: Id) -> bool {
    first == second || (first != 0 && second != 0 && string::get(first).eq_ignore_ascii_case(&string::get(second)))
}

extern "C" fn conforms_to(identifier: Id, parent: Id) -> bool {
    identifier != 0 && parent != 0 && is_under(&string::get(identifier), &string::get(parent))
}

extern "C" fn is_dynamic(identifier: Id) -> bool {
    identifier != 0 && string::get(identifier).starts_with(DYNAMIC_START)
}

extern "C" fn is_declared(identifier: Id) -> bool {
    if identifier == 0 {
        return false;
    }
    let wanted = string::get(identifier);
    known_type(&wanted).is_some() || TYPES.iter().any(|kind| kind.identifier.eq_ignore_ascii_case(&wanted))
}

extern "C" fn description(identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    known_type(&string::get(identifier)).map_or(0, |known| string::make(known.words))
}

/// Every declared type with the tag, or the one made up for an unknown tag.
pub(super) extern "C" fn all_identifiers(class: Id, tag: Id, conforming_to: Id) -> Id {
    if class == 0 || tag == 0 {
        return 0;
    }
    let (class_text, wanted) = (string::get(class), string::get(tag));
    let mut found: Vec<Id> = TYPES
        .iter()
        .filter(|kind| {
            tags_of(kind, &class_text)
                .iter()
                .any(|known| known.eq_ignore_ascii_case(&wanted))
        })
        .map(|kind| string::make(kind.identifier))
        .collect();
    if found.is_empty() {
        found.extend(Some(identifier_for_tag(class, tag, conforming_to)).filter(|&made| made != 0));
    }
    collections::array_from(&found)
}

pub(super) extern "C" fn all_tags(identifier: Id, class: Id) -> Id {
    if identifier == 0 || class == 0 {
        return 0;
    }
    let (wanted, class) = (string::get(identifier), string::get(class));
    let kind = TYPES.iter().find(|kind| kind.identifier.eq_ignore_ascii_case(&wanted));
    let tags: Vec<Id> = kind
        .map_or(&[][..], |kind| tags_of(kind, &class))
        .iter()
        .map(|tag| string::make(tag))
        .collect();
    if tags.is_empty() {
        0
    } else {
        collections::array_from(&tags)
    }
}
