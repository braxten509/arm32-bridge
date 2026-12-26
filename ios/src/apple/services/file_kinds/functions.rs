//! The older C calls about kinds of file, which name kinds by text.
//!
//! Used by `super::register`.
//! Uses `super`'s list, `super::made_up`, and `crate::apple::core_data::{collections, string}`.
//!
//! Main parts, in order: `register`, from a tag to kinds, from a kind to its tags, and facts about one kind.

use super::{best_with_tag, find, is_of_game, is_under, made_up, with_tag, ENDING_CLASS, MIME_CLASS};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

pub(super) fn register(registry: &mut Registry) {
    registry.function("UTTypeCreatePreferredIdentifierForTag", identifier_for_tag as usize);
    registry.function("UTTypeCreateAllIdentifiersForTag", all_identifiers as usize);
    registry.function("UTTypeCopyPreferredTagWithClass", tag_for_identifier as usize);
    registry.function("UTTypeCopyAllTagsWithClass", all_tags as usize);
    registry.function("UTTypeEqual", equal as usize);
    registry.function("UTTypeConformsTo", conforms_to as usize);
    registry.function("UTTypeIsDynamic", is_dynamic as usize);
    registry.function("UTTypeIsDeclared", is_declared as usize);
    registry.function("UTTypeCopyDescription", description as usize);
    registry.function("UTTypeCopyDeclaration", declaration as usize);
    registry.function("UTTypeCopyDeclaringBundleURL", declaring_bundle as usize);
}

// ----- From a tag to kinds -----

extern "C" fn identifier_for_tag(class: Id, tag: Id, parent: Id) -> Id {
    if class == 0 || tag == 0 {
        return 0;
    }
    let (class, tag) = (string::get(class), string::get(tag));
    let parent = (parent != 0).then(|| string::get(parent));
    let made_up = || made_up::identifier(&class, &tag, parent.as_deref());
    string::make(&best_with_tag(&class, &tag, parent.as_deref()).unwrap_or_else(made_up))
}

/// Every kind with the tag, or the one made up for an unknown tag.
extern "C" fn all_identifiers(class: Id, tag: Id, parent: Id) -> Id {
    if class == 0 || tag == 0 {
        return 0;
    }
    let above = (parent != 0).then(|| string::get(parent));
    let mut found: Vec<Id> = with_tag(&string::get(class), &string::get(tag))
        .filter(|kind| above.as_deref().is_none_or(|above| is_under(kind.identifier, above)))
        .map(|kind| string::hand_out(kind.identifier))
        .collect();
    if found.is_empty() {
        found.push(counted::autorelease(identifier_for_tag(class, tag, parent)));
    }
    collections::array_from(&found)
}

// ----- From a kind to its tags -----

/// A kind's tags of one class, best first.
pub(super) fn tags_of(identifier: &str, class: &str) -> Vec<String> {
    match find(identifier) {
        Some(kind) => kind.tags(class).iter().map(|tag| tag.to_string()).collect(),
        None => made_up::tag_of(identifier)
            .into_iter()
            .filter(|(own, _)| own == class)
            .map(|(_, tag)| tag)
            .collect(),
    }
}

extern "C" fn tag_for_identifier(identifier: Id, class: Id) -> Id {
    if identifier == 0 || class == 0 {
        return 0;
    }
    let tags = tags_of(&string::get(identifier), &string::get(class));
    tags.first().map_or(0, |tag| string::make(tag))
}

extern "C" fn all_tags(identifier: Id, class: Id) -> Id {
    if identifier == 0 || class == 0 {
        return 0;
    }
    match text_list(tags_of(&string::get(identifier), &string::get(class))) {
        list if list.is_empty() => 0,
        list => collections::array_from(&list),
    }
}

fn text_list(texts: Vec<String>) -> Vec<Id> {
    texts.iter().map(|text| string::hand_out(text)).collect()
}

// ----- Facts about one kind -----

extern "C" fn equal(first: Id, second: Id) -> bool {
    first == second || (first != 0 && second != 0 && string::get(first).eq_ignore_ascii_case(&string::get(second)))
}

extern "C" fn conforms_to(identifier: Id, parent: Id) -> bool {
    identifier != 0 && parent != 0 && is_under(&string::get(identifier), &string::get(parent))
}

extern "C" fn is_dynamic(identifier: Id) -> bool {
    identifier != 0 && made_up::is_made_up(&string::get(identifier))
}

extern "C" fn is_declared(identifier: Id) -> bool {
    identifier != 0 && find(&string::get(identifier)).is_some()
}

extern "C" fn description(identifier: Id) -> Id {
    let kind = (identifier != 0).then(|| find(&string::get(identifier))).flatten();
    kind.filter(|kind| !kind.words.is_empty())
        .map_or(0, |kind| string::make(kind.words))
}

/// What the program that brought a kind says about it.
extern "C" fn declaration(identifier: Id) -> Id {
    let Some(kind) = (identifier != 0).then(|| find(&string::get(identifier))).flatten() else {
        return 0;
    };
    let list = |texts: &[&str]| {
        let texts: Vec<Id> = texts.iter().map(|text| string::hand_out(text)).collect();
        counted::autorelease(collections::array_from(&texts))
    };
    let mut tags = Vec::new();
    for class in [ENDING_CLASS, MIME_CLASS] {
        if !kind.tags(class).is_empty() {
            tags.push((string::hand_out(class), list(kind.tags(class))));
        }
    }
    let mut pairs = vec![(string::hand_out("UTTypeIdentifier"), string::hand_out(kind.identifier))];
    for (key, text) in [("UTTypeDescription", kind.words), ("UTTypeReferenceURL", kind.address)] {
        if !text.is_empty() {
            pairs.push((string::hand_out(key), string::hand_out(text)));
        }
    }
    if !kind.parents.is_empty() {
        pairs.push((string::hand_out("UTTypeConformsTo"), list(&kind.parents)));
    }
    if !tags.is_empty() {
        let tags = counted::autorelease(collections::dictionary_from(&tags));
        pairs.push((string::hand_out("UTTypeTagSpecification"), tags));
    }
    collections::dictionary_from(&pairs)
}

/// The app's own folder for a kind the game brings, else the phone's list of kinds.
extern "C" fn declaring_bundle(identifier: Id) -> Id {
    let Some(kind) = (identifier != 0).then(|| find(&string::get(identifier))).flatten() else {
        return 0;
    };
    if is_of_game(kind.identifier) {
        let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
        return counted::retain(runtime::send(bundle, "bundleURL", &[]));
    }
    let path = string::hand_out("/System/Library/CoreServices/CoreTypes.bundle");
    counted::retain(runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[path],
    ))
}
