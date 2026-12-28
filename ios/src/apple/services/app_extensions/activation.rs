//! Whether an extension takes what is shared: its `NSExtensionActivationRule`.
//!
//! Used by `sheet_activities`. Uses `hand_off` (the things an item holds), `item_providers`,
//! `services::file_kinds` and `NSPredicate`.
//!
//! A rule is a predicate over `extensionItems`, or a dictionary of how many of each sort it takes. Apple's public
//! documentation names the keys; how it judges mixed things is our reading of it.
//!
//! Main parts, in order: the things' kinds, the dictionary rule, and the predicate rule.

use super::hand_off::things;
use crate::apple::core_data::plist::Value;
use crate::apple::core_data::{collections, string};
use crate::apple::services::file_kinds::{is_under, kind_of_name};
use crate::apple::services::item_providers::kinds_of;
use crate::apple_objects::runtime::{self, Id};

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Text,
    Link,
    Picture,
    Film,
    File,
}

fn is_kind(object: Id, class: &str) -> bool {
    runtime::is_kind_of(object, runtime::class_named(class))
}

/// The type identifiers a shared thing would offer.
fn kinds(thing: Id) -> Vec<String> {
    let named = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
    if is_kind(thing, "NSItemProvider") {
        kinds_of(thing)
    } else if string::is_string(thing) || is_kind(thing, "NSAttributedString") {
        named(&["public.utf8-plain-text"])
    } else if is_kind(thing, "NSURL") {
        if runtime::send(thing, "isFileURL", &[]) & 0xFF == 0 {
            return named(&["public.url"]);
        }
        let path = runtime::send(thing, "path", &[]);
        vec![kind_of_name(&string::get(path)), "public.file-url".to_string()]
    } else if is_kind(thing, "UIImage") {
        named(&["public.png"])
    } else {
        named(&["public.data"])
    }
}

fn sort(kinds: &[String]) -> Sort {
    let any = |parent: &str| kinds.iter().any(|kind| is_under(kind, parent));
    if any("public.image") {
        Sort::Picture
    } else if any("public.movie") {
        Sort::Film
    } else if any("public.file-url") {
        Sort::File
    } else if any("public.url") {
        Sort::Link
    } else if any("public.text") {
        Sort::Text
    } else {
        Sort::File
    }
}

pub(super) fn accepts(rule: Option<&Value>, items: &[Id]) -> bool {
    let offered: Vec<Vec<String>> = things(items).into_iter().map(kinds).collect();
    if offered.is_empty() {
        return false;
    }
    match rule {
        Some(Value::String(format)) => format.trim() == "TRUEPREDICATE" || by_predicate(format, &offered),
        Some(counts @ Value::Dict(_)) => by_counts(counts, &offered),
        _ => false,
    }
}

/// A count a rule allows; a plain "yes" means one.
fn most(rule: &Value, key: &str) -> Option<usize> {
    match rule.get(key)? {
        Value::Bool(yes) => yes.then_some(1),
        Value::Integer(number) => usize::try_from(*number).ok(),
        Value::Unsigned(number) => usize::try_from(*number).ok(),
        _ => None,
    }
}

fn by_counts(rule: &Value, offered: &[Vec<String>]) -> bool {
    let sorts: Vec<Sort> = offered.iter().map(|kinds| sort(kinds)).collect();
    let many = |wanted: Sort| sorts.iter().filter(|&&sort| sort == wanted).count();
    let any_attachment = most(rule, "NSExtensionActivationSupportsAttachmentsWithMaxCount");
    let file = most(rule, "NSExtensionActivationSupportsFileWithMaxCount");
    let link = most(rule, "NSExtensionActivationSupportsWebURLWithMaxCount")
        .or_else(|| most(rule, "NSExtensionActivationSupportsWebPageWithMaxCount"));
    let allowed = [
        (Sort::Link, link),
        (
            Sort::Picture,
            most(rule, "NSExtensionActivationSupportsImageWithMaxCount").or(file),
        ),
        (
            Sort::Film,
            most(rule, "NSExtensionActivationSupportsMovieWithMaxCount").or(file),
        ),
        (Sort::File, file),
    ];
    let mut taken = 0;
    for (sort, limit) in allowed {
        let count = many(sort);
        if count == 0 {
            continue;
        }
        if count > limit.or(any_attachment).unwrap_or(0) {
            return false;
        }
        taken += count;
    }
    let least = most(rule, "NSExtensionActivationSupportsAttachmentsWithMinCount").unwrap_or(0);
    if any_attachment.is_some_and(|limit| sorts.len() > limit) || sorts.len() < least {
        return false;
    }
    let takes_text = matches!(rule.get("NSExtensionActivationSupportsText"), Some(Value::Bool(true)));
    taken > 0 || (many(Sort::Text) > 0 && (takes_text || any_attachment.is_some()))
}

fn dictionary(key: &str, value: Id) -> Id {
    let made = collections::dictionary_from(&[(string::hand_out(key), value)]);
    crate::apple::shared::counted::autorelease(made)
}

/// The rule's predicate over `extensionItems`, each with `attachments` and their `registeredTypeIdentifiers`.
fn by_predicate(format: &str, offered: &[Vec<String>]) -> bool {
    let attachments: Vec<Id> = offered
        .iter()
        .map(|kinds| {
            let kinds: Vec<Id> = kinds.iter().map(|kind| string::hand_out(kind)).collect();
            dictionary("registeredTypeIdentifiers", collections::array_autoreleased(&kinds))
        })
        .collect();
    let item = dictionary("attachments", collections::array_autoreleased(&attachments));
    let root = dictionary("extensionItems", collections::array_autoreleased(&[item]));
    let predicate = runtime::send(
        runtime::class_named("NSPredicate"),
        "predicateWithFormat:argumentArray:",
        &[string::hand_out(format), collections::array_autoreleased(&[])],
    );
    predicate != 0 && runtime::send(predicate, "evaluateWithObject:", &[root]) & 0xFF != 0
}
