//! `NSEnumerator` stand-in and enumerator factories for `NSArray` and `NSDictionary`.
//!
//! Used by `super::register` to define `NSEnumerator` and attach `objectEnumerator`,
//! `reverseObjectEnumerator`, and `keyEnumerator`, and exported via `super::{enumerator, enumerator_for}`
//! for collections (such as `NSSet`, `NSOrderedSet`, `NSHashTable`, `NSMapTable`) and standalone lists.
//!
//! Uses `super::{array, dictionary}`, `crate::apple::core_data::core_foundation` (which collections
//! keep bare words), `crate::apple::shared::{counted, object, sweeper}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: class static and walk storage, public `enumerator` and `enumerator_for`,
//! sibling `register`, `NSEnumerator` methods, and array/dictionary enumerator getters.

use std::sync::OnceLock;

use super::array::{
    array_from, array_from_raw, is_raw_array, items, mutations_address as array_mutations_address, our_list,
};
use super::dictionary::{our_table, shown};
use super::{count_of, let_go_all, COLLECTION_INSTANCE_SIZE, PAYLOAD_OFFSET};
use crate::apple::core_data::core_foundation::{is_raw_dictionary_keys, is_raw_dictionary_values};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::{counted, self_counted, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

static ENUMERATOR_CLASS: OnceLock<Class> = OnceLock::new();

/// How an enumerator obtains its next entry and what it owns until it goes.
enum WalkKind {
    /// Fixed snapshot list (for standalone enumerators that have no backing collection).
    List { list: Vec<Id>, holds: bool },
    /// Live collection walk: keeps the collection retained, not its elements.
    Live {
        collection: Id,
        next_item: fn(Id, &mut usize) -> Option<Id>,
        mutations_address: fn(Id) -> usize,
        raw: bool,
    },
    /// Value walk over a foreign dictionary subclass, keeping the dictionary and its key enumerator.
    ForeignValues { dictionary: Id, keys: Id, raw: bool },
}

/// What an enumerator walks and how far along it is.
struct Walk {
    kind: WalkKind,
    cursor: usize,
}

impl Walk {
    fn is_raw(&self) -> bool {
        match &self.kind {
            WalkKind::List { holds, .. } => !holds,
            WalkKind::Live { raw, .. } | WalkKind::ForeignValues { raw, .. } => *raw,
        }
    }

    fn mutations_address(&self) -> usize {
        match &self.kind {
            WalkKind::Live {
                collection,
                mutations_address,
                ..
            } => mutations_address(*collection),
            WalkKind::List { .. } | WalkKind::ForeignValues { .. } => 0,
        }
    }
}

/// Allocates an `NSEnumerator` walking a fixed list of objects, which it holds until it goes.
///
/// Entries that count for themselves also stay until the pool drains: a class with storage of its
/// own may have made them only for this list.
pub fn enumerator(list: Vec<Id>) -> Id {
    for &item in &list {
        self_counted::keep_for_pool(item);
        counted::keep(item);
    }
    make_walk(WalkKind::List { list, holds: true }, 0)
}

/// Allocates an `NSEnumerator` backed by `collection` (retaining `collection`, not its elements).
pub fn enumerator_for(
    collection: Id,
    start: usize,
    next_item: fn(Id, &mut usize) -> Option<Id>,
    mutations_address: fn(Id) -> usize,
    raw: bool,
) -> Id {
    counted::keep(collection);
    make_walk(
        WalkKind::Live {
            collection,
            next_item,
            mutations_address,
            raw,
        },
        start,
    )
}

fn make_walk(kind: WalkKind, cursor: usize) -> Id {
    let object = runtime::alloc_instance(*ENUMERATOR_CLASS.get().unwrap());
    *enumerator_state(object) = Walk { kind, cursor };
    counted::autorelease(object)
}

/// Lets go of what a walk held.
fn clean_up_enumerator(object: Id) {
    let slot = (object + PAYLOAD_OFFSET) as *mut *mut Walk;
    // SAFETY: the word is the enumerator's own, and nobody else holds the object any more.
    let pointer = unsafe { std::mem::replace(&mut *slot, std::ptr::null_mut()) };
    if !pointer.is_null() {
        // SAFETY: made by `enumerator_state` and taken out of the object above.
        let walk = unsafe { Box::from_raw(pointer) };
        match walk.kind {
            WalkKind::List { list, holds } => {
                if holds {
                    let_go_all(&list);
                }
            }
            WalkKind::Live { collection, .. } => counted::let_go_from_collection(collection),
            WalkKind::ForeignValues { dictionary, keys, .. } => let_go_all(&[dictionary, keys]),
        }
    }
}

pub(super) fn register(array: Class, dictionary: Class) {
    let enumerator_class = define_class("NSEnumerator", "NSObject", COLLECTION_INSTANCE_SIZE);
    ENUMERATOR_CLASS.set(enumerator_class).ok();
    sweeper::sweep_releasing_class(enumerator_class, clean_up_enumerator);
    methods(
        enumerator_class,
        &[
            ("nextObject", enumerator_next as usize),
            ("allObjects", enumerator_all as usize),
            (
                "countByEnumeratingWithState:objects:count:",
                enumerator_enumerate as usize,
            ),
        ],
    );
    methods(
        array,
        &[
            ("objectEnumerator", array_object_enumerator as usize),
            ("reverseObjectEnumerator", array_reverse_enumerator as usize),
        ],
    );
    methods(
        dictionary,
        &[
            ("keyEnumerator", dictionary_key_enumerator as usize),
            ("objectEnumerator", dictionary_object_enumerator as usize),
        ],
    );
}

fn enumerator_state(object: Id) -> &'static mut Walk {
    // SAFETY: the word after the class is the enumerator's own.
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut Walk;
        if (*slot).is_null() {
            let empty = Walk {
                kind: WalkKind::List {
                    list: Vec::new(),
                    holds: false,
                },
                cursor: 0,
            };
            *slot = Box::into_raw(Box::new(empty));
        }
        &mut **slot
    }
}

fn step(object: Id) -> Option<Id> {
    enum Step {
        Live(Id, fn(Id, &mut usize) -> Option<Id>, usize),
        ForeignValues(Id, Id),
    }
    let next = {
        let walk = enumerator_state(object);
        match &mut walk.kind {
            WalkKind::List { list, .. } => {
                let item = *list.get(walk.cursor)?;
                walk.cursor += 1;
                return Some(item);
            }
            WalkKind::Live {
                collection, next_item, ..
            } => Step::Live(*collection, *next_item, walk.cursor),
            WalkKind::ForeignValues { dictionary, keys, .. } => Step::ForeignValues(*dictionary, *keys),
        }
    };
    match next {
        Step::Live(collection, next_item, mut cursor) => {
            let item = next_item(collection, &mut cursor);
            enumerator_state(object).cursor = cursor;
            item
        }
        Step::ForeignValues(dictionary, keys) => {
            let key = runtime::send(keys, "nextObject", &[]);
            if key == 0 {
                None
            } else {
                Some(runtime::send(dictionary, "objectForKey:", &[key]))
            }
        }
    }
}

extern "C" fn enumerator_next(this: Id, _: Sel) -> Id {
    step(this).unwrap_or(0)
}

extern "C" fn enumerator_all(this: Id, _: Sel) -> Id {
    let raw = enumerator_state(this).is_raw();
    let mut rest = Vec::new();
    while let Some(item) = step(this) {
        rest.push(item);
    }
    if raw {
        counted::autorelease(array_from_raw(&rest))
    } else {
        counted::autorelease(array_from(&rest))
    }
}

extern "C" fn enumerator_enumerate(this: Id, _: Sel, state: *mut [usize; 8], buffer: *mut Id, length: usize) -> usize {
    let mutations = enumerator_state(this).mutations_address();
    let mut count = 0;
    // With no room nothing is written and the walk stays where it is.
    while count < length {
        let Some(item) = step(this) else {
            break;
        };
        unsafe { *buffer.add(count) = item };
        count += 1;
    }
    unsafe {
        (*state)[1] = buffer as usize;
        (*state)[2] = if mutations != 0 {
            mutations
        } else {
            (&(*state)[3]) as *const usize as usize
        };
    }
    count
}

fn array_next_forward(array: Id, cursor: &mut usize) -> Option<Id> {
    if our_list(array) {
        let list = items(array);
        let item = *list.get(*cursor)?;
        *cursor += 1;
        Some(item)
    } else if *cursor < count_of(array) {
        let index = *cursor;
        *cursor += 1;
        Some(runtime::send(array, "objectAtIndex:", &[index]))
    } else {
        None
    }
}

fn array_next_reverse(array: Id, cursor: &mut usize) -> Option<Id> {
    let ours = our_list(array);
    let len = if ours { items(array).len() } else { count_of(array) };
    let current = (*cursor).min(len);
    if current == 0 {
        *cursor = 0;
        return None;
    }
    *cursor = current - 1;
    if ours {
        items(array).get(*cursor).copied()
    } else {
        Some(runtime::send(array, "objectAtIndex:", &[*cursor]))
    }
}

fn array_mutations(array: Id) -> usize {
    if our_list(array) {
        array_mutations_address(array)
    } else {
        0
    }
}

extern "C" fn array_object_enumerator(this: Id, _: Sel) -> Id {
    enumerator_for(this, 0, array_next_forward, array_mutations, is_raw_array(this))
}

extern "C" fn array_reverse_enumerator(this: Id, _: Sel) -> Id {
    let start = if our_list(this) {
        items(this).len()
    } else {
        count_of(this)
    };
    enumerator_for(this, start, array_next_reverse, array_mutations, is_raw_array(this))
}

fn dictionary_next_key(dictionary: Id, cursor: &mut usize) -> Option<Id> {
    let (key, _) = shown(dictionary).at_in_order(*cursor)?;
    *cursor += 1;
    Some(key)
}

fn dictionary_next_value(dictionary: Id, cursor: &mut usize) -> Option<Id> {
    let (_, value) = shown(dictionary).at_in_order(*cursor)?;
    *cursor += 1;
    Some(value)
}

fn dictionary_mutations(dictionary: Id) -> usize {
    if our_table(dictionary) {
        shown(dictionary).mutations_address()
    } else {
        0
    }
}

/// Enumerates keys directly from our own storage (subclasses with custom storage override it).
extern "C" fn dictionary_key_enumerator(this: Id, _: Sel) -> Id {
    enumerator_for(
        this,
        0,
        dictionary_next_key,
        dictionary_mutations,
        is_raw_dictionary_keys(this),
    )
}

extern "C" fn dictionary_object_enumerator(this: Id, _: Sel) -> Id {
    let raw = is_raw_dictionary_values(this);
    if our_table(this) {
        return enumerator_for(this, 0, dictionary_next_value, dictionary_mutations, raw);
    }
    let keys = runtime::send(this, "keyEnumerator", &[]);
    if keys == 0 {
        return enumerator(Vec::new());
    }
    counted::keep(this);
    counted::keep(keys);
    make_walk(
        WalkKind::ForeignValues {
            dictionary: this,
            keys,
            raw,
        },
        0,
    )
}
