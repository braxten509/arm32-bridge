//! Foundation `NSPointerArray`: an array of pointers that may hold NULL, strong, weak, or plain.
//!
//! Used by `super::register`. Uses `super::pointer_entries` (how one entry is held),
//! `super::{array_from, array_items, raise_named}`, `crate::apple::core_data::string`,
//! `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Entries are made and dropped with the table unlocked, since copying, retaining, and releasing
//! may run the game's code.
//!
//! Main parts, in order: the state table, `register`, construction, reading, changing,
//! enumeration, and copying and coding.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::pointer_entries::{Entry, OPTION_STRONG_MEMORY, OPTION_WEAK_MEMORY};
use super::{array_from, array_items, raise_named};
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;

#[derive(Default)]
struct State {
    options: usize,
    items: Vec<Entry>,
    /// Changes so far, for fast enumeration's mutation check.
    mutations: Box<usize>,
}

static ARRAYS: Mutex<Option<HashMap<Id, State>>> = Mutex::new(None);

/// Registers `NSPointerArray`.
pub(super) fn register() {
    let class = define_class("NSPointerArray", "NSObject", INSTANCE_SIZE);
    sweeper::sweep_releasing_class(class, clean_up_pointer_array);
    class_methods(
        class,
        &[
            ("pointerArrayWithOptions:", with_options as usize),
            ("strongObjectsPointerArray", strong as usize),
            ("weakObjectsPointerArray", weak as usize),
        ],
    );
    methods(
        class,
        &[
            ("init", init as usize),
            ("initWithOptions:", init_with_options as usize),
            ("count", count as usize),
            ("setCount:", set_count as usize),
            ("pointerAtIndex:", pointer_at as usize),
            ("addPointer:", add as usize),
            ("insertPointer:atIndex:", insert as usize),
            ("replacePointerAtIndex:withPointer:", replace as usize),
            ("removePointerAtIndex:", remove as usize),
            ("compact", compact as usize),
            ("allObjects", all_objects as usize),
            ("countByEnumeratingWithState:objects:count:", enumerate as usize),
            ("copyWithZone:", copy as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", decode as usize),
        ],
    );
}

fn clean_up_pointer_array(this: Id) {
    let removed = table().as_mut().and_then(|map| map.remove(&this));
    drop(removed);
}

fn table() -> MutexGuard<'static, Option<HashMap<Id, State>>> {
    ARRAYS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs `action` on the array's state. `action` must not drop entries or call the game.
fn with<R>(this: Id, action: impl FnOnce(&mut State) -> R) -> R {
    action(table().get_or_insert_with(HashMap::new).entry(this).or_default())
}

/// The same, counted as a change for enumeration.
fn changing<R>(this: Id, action: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
    with(this, |state| {
        *state.mutations += 1;
        action(&mut state.items)
    })
}

fn new_entry(this: Id, pointer: Id) -> Entry {
    let options = with(this, |state| state.options);
    Entry::new(options, pointer)
}

fn out_of_range(method: &str, index: usize, count: usize) {
    raise_named(
        "NSRangeException",
        format!("*** -[NSPointerArray {method}]: attempt to access pointer at index {index} beyond bounds {count}"),
    );
}

extern "C" fn init_with_options(this: Id, _: Sel, options: usize) -> Id {
    with(this, |state| state.options = options);
    this
}

extern "C" fn init(this: Id, selector: Sel) -> Id {
    init_with_options(this, selector, OPTION_STRONG_MEMORY)
}

extern "C" fn with_options(class: Class, selector: Sel, options: usize) -> Id {
    let made = init_with_options(runtime::alloc_instance(class), selector, options);
    runtime::send(made, "autorelease", &[])
}

extern "C" fn strong(class: Class, selector: Sel) -> Id {
    with_options(class, selector, OPTION_STRONG_MEMORY)
}

extern "C" fn weak(class: Class, selector: Sel) -> Id {
    with_options(class, selector, OPTION_WEAK_MEMORY)
}

extern "C" fn count(this: Id, _: Sel) -> usize {
    with(this, |state| state.items.len())
}

extern "C" fn pointer_at(this: Id, _: Sel, index: usize) -> Id {
    let (found, length) = with(this, |state| {
        (state.items.get(index).map(Entry::read), state.items.len())
    });
    match found {
        Some(pointer) => pointer,
        None => {
            out_of_range("pointerAtIndex:", index, length);
            0
        }
    }
}

/// Growing adds NULLs; shrinking drops the entries past the end.
extern "C" fn set_count(this: Id, _: Sel, wanted: usize) {
    let options = with(this, |state| state.options);
    let length = count(this, 0);
    let padding: Vec<Entry> = (length..wanted).map(|_| Entry::new(options, 0)).collect();
    let dropped = changing(this, |items| {
        items.extend(padding);
        items.split_off(wanted.min(items.len()))
    });
    drop(dropped);
}

extern "C" fn add(this: Id, _: Sel, pointer: Id) {
    let entry = new_entry(this, pointer);
    changing(this, |items| items.push(entry));
}

extern "C" fn insert(this: Id, _: Sel, pointer: Id, index: usize) {
    let length = count(this, 0);
    if index > length {
        return out_of_range("insertPointer:atIndex:", index, length);
    }
    let entry = new_entry(this, pointer);
    changing(this, |items| items.insert(index.min(items.len()), entry));
}

extern "C" fn replace(this: Id, _: Sel, index: usize, pointer: Id) {
    let length = count(this, 0);
    if index >= length {
        return out_of_range("replacePointerAtIndex:withPointer:", index, length);
    }
    let entry = new_entry(this, pointer);
    let old = changing(this, |items| {
        items.get_mut(index).map(|slot| std::mem::replace(slot, entry))
    });
    drop(old);
}

extern "C" fn remove(this: Id, _: Sel, index: usize) {
    let length = count(this, 0);
    if index >= length {
        return out_of_range("removePointerAtIndex:", index, length);
    }
    let old = changing(this, |items| (index < items.len()).then(|| items.remove(index)));
    drop(old);
}

/// Takes out every NULL, including weak entries that have gone.
extern "C" fn compact(this: Id, _: Sel) {
    let dropped = changing(this, |items| {
        let (kept, gone): (Vec<Entry>, Vec<Entry>) =
            std::mem::take(items).into_iter().partition(|entry| entry.read() != 0);
        *items = kept;
        gone
    });
    drop(dropped);
}

fn pointers(this: Id) -> Vec<Id> {
    with(this, |state| state.items.iter().map(Entry::read).collect())
}

extern "C" fn all_objects(this: Id, _: Sel) -> Id {
    let objects: Vec<Id> = pointers(this).into_iter().filter(|&pointer| pointer != 0).collect();
    array_from(&objects)
}

/// Fast enumeration visits NULLs too.
unsafe extern "C" fn enumerate(this: Id, _: Sel, state: *mut [usize; 8], buffer: *mut Id, length: usize) -> usize {
    let start = (*state)[0];
    let (batch, mutations) = with(this, |array| {
        let batch: Vec<Id> = array.items.iter().skip(start).take(length).map(Entry::read).collect();
        (batch, &*array.mutations as *const usize as usize)
    });
    for (offset, &pointer) in batch.iter().enumerate() {
        *buffer.add(offset) = pointer;
    }
    (*state)[0] = start + batch.len();
    (*state)[1] = buffer as usize;
    (*state)[2] = mutations;
    batch.len()
}

fn filled(this: Id, options: usize, items: Vec<Id>) -> Id {
    with(this, |state| state.options = options);
    for pointer in items {
        add(this, 0, pointer);
    }
    this
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let options = with(this, |state| state.options);
    let copied = runtime::alloc_instance(runtime::class_named("NSPointerArray"));
    filled(copied, options, pointers(this))
}

/// Only object arrays can be archived; a NULL is written as `NSNull`.
extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    let objects: Vec<Id> = pointers(this)
        .into_iter()
        .map(|pointer| if pointer == 0 { null } else { pointer })
        .collect();
    let options = with(this, |state| state.options);
    runtime::send(coder, "encodeInteger:forKey:", &[options, string::make("NS.options")]);
    let list = array_from(&objects);
    runtime::send(coder, "encodeObject:forKey:", &[list, string::make("NS.pointers")]);
}

extern "C" fn decode(this: Id, _: Sel, coder: Id) -> Id {
    let options = runtime::send(coder, "decodeIntegerForKey:", &[string::make("NS.options")]);
    let list = runtime::send(coder, "decodeObjectForKey:", &[string::make("NS.pointers")]);
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    let items = if list == 0 { Vec::new() } else { array_items(list) };
    let items = items
        .into_iter()
        .map(|object| if object == null { 0 } else { object })
        .collect();
    filled(this, options, items)
}
