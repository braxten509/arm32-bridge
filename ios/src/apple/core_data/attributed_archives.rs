//! Keeps attributed strings in archives and reads them back, also from Interface Builder's files.
//!
//! Used by `super::attributed`, whose methods these are. Uses `super::{attributed_runs, collections, packed_integers}`.
//!
//! Main parts, in order: writing, reading, and the attributes with their places.

use super::attributed::{runs_of, store};
use super::attributed_runs::{pairs_from_dictionary, save_runs, AttributeRun};
use super::{collections, packed_integers, string};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) extern "C" fn encode_with_coder(this: Id, _: Sel, coder: Id) {
    let put = |key, value| runtime::send(coder, "encodeObject:forKey:", &[value, string::make(key)]);
    put("NSString", runtime::send(this, "string", &[]));
    let runs = runs_of(this);
    let dictionaries: Vec<_> = runs
        .iter()
        .map(|run| {
            let entries: Vec<_> = run
                .attributes
                .iter()
                .map(|(key, value)| (string::make(key), *value))
                .collect();
            collections::dictionary_from(&entries)
        })
        .collect();
    match dictionaries.as_slice() {
        [] => {}
        [attributes] => {
            put("NSAttributes", *attributes);
        }
        _ => {
            put("NSAttributes", collections::array_from(&dictionaries));
            packed_integers::encode(
                coder,
                "NSAttributeInfo",
                runs.iter().enumerate().flat_map(|(index, run)| [run.length, index]),
            );
        }
    }
}

/// Restores all UTF-16 runs and accepts older nibs without run lengths.
pub(super) extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let text = runtime::send(
        coder,
        "decodeObjectOfClass:forKey:",
        &[runtime::class_named("NSString"), string::make("NSString")],
    );
    let mut attributes = decode_attributes(coder);
    if runtime::send(coder, "containsValueForKey:", &[string::make("NSAttributeInfo")]) & 0xff != 0 {
        let plain = string::get(text);
        let Some(runs) = decode_attribute_runs(coder, attributes, plain.encode_utf16().count()) else {
            return 0;
        };
        save_runs(this, &plain, runs);
        return this;
    }
    if attributes != 0 && !runtime::responds(attributes, "objectForKey:") {
        attributes = if runtime::responds(attributes, "objectAtIndex:") && runtime::send(attributes, "count", &[]) > 0 {
            runtime::send(attributes, "objectAtIndex:", &[0])
        } else {
            0
        };
    }
    store(this, text, attributes);
    this
}

fn decode_attributes(coder: Id) -> Id {
    let key = string::make("NSAttributes");
    if !runtime::responds(coder, "requiresSecureCoding")
        || runtime::send(coder, "requiresSecureCoding", &[]) & 0xff == 0
    {
        return runtime::send(coder, "decodeObjectForKey:", &[key]);
    }
    let allowed = runtime::send(coder, "allowedClasses", &[]);
    let mut classes = collections::array_items(runtime::send(allowed, "allObjects", &[]));
    classes.extend(
        [
            "NSArray",
            "NSDictionary",
            "NSString",
            "NSNumber",
            "NSData",
            "NSURL",
            "NSAdaptiveImageGlyph",
        ]
        .map(runtime::class_named),
    );
    let allowed = runtime::send(
        runtime::class_named("NSSet"),
        "setWithArray:",
        &[collections::array_from(&classes)],
    );
    runtime::send(coder, "decodeObjectOfClasses:forKey:", &[allowed, key])
}

fn decode_attribute_runs(coder: Id, attributes: Id, mut remaining: usize) -> Option<Vec<AttributeRun>> {
    let pairs = packed_integers::decode(coder, "NSAttributeInfo")?;
    let dictionaries = collections::array_items(attributes);
    let mut runs = Vec::new();
    for pair in pairs.chunks_exact(2) {
        let [length, index] = [pair[0], pair[1]];
        let &dictionary = dictionaries
            .get(index)
            .filter(|&&value| collections::is_dictionary(value))?;
        if length == 0 {
            return None;
        }
        remaining = remaining.checked_sub(length)?;
        runs.push(AttributeRun {
            length,
            attributes: pairs_from_dictionary(dictionary),
        });
    }
    (remaining == 0 && pairs.len() % 2 == 0).then_some(runs)
}
