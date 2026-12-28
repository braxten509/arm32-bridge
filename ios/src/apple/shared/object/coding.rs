//! Key-Value Coding (KVC) accessors, key paths, collection operators, and collection overrides.
//!
//! Used by `super` (registered on `NSObject` and re-exported as `register_collection_coding` for
//! `crate::apple::register`). Uses `super::{fields, observing}`, `crate::apple_objects::runtime`,
//! and `crate::fw::{collections, exception, geometry, misc, predicate, string}`.
//!
//! Getter and setter dispatch follows Apple's search order, boxes/unboxes scalars and geometry
//! structs using `fields::types_of`, falls back to ivars with automatic KVO notification, and
//! supports `@count`, `@sum`, `@avg`, `@max`, `@min`, `@unionOfObjects`, and `@distinctUnionOfObjects`.
//!
//! Main parts, in order: imports and constants, public `register_collection_coding`, `NSObject`
//! KVC Objective-C handlers, and private getter/setter/collection helpers.

use std::cmp::Ordering;

use crate::apple::core_data::collections::{
    array_from, array_items, dictionary_from, is_number, number_as_f64, number_as_i64, number_bool, number_float,
    number_int, number_unsigned, value_struct, value_with, POINT_TYPE, RANGE_TYPE, RECT_TYPE, SIZE_TYPE,
    TRANSFORM_TYPE,
};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::apple_system::heap;
use crate::loader::images;

use super::fields::{field_writable, float_as_double, ivar_for, read_field, type_codes, types_of, write_field};
use super::observing::{
    did_change, has_observers, kvo_active, notifies_automatically, observed_setter_key, will_change,
};
use super::{capitalized, exception_named, is_kind_of, methods};

/// Room for the largest structure a value holds, a `CATransform3D`, twice over.
const LARGEST_STRUCT_WORDS: usize = 32;
/// Index of the first user argument in Objective-C method type encodings (`ret, self, _cmd, arg0`).
const SETTER_ARGUMENT_INDEX: usize = 3;
/// Bitmask extracting an Objective-C `BOOL` byte from a register return value.
const BOOL_BYTE_MASK: usize = 0xFF;
/// How the classes of UIKit, WebKit, AVFoundation, MediaPlayer and Core Animation begin.
const HIDING_KITS: [&str; 6] = ["UI", "_UI", "WK", "AV", "MP", "CA"];
/// 64-bit iPhone programs keep the first 4 GB of memory empty, so a result this small can't be an object.
const LAST_NUMBER: u64 = u32::MAX as u64;
/// Largest whole-number magnitude boxed as an integer before falling back to float for `@sum`.
const EXACT_DOUBLE_INTEGER_LIMIT: f64 = 9.0e15;

/// Registers Key-Value Coding overrides on `NSArray` and `NSSet` once those classes exist.
pub fn register_collection_coding() {
    let array_class = runtime::class_named("NSArray");
    methods(
        array_class,
        &[
            ("valueForKey:", array_value_for_key as usize),
            ("setValue:forKey:", array_set_value_for_key as usize),
        ],
    );
    let set_class = runtime::class_named("NSSet");
    methods(set_class, &[("valueForKey:", set_members_value_for_key as usize)]);
}

pub(super) extern "C" fn value_for_key(this: Id, _: Sel, key: Id) -> Id {
    let name = crate::apple::core_data::string::get(key);
    if let Some(selector) = getter(this, &name) {
        return boxed_result(this, selector);
    }
    match ivar_for(this, &name).and_then(|field| read_field(&field)) {
        Some(value) => value,
        None => runtime::send(this, "valueForUndefinedKey:", &[key]),
    }
}

pub(super) extern "C" fn set_value_for_key(this: Id, _: Sel, value: Id, key: Id) {
    let name = crate::apple::core_data::string::get(key);
    let capitalized_key = capitalized(&name);
    match [format!("set{capitalized_key}:"), format!("_set{capitalized_key}:")]
        .into_iter()
        .find(|selector_name| runtime::responds(this, selector_name))
    {
        Some(setter) => call_setter(this, runtime::sel(&setter), value, key),
        None => match ivar_for(this, &name) {
            Some(field) if value == 0 && !field.kind.starts_with('@') => {
                runtime::send(this, "setNilValueForKey:", &[key]);
            }
            // Matches Apple's `_NSSetValueAndNotifyForKeyInIvar`: notifies observers around direct ivar writes.
            Some(field) if field_writable(&field) => {
                let notify = kvo_active() && has_observers(this, &name) && notifies_automatically(this, &name);
                if notify {
                    will_change(this, &name);
                }
                write_field(&field, value);
                if notify {
                    did_change(this, &name);
                }
            }
            _ => {
                runtime::send(this, "setValue:forUndefinedKey:", &[value, key]);
            }
        },
    }
}

pub(super) extern "C" fn value_for_key_path(this: Id, _: Sel, path: Id) -> Id {
    let text = crate::apple::core_data::string::get(path);
    if text.starts_with('@') {
        if let Some(list) = members(this) {
            let (operator, rest) = match text.split_once('.') {
                Some((operator, rest)) => (operator, Some(rest)),
                None => (text.as_str(), None),
            };
            return collection_operator(this, list, operator, rest);
        }
    }
    match text.split_once('.') {
        None => runtime::send(this, "valueForKey:", &[path]),
        Some((first, rest)) => {
            let value = runtime::send(this, "valueForKey:", &[crate::apple::core_data::string::make(first)]);
            if value == 0 {
                0
            } else {
                runtime::send(
                    value,
                    "valueForKeyPath:",
                    &[crate::apple::core_data::string::make(rest)],
                )
            }
        }
    }
}

pub(super) extern "C" fn set_value_for_key_path(this: Id, _: Sel, value: Id, path: Id) {
    let text = crate::apple::core_data::string::get(path);
    match text.rsplit_once('.') {
        None => {
            runtime::send(this, "setValue:forKey:", &[value, path]);
        }
        Some((owner, key)) => {
            let target = runtime::send(
                this,
                "valueForKeyPath:",
                &[crate::apple::core_data::string::make(owner)],
            );
            if target != 0 {
                runtime::send(
                    target,
                    "setValue:forKey:",
                    &[value, crate::apple::core_data::string::make(key)],
                );
            }
        }
    }
}

/// Returns a dictionary mapping each key in `keys` to its KVC value (substituting `NSNull` for nil).
pub(super) extern "C" fn dictionary_with_values_for_keys(this: Id, _: Sel, keys: Id) -> Id {
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    let pairs: Vec<(Id, Id)> = array_items(keys)
        .into_iter()
        .map(|key| {
            let value = runtime::send(this, "valueForKey:", &[key]);
            (key, if value == 0 { null } else { value })
        })
        .collect();
    dictionary_from(&pairs)
}

pub(super) extern "C" fn value_for_undefined_key(this: Id, _: Sel, key: Id) -> Id {
    if !hides_keys(this, key) {
        raise_unknown_key(this, "valueForUndefinedKey:", key);
    }
    0
}

pub(super) extern "C" fn set_value_for_undefined_key(this: Id, _: Sel, _value: Id, key: Id) {
    if !hides_keys(this, key) {
        raise_unknown_key(this, "setValue:forUndefinedKey:", key);
    }
}

/// Reports whether `this` is one of the screen and media objects whose Apple versions hold more keys than are public.
///
/// Apps do use such keys (`allowFileAccessFromFileURLs`, `_placeholderLabel`), and ran with them on an iPhone. So one
/// we lack is left out with a line in the log, where raising would end a game that works on Apple's.
fn hides_keys(this: Id, key: Id) -> bool {
    let kit_class = first_kit_class(this).unwrap_or_default();
    let hides = HIDING_KITS.iter().any(|kit| kit_class.starts_with(kit));
    if hides {
        let key = crate::apple::core_data::string::get(key);
        crate::log!("key {key} of {kit_class} is not here; left out");
    }
    hides
}

/// The name of the nearest class of `object` that is ours and not the game's.
fn first_kit_class(object: Id) -> Option<String> {
    let runtime = lock();
    let mut class = runtime.class_of(object);
    loop {
        let record = runtime.classes.get(&class)?;
        if !record.from_game {
            return Some(record.name.clone());
        }
        class = record.superclass;
    }
}

/// `NSObject`'s `-setNilValueForKey:` raises `NSInvalidArgumentException`.
pub(super) extern "C" fn set_nil_value_for_key(this: Id, _: Sel, key: Id) {
    let class = crate::apple::core_data::string::describe_class_of(this);
    let reason = format!(
        "[<{class} {this:#x}> setNilValueForKey]: could not set nil as the value for the key {}.",
        crate::apple::core_data::string::get(key)
    );
    crate::log!("setValue:forKey: {reason} Raising NSInvalidArgumentException");
    crate::apple::core_data::exception::raise(exception_named("NSInvalidArgumentException", &reason));
}

/// Calls getter `selector` and boxes scalars or geometry structs by its return type encoding.
fn boxed_result(receiver: Id, selector: Sel) -> Id {
    let Some(implementation) = runtime::imp_for(receiver, selector) else {
        return 0;
    };
    let known = types_of(receiver, selector).and_then(|encoding| type_codes(&encoding).into_iter().next());
    let Some(code) = known else {
        return boxed_unknown_result(receiver, selector, implementation);
    };
    let word =
        || unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> u64>(implementation)(receiver, selector) };
    match code.as_bytes()[0] {
        b'c' => number_int(word() as i8 as i64),
        b'C' => number_int(word() as u8 as i64),
        b's' => number_int(word() as i16 as i64),
        b'S' => number_int(word() as u16 as i64),
        b'i' | b'l' => number_int(word() as i32 as i64),
        b'I' | b'L' => number_int(word() as u32 as i64),
        b'q' => number_int(word() as i64),
        b'Q' => number_unsigned(word()),
        b'B' => number_bool(word() & BOOL_BYTE_MASK as u64 != 0),
        b'f' => number_float(unsafe {
            std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> f32>(implementation)(receiver, selector)
        } as f64),
        b'd' => number_float(unsafe {
            std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> f64>(implementation)(receiver, selector)
        }),
        b'v' => 0,
        b'{' => {
            let call = |kind: &str| -> Id {
                unsafe {
                    match kind {
                        POINT_TYPE => value_with(
                            kind,
                            &std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> Point>(implementation)(
                                receiver, selector,
                            ),
                        ),
                        SIZE_TYPE => value_with(
                            kind,
                            &std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> Size>(implementation)(
                                receiver, selector,
                            ),
                        ),
                        RECT_TYPE => value_with(
                            kind,
                            &std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> Rect>(implementation)(
                                receiver, selector,
                            ),
                        ),
                        TRANSFORM_TYPE => value_with(
                            kind,
                            &std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> Transform>(implementation)(
                                receiver, selector,
                            ),
                        ),
                        _ => value_with(
                            kind,
                            &std::mem::transmute::<
                                usize,
                                extern "C" fn(Id, Sel) -> crate::apple::core_data::string::Range,
                            >(implementation)(receiver, selector),
                        ),
                    }
                }
            };
            // Normalize 32-bit float and range spellings to the host struct encodings.
            let host = float_as_double(&code)
                .replace("{_NSRange=II}", RANGE_TYPE)
                .replace("{_NSRange=QQ}", RANGE_TYPE);
            match host.as_str() {
                POINT_TYPE | SIZE_TYPE | RECT_TYPE | TRANSFORM_TYPE | RANGE_TYPE => call(&host),
                _ => boxed_struct(receiver, selector),
            }
        }
        b'@' | b'#' => word() as Id,
        _ => number_int(word() as i64),
    }
}

/// Handles a KVC getter whose method type encoding was not found without risking a bad pointer.
///
/// Debug runs raise a clear `NSInternalInconsistencyException` for our own host classes so missing
/// entries in the type tables are caught immediately; release runs box non-object words safely.
fn boxed_unknown_result(receiver: Id, selector: Sel, implementation: usize) -> Id {
    let (class_name, selector_name, from_host) = {
        let state = lock();
        let class = state.class_of(receiver);
        let owner = state.owner_of(class, selector).unwrap_or(class);
        let host = state.classes.get(&owner).is_some_and(|record| !record.from_game);
        (state.class_name(owner), state.sel_name(selector), host)
    };
    crate::log!(
        "KVC valueForKey: missing method type encoding for -[{class_name} {selector_name}]; add it to method_types/known_types.txt"
    );
    if cfg!(debug_assertions) && from_host && !crate::own_tests::running() {
        let reason = format!("KVC valueForKey: missing method type encoding for -[{class_name} {selector_name}]");
        crate::apple::core_data::exception::raise(exception_named("NSInternalInconsistencyException", &reason));
        return 0;
    }
    let raw =
        unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel) -> u64>(implementation)(receiver, selector) };
    if raw == 0 {
        return 0;
    }
    if raw <= LAST_NUMBER || !looks_like_live_object(raw as usize) {
        return number_int(raw as i64);
    }
    raw as Id
}

/// Checks without dereferencing arbitrary integers whether `address` is a live heap or image object.
fn looks_like_live_object(address: usize) -> bool {
    if counted::is_known_live(address) || heap::is_allocated_block(address) {
        return true;
    }
    if images::image_containing(address).is_some() {
        return true;
    }
    lock().classes.contains_key(&address)
}

/// An invocation of `receiver`'s method, for structures that no plain call here knows, and its signature.
fn invocation_of(receiver: Id, selector: Sel) -> Option<(Id, Id)> {
    let signature = runtime::send(receiver, "methodSignatureForSelector:", &[selector]);
    if signature == 0 {
        return None;
    }
    let invocation = runtime::send(
        runtime::class_named("NSInvocation"),
        "invocationWithMethodSignature:",
        &[signature],
    );
    runtime::send(invocation, "setTarget:", &[receiver]);
    runtime::send(invocation, "setSelector:", &[selector]);
    Some((invocation, signature))
}

fn boxed_struct(receiver: Id, selector: Sel) -> Id {
    let Some((invocation, signature)) = invocation_of(receiver, selector) else {
        return 0;
    };
    let mut bytes = vec![0u64; runtime::send(signature, "methodReturnLength", &[]).div_ceil(8)];
    runtime::send(invocation, "invoke", &[]);
    runtime::send(invocation, "getReturnValue:", &[bytes.as_mut_ptr() as usize]);
    runtime::send(
        runtime::class_named("NSValue"),
        "valueWithBytes:objCType:",
        &[
            bytes.as_ptr() as usize,
            runtime::send(signature, "methodReturnType", &[]),
        ],
    )
}

fn give_struct(receiver: Id, selector: Sel, value: Id) {
    let Some((invocation, _)) = invocation_of(receiver, selector) else {
        return;
    };
    let mut bytes = [0u64; LARGEST_STRUCT_WORDS];
    runtime::send(value, "getValue:", &[bytes.as_mut_ptr() as usize]);
    // After the object and the selector.
    runtime::send(invocation, "setArgument:atIndex:", &[bytes.as_ptr() as usize, 2]);
    runtime::send(invocation, "invoke", &[]);
}

/// Finds a getter selector in Apple's KVC order: `get<Key>`, `<key>`, `is<Key>`, `_<key>`.
fn getter(receiver: Id, key: &str) -> Option<Sel> {
    let capitalized_key = capitalized(key);
    [
        format!("get{capitalized_key}"),
        key.to_string(),
        format!("is{capitalized_key}"),
        format!("_{key}"),
    ]
    .into_iter()
    .find(|name| !name.is_empty() && runtime::responds(receiver, name))
    .map(|name| runtime::sel(&name))
}

/// Raises Apple's `NSUnknownKeyException` for `key` on `this` from `method`.
fn raise_unknown_key(this: Id, method: &str, key: Id) {
    let class = crate::apple::core_data::string::describe_class_of(this);
    let key_text = crate::apple::core_data::string::get(key);
    crate::log!(
        "{method} {class} has no key {key_text}; raising {}",
        crate::apple::core_data::exception::UNDEFINED_KEY
    );
    let reason =
        format!("[<{class} {this:#x}> {method}]: this class is not key value coding-compliant for the key {key_text}.");
    let info = dictionary_from(&[
        (
            crate::apple::core_data::string::hand_out("NSTargetObjectUserInfoKey"),
            this,
        ),
        (crate::apple::core_data::string::hand_out("NSUnknownUserInfoKey"), key),
    ]);
    let exception = runtime::send(
        runtime::class_named("NSException"),
        "exceptionWithName:reason:userInfo:",
        &[
            crate::apple::core_data::string::hand_out(crate::apple::core_data::exception::UNDEFINED_KEY),
            crate::apple::core_data::string::hand_out(&reason),
            info,
        ],
    );
    crate::apple::core_data::exception::raise(exception);
}

/// Calls setter `selector` with `value` unboxed to its argument type, notifying KVO if observed.
fn call_setter(receiver: Id, selector: Sel, value: Id, key: Id) {
    let Some(implementation) = runtime::imp_for(receiver, selector) else {
        return;
    };
    let code = types_of(receiver, selector)
        .and_then(|encoding| type_codes(&encoding).get(SETTER_ARGUMENT_INDEX).cloned())
        .unwrap_or_else(|| "@".into());
    let first = code.as_bytes()[0];
    if value == 0 && !matches!(first, b'@' | b'#') {
        runtime::send(receiver, "setNilValueForKey:", &[key]);
        return;
    }
    // Announce observed keys around the setter call; nil refusals returned above.
    let setter_name = lock().sel_name(selector);
    let observed = observed_setter_key(receiver, &setter_name);
    if let Some(observed_key) = observed.as_deref() {
        will_change(receiver, observed_key);
    }
    let number = |item: Id| {
        if is_number(item) {
            number_as_f64(item)
        } else {
            crate::apple::core_data::string::get(item).trim().parse().unwrap_or(0.0)
        }
    };
    let integer = |item: Id| {
        if is_number(item) {
            number_as_i64(item)
        } else {
            number(item) as i64
        }
    };
    unsafe {
        match first {
            b'f' => std::mem::transmute::<usize, extern "C" fn(Id, Sel, f32)>(implementation)(
                receiver,
                selector,
                number(value) as f32,
            ),
            b'd' => std::mem::transmute::<usize, extern "C" fn(Id, Sel, f64)>(implementation)(
                receiver,
                selector,
                number(value),
            ),
            b'c' | b'C' | b's' | b'S' | b'i' | b'I' | b'l' | b'L' | b'q' | b'Q' | b'B' => {
                std::mem::transmute::<usize, extern "C" fn(Id, Sel, i64)>(implementation)(
                    receiver,
                    selector,
                    integer(value),
                )
            }
            b'{' => match float_as_double(&code).as_str() {
                POINT_TYPE => std::mem::transmute::<usize, extern "C" fn(Id, Sel, Point)>(implementation)(
                    receiver,
                    selector,
                    value_struct(value),
                ),
                SIZE_TYPE => std::mem::transmute::<usize, extern "C" fn(Id, Sel, Size)>(implementation)(
                    receiver,
                    selector,
                    value_struct(value),
                ),
                RECT_TYPE => std::mem::transmute::<usize, extern "C" fn(Id, Sel, Rect)>(implementation)(
                    receiver,
                    selector,
                    value_struct(value),
                ),
                _ => give_struct(receiver, selector, value),
            },
            _ => std::mem::transmute::<usize, extern "C" fn(Id, Sel, Id)>(implementation)(receiver, selector, value),
        }
    }
    if let Some(observed_key) = observed {
        did_change(receiver, &observed_key);
    }
}

/// Returns the members of an `NSArray` or `NSSet`, or `None` for any other object.
fn members(object: Id) -> Option<Vec<Id>> {
    if crate::apple::core_data::collections::is_array(object) {
        return Some(array_items(object));
    }
    let set_class = runtime::class_named("NSSet");
    (set_class != 0 && is_kind_of(object, 0, set_class)).then(|| array_items(runtime::send(object, "allObjects", &[])))
}

/// Evaluates KVC collection operators (`@count`, `@sum`, `@avg`, `@max`, `@min`, unions).
fn collection_operator(this: Id, list: Vec<Id>, operator: &str, rest: Option<&str>) -> Id {
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    let values = || -> Vec<Id> {
        list.iter()
            .map(|&item| match rest {
                Some(path) => runtime::send(item, "valueForKeyPath:", &[crate::apple::core_data::string::make(path)]),
                None => item,
            })
            .filter(|&value| value != 0 && value != null)
            .collect()
    };
    let numbers = || -> (Vec<f64>, bool) {
        let mut invalid = false;
        let parsed = values()
            .into_iter()
            .map(|value| {
                if is_number(value) {
                    number_as_f64(value)
                } else {
                    match crate::apple::core_data::string::get(value).trim().parse::<f64>() {
                        Ok(number) => number,
                        Err(_) => {
                            invalid = true;
                            0.0
                        }
                    }
                }
            })
            .collect();
        (parsed, invalid)
    };
    let whole = |total: f64| {
        if total.fract() == 0.0 && total.abs() < EXACT_DOUBLE_INTEGER_LIMIT {
            number_int(total as i64)
        } else {
            number_float(total)
        }
    };
    match operator {
        // Apple ignores any key path after `@count`.
        "@count" => number_int(list.len() as i64),
        "@sum" => {
            let (all, invalid) = numbers();
            if invalid {
                runtime::send(runtime::class_named("NSDecimalNumber"), "notANumber", &[])
            } else {
                whole(all.iter().sum())
            }
        }
        "@avg" => {
            let (all, invalid) = numbers();
            if all.is_empty() {
                0
            } else if invalid {
                runtime::send(runtime::class_named("NSDecimalNumber"), "notANumber", &[])
            } else {
                number_float(all.iter().sum::<f64>() / all.len() as f64)
            }
        }
        "@max" | "@min" => {
            let wanted = if operator == "@max" {
                Ordering::Greater
            } else {
                Ordering::Less
            };
            values().into_iter().fold(0, |best, candidate| {
                if best == 0 || crate::apple::core_data::predicate::compare_values(candidate, best, 0) == Some(wanted) {
                    candidate
                } else {
                    best
                }
            })
        }
        "@unionOfObjects" => array_from(&values()),
        "@distinctUnionOfObjects" => {
            let mut kept: Vec<Id> = Vec::new();
            for candidate in values() {
                if !kept.iter().any(|&existing| {
                    existing == candidate || runtime::send(existing, "isEqual:", &[candidate]) & BOOL_BYTE_MASK != 0
                }) {
                    kept.push(candidate);
                }
            }
            array_from(&kept)
        }
        "@unionOfArrays" | "@distinctUnionOfArrays" => {
            let distinct = operator == "@distinctUnionOfArrays";
            let mut kept: Vec<Id> = Vec::new();
            for collection in values() {
                let Some(inner) = members(collection) else {
                    continue;
                };
                for candidate in inner {
                    if !distinct
                        || !kept.iter().any(|&existing| {
                            existing == candidate
                                || runtime::send(existing, "isEqual:", &[candidate]) & BOOL_BYTE_MASK != 0
                        })
                    {
                        kept.push(candidate);
                    }
                }
            }
            array_from(&kept)
        }
        other => {
            let operation = other.strip_prefix('@').unwrap_or(other);
            let class_name = {
                let state = lock();
                state.class_name(state.class_of(this))
            };
            let reason = format!(
                "[<{class_name} {this:#x}> valueForKeyPath:]: this class does not implement the {operation} operation."
            );
            crate::apple::core_data::collections::raise_named("NSInvalidArgumentException", reason);
            0
        }
    }
}

/// An array's `-valueForKey:` returns each member's value (substituting `NSNull` for nil).
extern "C" fn array_value_for_key(this: Id, _: Sel, key: Id) -> Id {
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    let values: Vec<Id> = array_items(this)
        .into_iter()
        .map(|item| match runtime::send(item, "valueForKey:", &[key]) {
            0 => null,
            value => value,
        })
        .collect();
    array_from(&values)
}

extern "C" fn array_set_value_for_key(this: Id, _: Sel, value: Id, key: Id) {
    for item in array_items(this) {
        runtime::send(item, "setValue:forKey:", &[value, key]);
    }
}

/// A set's `-valueForKey:` returns the set of its members' non-nil values.
extern "C" fn set_members_value_for_key(this: Id, _: Sel, key: Id) -> Id {
    let values: Vec<Id> = array_items(runtime::send(this, "allObjects", &[]))
        .into_iter()
        .map(|item| runtime::send(item, "valueForKey:", &[key]))
        .filter(|&value| value != 0)
        .collect();
    crate::apple::services::extras::set_autoreleased(&values)
}
