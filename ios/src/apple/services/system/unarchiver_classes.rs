//! Resolves archived class names and checks them before constructing objects.

use super::*;

pub(super) fn validate_class(coder: Id, class: Class, plain: bool) -> bool {
    if !super::super::secure_archives::requires_secure_coding(coder) {
        return true;
    }
    let allowed = reader_of(coder)
        .and_then(|state| guard(state).allowed_classes.last().cloned())
        .unwrap_or_default();
    let matches = {
        let runtime = runtime::lock();
        class != 0 && allowed.iter().any(|&wanted| wanted != 0 && runtime.is_subclass(class, wanted))
    };
    if !matches || (!plain && !super::super::secure_archives::supports_secure_coding(class)) {
        fail_read(coder, "The archive contains a class that is not allowed for secure decoding.");
        return false;
    }
    true
}

pub(super) fn mapped_class(state: &Mutex<Reader>, name: &str) -> Class {
    let local = guard(state).class_map.get(name).copied();
    local.or_else(|| guard(&GLOBAL_CLASS_MAP).as_ref()?.get(name).copied()).unwrap_or(0)
}

fn delegate_class(coder: Id, state: &Mutex<Reader>, name: &str, names: &[String]) -> Class {
    let delegate = guard(state).delegate;
    let selector = "unarchiver:cannotDecodeObjectOfClassName:originalClasses:";
    if !runtime::responds(delegate, selector) {
        return 0;
    }
    let names: Vec<_> = names.iter().map(|name| string::make(name)).collect();
    runtime::send(delegate, selector, &[coder, string::make(name), collections::array_from(&names)])
}

/// Decodes a custom `NSCoding` object using the first known class in its `$classes` chain.
pub(super) fn decode_custom(coder: Id, state: &Mutex<Reader>, number: u64, class: &Value, name: &str) -> Id {
    let secure = super::super::secure_archives::requires_secure_coding(coder);
    let mapped = mapped_class(state, name);
    let swapped = !secure && name == "UIClassSwapper";
    let mut original = String::new();
    let names: Vec<String> = match class.get("$classes") {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|entry| {
                if let Value::String(text) = entry {
                    Some(text.clone())
                } else {
                    None
                }
            })
            .collect(),
        _ => vec![name.to_string()],
    };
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
        // Apple raises NSInvalidUnarchiveOperationException.
        crate::log!("NSKeyedUnarchiver: no class {name} here; nil");
        fail_read(coder, "An archived class is unavailable.")
    } else if !validate_class(coder, found, false) {
        0
    } else {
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
    {
        let mut reader = guard(state);
        reader.frames.pop();
        reader.depth -= 1;
    }
    if made == 0 && !failed(coder) {
        return fail_read(coder, "An archived object could not be initialized.");
    }
    if failed(coder) {
        return 0;
    }
    if made != 0 && runtime::responds(made, "awakeAfterUsingCoder:") {
        made = runtime::send(made, "awakeAfterUsingCoder:", &[coder]);
    }
    guard(state).made.insert(number, made);
    made
}
