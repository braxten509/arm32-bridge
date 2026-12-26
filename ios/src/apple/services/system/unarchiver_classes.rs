//! Which class an object in a keyed archive is made of, and whether a careful reader may make it.
//!
//! Used by `super` (the unarchiver) for every object that is not a plain list, text or number. Uses
//! `super::super::{saved_classes, secure_archives}` and the game's own classes.
//!
//! Main parts, in order: `validate_class`, `mapped_class` (names the game gave), the delegate's
//! answer, and `decode_custom`, which makes the object.

use std::sync::Mutex;

use super::{
    entry_object, fail_read, failed, guard, maker_of, named_class, own_class, read_entry, reader_of, ReadFrame, Reader,
    GLOBAL_CLASS_MAP, PLAIN_CLASSES,
};
use crate::apple::core_data::{collections, plist::Value, string};
use crate::apple::shared::counted;
use crate::apple::shared::game_objects::is_game_class;
use crate::apple_objects::runtime::{self, Class, Id};

/// Reports whether a careful reader may make a `class`, and ends the reading if not.
///
/// As on Apple, text, numbers and data are always let through, and a game's class must be one of those
/// asked for. A class of ours inside a list that was asked for is let through where Apple ends the
/// reading: it is safe to make, and the save stays readable.
pub(super) fn validate_class(coder: Id, class: Class) -> bool {
    if !super::super::secure_archives::requires_secure_coding(coder) {
        return true;
    }
    let Some(state) = reader_of(coder) else { return true };
    let (allowed, inside_list) = {
        let reader = guard(state);
        let Some((allowed, open_before)) = reader.allowed_classes.last() else {
            return true;
        };
        (allowed.clone(), reader.open.len() > *open_before)
    };
    let from_game = is_game_class(class);
    let matches = {
        let always = ["NSString", "NSNumber", "NSData"].map(runtime::class_named);
        let runtime = runtime::lock();
        class != 0
            && (inside_list && !from_game
                || allowed
                    .iter()
                    .chain(&always)
                    .any(|&wanted| wanted != 0 && runtime.is_subclass(class, wanted)))
    };
    if !matches || !super::super::secure_archives::supports_secure_coding(class) {
        fail_read(
            coder,
            "The archive contains a class that is not allowed for secure decoding.",
        );
        return false;
    }
    true
}

pub(super) fn mapped_class(state: &Mutex<Reader>, name: &str) -> Class {
    let local = guard(state).class_map.get(name).copied();
    local
        .or_else(|| guard(&GLOBAL_CLASS_MAP).as_ref()?.get(name).copied())
        .unwrap_or(0)
}

fn delegate_class(coder: Id, state: &Mutex<Reader>, name: &str, names: &[String]) -> Class {
    let delegate = guard(state).delegate;
    let selector = "unarchiver:cannotDecodeObjectOfClassName:originalClasses:";
    if !runtime::responds(delegate, selector) {
        return 0;
    }
    let names: Vec<_> = names.iter().map(|name| string::make(name)).collect();
    runtime::send(
        delegate,
        selector,
        &[coder, string::make(name), collections::array_from(&names)],
    )
}

/// Decodes a custom `NSCoding` object using the first known class in its `$classes` chain.
pub(super) fn decode_custom(coder: Id, state: &Mutex<Reader>, number: u64, class: &Value, name: &str) -> Id {
    let secure = super::super::secure_archives::requires_secure_coding(coder);
    let mapped = mapped_class(state, name);
    let swapped = !secure && name == "UIClassSwapper";
    let mut original = String::new();
    let mut names = class_names(class, "$classes");
    if names.is_empty() {
        names.push(name.to_string());
    }
    {
        let mut reader = guard(state);
        reader.made.insert(number, 0);
        reader.frames.push(ReadFrame {
            object: Some(number),
            unkeyed: 0,
        });
        reader.depth += 1;
    }
    let mut maker = None;
    let found = if mapped != 0 {
        mapped
    } else if swapped {
        let named = string::get(entry_object(coder, read_entry(coder, Some("UIClassName".into()))));
        original = string::get(entry_object(
            coder,
            read_entry(coder, Some("UIOriginalClassName".into())),
        ));
        crate::apple::screens::nib::swapped_class([named.as_str(), original.as_str()]).map_or(0, |(_, class)| class)
    } else {
        let primary = named_class(name);
        maker = if secure { None } else { maker_of(name) };
        if primary != 0 || maker.is_some() {
            primary
        } else if let Some(hint) = class_names(class, "$classhints")
            .iter()
            .map(|hint| named_class(hint))
            .find(|&class| class != 0)
        {
            hint
        } else {
            let substitute = delegate_class(coder, state, name, &names);
            if substitute != 0 || secure {
                substitute
            } else {
                names
                    .iter()
                    .filter(|class_name| class_name.as_str() != name)
                    .filter(|class_name| !PLAIN_CLASSES.contains(&class_name.as_str()))
                    .find_map(|class_name| {
                        let mapped = mapped_class(state, class_name);
                        if mapped != 0 {
                            return Some(mapped);
                        }
                        maker = maker_of(class_name);
                        match maker {
                            Some(_) => Some(0),
                            None => Some(named_class(class_name)).filter(|&class| class != 0),
                        }
                    })
                    .unwrap_or(0)
            }
        }
    };
    // Apple's scene editor writes the game's own class next to the kit's.
    let found = match maker {
        Some(_) => 0,
        None if !secure => own_class(coder, found),
        None => found,
    };
    let mut made = if let Some(maker) = maker {
        maker(coder)
    } else if found == 0 {
        // Apple raises NSInvalidUnarchiveOperationException. The class is most likely one we lack, so
        // the rest of the save is still read.
        crate::log!("NSKeyedUnarchiver: no class {name} here; nil");
        0
    } else if !validate_class(coder, found) {
        0
    } else {
        let found = if runtime::responds(found, "classForKeyedUnarchiver") {
            runtime::send(found, "classForKeyedUnarchiver", &[])
        } else {
            found
        };
        if !validate_class(coder, found) {
            end_object(state);
            return 0;
        }
        let object = runtime::send(found, "alloc", &[]);
        guard(state).made.insert(number, object);
        if original == "UICustomObject" {
            runtime::send(object, "init", &[])
        } else if runtime::responds(object, "initWithCoder:") {
            runtime::send(object, "initWithCoder:", &[coder])
        } else {
            // Apple raises when the class doesn't adopt NSCoding.
            crate::log!("NSKeyedUnarchiver: a {name} can't be read (no -initWithCoder:); nil");
            counted::release(object);
            0
        }
    };
    end_object(state);
    if failed(coder) {
        return 0;
    }
    if made != 0 && runtime::responds(made, "awakeAfterUsingCoder:") {
        made = runtime::send(made, "awakeAfterUsingCoder:", &[coder]);
    }
    if failed(coder) {
        return 0;
    }
    guard(state).made.insert(number, made);
    made
}

fn end_object(state: &Mutex<Reader>) {
    let mut reader = guard(state);
    reader.frames.pop();
    reader.depth -= 1;
}

fn class_names(entry: &Value, key: &str) -> Vec<String> {
    let Some(Value::Array(list)) = entry.get(key) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|value| match value {
            Value::String(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}
