//! The methods a game declares for a managed object's fields but never writes (`@dynamic`, `@NSManaged`).
//!
//! Used by `super::{contexts, objects}`. Uses `super::{objects, relations, shapes, state}`, `core_data::collections`,
//! `apple_objects::{reflect, runtime}` and `shared::object`.
//!
//! When an entity's first object is made, its class gets what it lacks: a getter and a setter for each field, and
//! for relationships to many the methods that add and remove. A handful of functions serve them all; each looks
//! up by its class and name which field it is for.
//!
//! Main parts, in order: `Task`, `complete`, `is_written_by_game`, `encoding` for 32-bit games, the look-up, and
//! the functions.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError, RwLock};

use super::objects::{read, write, write_quietly};
use super::relations;
use super::shapes::{Field, Kind, Shape, Sort};
use super::state::state;
use crate::apple::core_data::collections;
use crate::apple::services::extras;
use crate::apple::shared::object::{capitalized, did_change, will_change};
use crate::apple_objects::reflect;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

/// What a method does with its field.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Task {
    Get,
    Set,
    /// Sets it without telling anybody.
    SetPrimitive,
    Count,
    Add,
    Remove,
    AddAll,
    RemoveAll,
    InsertAt,
    RemoveAt,
    ReplaceAt,
    InsertAll,
    RemoveAllAt,
}

#[derive(Clone, Debug)]
struct Method {
    field: String,
    task: Task,
    /// The type of the value in Apple's one-letter code.
    code: u8,
}

type Known = HashMap<(Class, Sel), Method>;
static METHODS: RwLock<Option<Known>> = RwLock::new(None);
static DONE: Mutex<Option<HashSet<(Class, Id)>>> = Mutex::new(None);

/// How a class declares a property: the code of its type, and its getter's and setter's names if they are
/// unusual.
struct Declared {
    code: u8,
    getter: Option<String>,
    setter: Option<String>,
}

fn declared(class: Class, name: &str) -> Declared {
    let mut found = Declared {
        code: b'@',
        getter: None,
        setter: None,
    };
    for part in reflect::property_attributes(class, name).unwrap_or_default().split(',') {
        match part.as_bytes() {
            [b'T', code, ..] => found.code = *code,
            [b'G', ..] => found.getter = Some(part[1..].to_string()),
            [b'S', ..] => found.setter = Some(part[1..].to_string()),
            _ => {}
        }
    }
    found
}

/// Gives a class the methods it lacks for an entity's fields.
pub(super) fn complete(class: Class, shape: &Shape) {
    let base = runtime::class_named("NSManagedObject");
    if class == base {
        return;
    }
    {
        let mut done = DONE.lock().unwrap_or_else(PoisonError::into_inner);
        if !done.get_or_insert_with(HashSet::new).insert((class, shape.entity)) {
            return;
        }
    }
    for field in &shape.fields {
        let known = declared(class, &field.name);
        for (name, function, task, code) in methods_for(field, &known) {
            let selector = runtime::sel(&name);
            if is_written_by_game(class, selector) {
                continue;
            }
            let method = Method {
                field: field.name.clone(),
                task,
                code,
            };
            let mut methods = METHODS.write().unwrap_or_else(PoisonError::into_inner);
            methods
                .get_or_insert_with(HashMap::new)
                .insert((class, selector), method);
            drop(methods);
            lock().add_method(class, selector, function);
        }
    }
}

fn methods_for(field: &Field, known: &Declared) -> Vec<(String, usize, Task, u8)> {
    let big = capitalized(&field.name);
    let getter = known.getter.clone().unwrap_or_else(|| field.name.clone());
    let setter = known.setter.clone().unwrap_or_else(|| format!("set{big}:"));
    let (get, set) = match known.code {
        b'@' => (get_object as usize, set_object as usize),
        b'f' => (get_single as usize, set_single as usize),
        b'd' => (get_real as usize, set_real as usize),
        _ => (get_whole as usize, set_whole as usize),
    };
    let mut list = vec![
        (getter, get, Task::Get, known.code),
        (setter, set, Task::Set, known.code),
        (format!("primitive{big}"), get_object as usize, Task::Get, b'@'),
        (
            format!("setPrimitive{big}:"),
            set_object as usize,
            Task::SetPrimitive,
            b'@',
        ),
    ];
    let Some(link) = field.link().filter(|link| link.many) else {
        return list;
    };
    let mut more = |name: String, function: usize, task: Task| list.push((name, function, task, b'@'));
    more(format!("countOf{big}"), count as usize, Task::Count);
    more(format!("add{big}Object:"), change as usize, Task::Add);
    more(format!("remove{big}Object:"), change as usize, Task::Remove);
    more(format!("add{big}:"), change as usize, Task::AddAll);
    more(format!("remove{big}:"), change as usize, Task::RemoveAll);
    if link.ordered {
        more(
            format!("insertObject:in{big}AtIndex:"),
            insert_at as usize,
            Task::InsertAt,
        );
        more(
            format!("removeObjectFrom{big}AtIndex:"),
            remove_at as usize,
            Task::RemoveAt,
        );
        more(
            format!("replaceObjectIn{big}AtIndex:withObject:"),
            replace_at as usize,
            Task::ReplaceAt,
        );
        more(format!("insert{big}:atIndexes:"), insert_all as usize, Task::InsertAll);
        more(format!("remove{big}AtIndexes:"), change as usize, Task::RemoveAllAt);
    }
    list
}

/// Whether the game's own code answers a message of its managed objects.
pub(super) fn is_written_by_game(class: Class, selector: Sel) -> bool {
    let base = runtime::class_named("NSManagedObject");
    let owner = {
        let runtime = lock();
        runtime
            .owner_of(class, selector)
            .filter(|&owner| owner != base && runtime.is_subclass(owner, base))
    };
    let methods = METHODS.read().unwrap_or_else(PoisonError::into_inner);
    owner.is_some_and(|owner| {
        !methods
            .as_ref()
            .is_some_and(|methods| methods.contains_key(&(owner, selector)))
    })
}

/// Whether objects of a class have this field by their entity, as far as there have been any.
pub(super) fn has_field(class: Class, name: &str) -> bool {
    let big = capitalized(name);
    let own = |selector: String| method(class, runtime::sel(&selector)).is_some_and(|method| method.field == name);
    own(format!("primitive{big}")) || own(format!("setPrimitive{big}:"))
}

fn method(class: Class, selector: Sel) -> Option<Method> {
    let methods = METHODS.read().unwrap_or_else(PoisonError::into_inner);
    let methods = methods.as_ref()?;
    let state = lock();
    let mut current = class;
    while current != 0 {
        if let Some(method) = methods.get(&(current, selector)) {
            return Some(method.clone());
        }
        current = state.classes.get(&current)?.superclass;
    }
    None
}

/// How a 32-bit game passes the values of such a method, and whether a number in it is a C `float`.
pub(crate) fn encoding(class: Class, selector: Sel) -> Option<(String, bool)> {
    let method = method(class, selector)?;
    let code = method.code as char;
    let text = match method.task {
        Task::Get => format!("{code}@:"),
        Task::Set | Task::SetPrimitive => format!("v@:{code}"),
        Task::Count => "I@:".into(),
        Task::InsertAt => "v@:@I".into(),
        Task::RemoveAt => "v@:I".into(),
        Task::ReplaceAt => "v@:I@".into(),
        Task::InsertAll => "v@:@@".into(),
        _ => "v@:@".into(),
    };
    Some((text, method.code == b'f'))
}

/// The method's own record and its field's place and kind.
fn found(this: Id, selector: Sel) -> Option<(Method, usize, Kind)> {
    let class = lock().class_of(this);
    let method = method(class, selector)?;
    let state = state();
    let shape = state.objects.get(&this)?.shape();
    let place = shape.place(&method.field)?;
    let kind = match shape.fields[place].sort {
        Sort::Attribute { kind, .. } => kind,
        _ => Kind::Unknown,
    };
    Some((method, place, kind))
}

fn value(this: Id, selector: Sel) -> (Id, Kind) {
    found(this, selector).map_or((0, Kind::Unknown), |(_, place, kind)| (read(this, place), kind))
}

fn set(this: Id, selector: Sel, value: impl FnOnce(Kind, u8) -> Id) {
    if let Some((method, place, kind)) = found(this, selector) {
        let value = value(kind, method.code);
        if method.task == Task::SetPrimitive {
            return write_quietly(this, place, value);
        }
        will_change(this, &method.field);
        write(this, place, value);
        did_change(this, &method.field);
    }
}

extern "C" fn get_object(this: Id, selector: Sel) -> Id {
    value(this, selector).0
}

extern "C" fn set_object(this: Id, selector: Sel, value: Id) {
    set(this, selector, |_, _| value);
}

extern "C" fn get_whole(this: Id, selector: Sel) -> i64 {
    match value(this, selector).0 {
        0 => 0,
        number => collections::number_as_i64(number),
    }
}

extern "C" fn set_whole(this: Id, selector: Sel, value: u64) {
    set(this, selector, |kind, code| {
        // Only the bytes of the declared type were set.
        let value = match code {
            b'c' => i64::from(value as i8),
            b'C' | b'B' => i64::from(value as u8),
            b's' => i64::from(value as i16),
            b'S' => i64::from(value as u16),
            b'i' | b'l' => i64::from(value as i32),
            b'I' | b'L' => i64::from(value as u32),
            _ => value as i64,
        };
        match kind {
            Kind::Flag => collections::number_bool(value != 0),
            _ => collections::number_int(value),
        }
    });
}

fn real(this: Id, selector: Sel) -> f64 {
    match value(this, selector) {
        (0, _) => 0.0,
        (date, Kind::Date) => extras::date_value(date),
        (number, _) => collections::number_as_f64(number),
    }
}

fn set_number(this: Id, selector: Sel, value: f64) {
    set(this, selector, |kind, _| match kind {
        Kind::Date => extras::date(value),
        _ => collections::number_float(value),
    });
}

extern "C" fn get_real(this: Id, selector: Sel) -> f64 {
    real(this, selector)
}

extern "C" fn set_real(this: Id, selector: Sel, value: f64) {
    set_number(this, selector, value);
}

extern "C" fn get_single(this: Id, selector: Sel) -> f32 {
    real(this, selector) as f32
}

extern "C" fn set_single(this: Id, selector: Sel, value: f32) {
    set_number(this, selector, f64::from(value));
}

// ----- Relationships to many -----

extern "C" fn count(this: Id, selector: Sel) -> usize {
    match value(this, selector).0 {
        0 => 0,
        list => runtime::send(list, "count", &[]),
    }
}

/// The numbers in an index set, from the lowest.
fn numbers(set: Id) -> Vec<usize> {
    if set == 0 {
        Vec::new()
    } else {
        collections::index_set(set).iter().collect()
    }
}

extern "C" fn change(this: Id, selector: Sel, given: Id) {
    let Some((method, place, _)) = found(this, selector).filter(|_| given != 0) else {
        return;
    };
    let objects = match method.task {
        Task::Add | Task::Remove => vec![given],
        Task::RemoveAllAt => Vec::new(),
        _ => relations::members(given),
    };
    let indexes = if method.task == Task::RemoveAllAt {
        numbers(given)
    } else {
        Vec::new()
    };
    relations::change_many(this, place, &objects, |list, given| match method.task {
        Task::Add | Task::AddAll => {
            for key in given {
                if !list.contains(key) {
                    list.push(*key);
                }
            }
        }
        Task::RemoveAllAt => {
            for index in indexes.into_iter().rev() {
                if index < list.len() {
                    list.remove(index);
                }
            }
        }
        _ => list.retain(|key| !given.contains(key)),
    });
}

extern "C" fn insert_at(this: Id, selector: Sel, object: Id, index: usize) {
    if let Some((_, place, _)) = found(this, selector).filter(|_| object != 0) {
        relations::change_many(this, place, &[object], |list, given| {
            list.retain(|key| !given.contains(key));
            list.insert(index.min(list.len()), given[0]);
        });
    }
}

extern "C" fn remove_at(this: Id, selector: Sel, index: usize) {
    if let Some((_, place, _)) = found(this, selector) {
        relations::change_many(this, place, &[], |list, _| {
            if index < list.len() {
                list.remove(index);
            }
        });
    }
}

extern "C" fn replace_at(this: Id, selector: Sel, index: usize, object: Id) {
    if let Some((_, place, _)) = found(this, selector).filter(|_| object != 0) {
        relations::change_many(this, place, &[object], |list, given| {
            // One that is in the list already stays where it is.
            if let Some(slot) = list.get_mut(index).filter(|slot| **slot != given[0]) {
                let old = std::mem::replace(slot, 0);
                let is_there = list.contains(&given[0]);
                list[index] = if is_there { old } else { given[0] };
            }
        });
    }
}

extern "C" fn insert_all(this: Id, selector: Sel, objects: Id, indexes: Id) {
    if let Some((_, place, _)) = found(this, selector) {
        let places = numbers(indexes);
        relations::change_many(this, place, &relations::members(objects), |list, given| {
            for (index, key) in places.into_iter().zip(given) {
                if !list.contains(key) {
                    list.insert(index.min(list.len()), *key);
                }
            }
        });
    }
}
