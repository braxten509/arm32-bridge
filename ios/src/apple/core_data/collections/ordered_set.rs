//! Foundation `NSOrderedSet` and `NSMutableOrderedSet` ordered unique-element collections.
//!
//! Registered by `super::register` at startup so games referencing `NSOrderedSet` or
//! `NSMutableOrderedSet` have insertion-ordered deduplicated storage, subscripting, fast
//! enumeration, set arithmetic, and comparator sorting.
//!
//! Uses `super::{array, enumerator}` helpers, `crate::apple::core_data::string`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, object}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: constants, `register`, backing-vector helpers, and Objective-C
//! `NSOrderedSet` / `NSMutableOrderedSet` methods.

use super::array::{array_from, array_items};
use super::enumerator::enumerator_for;
use super::table::{find, Table};
use super::{
    compare_with_block, keep_all, keys_equal, let_go_all, merge_sort, nil_entry, nil_terminated, out_of_range,
    printing, COLLECTION_INSTANCE_SIZE, NOT_FOUND, PAYLOAD_OFFSET,
};
use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const ENUMERATION_REVERSE: usize = 2;
const FAST_ENUMERATION_WORDS: usize = 8;

crate::apple_system::libc::variadic!(ios_ordered_set_with_objects, 3, ios_ordered_set_with_objects_impl);

/// Registers `NSOrderedSet` and `NSMutableOrderedSet` classes and Objective-C methods.
pub(super) fn register() {
    let ordered = define_class("NSOrderedSet", "NSObject", COLLECTION_INSTANCE_SIZE);
    let mutable = define_class("NSMutableOrderedSet", "NSOrderedSet", COLLECTION_INSTANCE_SIZE);
    sweeper::sweep_releasing_class(ordered, clean_up_ordered_set);
    sweeper::sweep_releasing_class(mutable, clean_up_ordered_set);
    class_methods(
        ordered,
        &[
            ("orderedSet", ordered_empty as usize),
            ("orderedSetWithObject:", ordered_with_object as usize),
            ("orderedSetWithArray:", ordered_with_array as usize),
            ("orderedSetWithSet:", ordered_with_set as usize),
            ("orderedSetWithOrderedSet:", ordered_with_ordered as usize),
            ("orderedSetWithObjects:count:", ordered_with_objects_count as usize),
            ("orderedSetWithObjects:", ios_ordered_set_with_objects as usize),
        ],
    );
    methods(
        ordered,
        &[
            ("init", ordered_init as usize),
            ("initWithObject:", ordered_init_object as usize),
            ("initWithArray:", ordered_init_array as usize),
            ("initWithSet:", ordered_init_set as usize),
            ("initWithOrderedSet:", ordered_init_ordered as usize),
            ("initWithObjects:count:", ordered_init_objects_count as usize),
            ("count", ordered_count as usize),
            ("objectAtIndex:", ordered_object_at as usize),
            ("objectAtIndexedSubscript:", ordered_object_at as usize),
            ("firstObject", ordered_first as usize),
            ("lastObject", ordered_last as usize),
            ("indexOfObject:", ordered_index_of as usize),
            ("containsObject:", ordered_contains as usize),
            ("array", ordered_array as usize),
            ("set", ordered_set as usize),
            ("objectEnumerator", ordered_enumerator as usize),
            ("reverseObjectEnumerator", ordered_reverse_enumerator as usize),
            ("enumerateObjectsUsingBlock:", ordered_enumerate_block as usize),
            (
                "enumerateObjectsWithOptions:usingBlock:",
                ordered_enumerate_options as usize,
            ),
            ("isEqualToOrderedSet:", ordered_is_equal as usize),
            ("isEqual:", ordered_is_equal as usize),
            ("hash", super::count_as_hash as usize),
            ("copyWithZone:", ordered_copy as usize),
            ("mutableCopyWithZone:", ordered_mutable_copy as usize),
            ("countByEnumeratingWithState:objects:count:", ordered_fast_enum as usize),
            ("description", ordered_description as usize),
        ],
    );
    class_methods(mutable, &[("orderedSetWithCapacity:", ordered_with_capacity as usize)]);
    methods(
        mutable,
        &[
            ("initWithCapacity:", ordered_init_capacity as usize),
            ("addObject:", ordered_add as usize),
            ("addObjectsFromArray:", ordered_add_array as usize),
            ("insertObject:atIndex:", ordered_insert as usize),
            ("removeObject:", ordered_remove as usize),
            ("removeObjectAtIndex:", ordered_remove_at as usize),
            ("removeAllObjects", ordered_remove_all as usize),
            ("removeObjectsInArray:", ordered_remove_array as usize),
            ("replaceObjectAtIndex:withObject:", ordered_replace as usize),
            ("exchangeObjectAtIndex:withObjectAtIndex:", ordered_exchange as usize),
            ("setObject:atIndex:", ordered_set_at as usize),
            ("setObject:atIndexedSubscript:", ordered_set_at as usize),
            ("unionOrderedSet:", ordered_union_ordered as usize),
            ("minusOrderedSet:", ordered_minus_ordered as usize),
            ("intersectOrderedSet:", ordered_intersect_ordered as usize),
            ("unionSet:", ordered_union_set as usize),
            ("minusSet:", ordered_minus_set as usize),
            ("intersectSet:", ordered_intersect_set as usize),
            ("sortUsingComparator:", ordered_sort_comparator as usize),
        ],
    );
}

#[derive(Default)]
struct Storage {
    list: Vec<Id>,
    /// The same entries, to find them quickly; only filled while the list just grows.
    known: Option<Table<Id>>,
    /// Mutation counter watched by `NSFastEnumeration`.
    mutations: usize,
}

fn clean_up_ordered_set(object: Id) {
    let pointer = unsafe {
        std::mem::replace(
            &mut *((object + PAYLOAD_OFFSET) as *mut *mut Storage),
            std::ptr::null_mut(),
        )
    };
    if !pointer.is_null() {
        let owned = unsafe { Box::from_raw(pointer) };
        let_go_all(&owned.list);
    }
}

fn storage(object: Id) -> &'static mut Storage {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut Storage;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::default());
        }
        &mut **slot
    }
}

fn entries(object: Id) -> &'static Vec<Id> {
    &storage(object).list
}

/// The entries, to change them in any way.
fn entries_mut(object: Id) -> &'static mut Vec<Id> {
    let storage = storage(object);
    storage.known = None;
    storage.mutations = storage.mutations.wrapping_add(1);
    &mut storage.list
}

fn ordered_mutations_address(object: Id) -> usize {
    &storage(object).mutations as *const usize as usize
}

fn ordered_next_forward(object: Id, cursor: &mut usize) -> Option<Id> {
    let item = *entries(object).get(*cursor)?;
    *cursor += 1;
    Some(item)
}

fn ordered_next_reverse(object: Id, cursor: &mut usize) -> Option<Id> {
    let list = entries(object);
    let current = (*cursor).min(list.len());
    if current == 0 {
        *cursor = 0;
        return None;
    }
    *cursor = current - 1;
    list.get(*cursor).copied()
}

fn push_unique(object: Id, item: Id) {
    push_all(object, &[item]);
}

/// Adds those that aren't there yet.
fn push_all(object: Id, items: &[Id]) {
    // Out of the storage meanwhile, as comparing may run a game's code.
    let known = storage(object).known.take();
    let mut known = known.unwrap_or_else(|| Table::of(entries(object).clone()));
    for &item in items {
        if item != 0 && find(&known, item).is_none() {
            counted::keep(item);
            Table::push(&mut known, item);
            let state = storage(object);
            state.list.push(item);
            state.mutations = state.mutations.wrapping_add(1);
        }
    }
    if known.len() == entries(object).len() {
        storage(object).known = Some(known);
    }
}

/// Keeps only the entries for which it is `wanted` that `others` has them too.
fn keep_by(object: Id, others: Vec<Id>, wanted: bool) {
    let mut known = Table::default();
    for item in others {
        if item != 0 && find(&known, item).is_none() {
            Table::push(&mut known, item);
        }
    }
    let list = entries(object).clone();
    let (kept, removed): (Vec<Id>, Vec<Id>) = list
        .into_iter()
        .partition(|&item| find(&known, item).is_some() == wanted);
    *entries_mut(object) = kept;
    let_go_all(&removed);
}

fn other_items(other: Id) -> Vec<Id> {
    if other == 0 {
        return Vec::new();
    }
    let ordered_class = runtime::class_named("NSOrderedSet");
    let other_class = runtime::lock().class_of(other);
    let is_ordered = runtime::lock().is_subclass(other_class, ordered_class);
    if other_class == ordered_class || other_class == runtime::class_named("NSMutableOrderedSet") {
        entries(other).clone()
    } else if is_ordered {
        // One of another kind may keep its objects elsewhere.
        array_items(runtime::send(other, "array", &[]))
    } else {
        array_items(runtime::send(other, "allObjects", &[]))
    }
}

extern "C" fn ordered_empty(class: Class, _: Sel) -> Id {
    let object = runtime::alloc_instance(class);
    entries(object);
    counted::autorelease(object)
}

extern "C" fn ordered_with_capacity(class: Class, selector: Sel, _capacity: usize) -> Id {
    ordered_empty(class, selector)
}

extern "C" fn ordered_init(this: Id, _: Sel) -> Id {
    entries(this);
    this
}

extern "C" fn ordered_init_capacity(this: Id, _: Sel, _capacity: usize) -> Id {
    entries(this);
    this
}

extern "C" fn ordered_with_object(class: Class, _: Sel, item: Id) -> Id {
    let object = runtime::alloc_instance(class);
    push_unique(object, item);
    counted::autorelease(object)
}

extern "C" fn ordered_init_object(this: Id, _: Sel, item: Id) -> Id {
    push_unique(this, item);
    this
}

extern "C" fn ordered_with_array(class: Class, selector: Sel, array: Id) -> Id {
    counted::autorelease(ordered_init_array(runtime::alloc_instance(class), selector, array))
}

extern "C" fn ordered_init_array(this: Id, _: Sel, array: Id) -> Id {
    push_all(this, &array_items(array));
    this
}

extern "C" fn ordered_with_set(class: Class, selector: Sel, set: Id) -> Id {
    counted::autorelease(ordered_init_set(runtime::alloc_instance(class), selector, set))
}

extern "C" fn ordered_init_set(this: Id, _: Sel, set: Id) -> Id {
    if set != 0 {
        push_all(this, &array_items(runtime::send(set, "allObjects", &[])));
    }
    this
}

extern "C" fn ordered_with_ordered(class: Class, selector: Sel, other: Id) -> Id {
    counted::autorelease(ordered_init_ordered(runtime::alloc_instance(class), selector, other))
}

extern "C" fn ordered_init_ordered(this: Id, _: Sel, other: Id) -> Id {
    push_all(this, &other_items(other));
    this
}

extern "C" fn ordered_with_objects_count(class: Class, selector: Sel, list: *const Id, count: usize) -> Id {
    counted::autorelease(ordered_init_objects_count(
        runtime::alloc_instance(class),
        selector,
        list,
        count,
    ))
}

#[no_mangle]
extern "C" fn ios_ordered_set_with_objects_impl(class: Class, _: Sel, first: Id, arguments: *const u64) -> Id {
    let object = runtime::alloc_instance(class);
    push_all(object, &nil_terminated(first, arguments));
    counted::autorelease(object)
}

extern "C" fn ordered_init_objects_count(this: Id, _: Sel, list: *const Id, count: usize) -> Id {
    if !list.is_null() {
        push_all(this, unsafe { std::slice::from_raw_parts(list, count) });
    }
    this
}

extern "C" fn ordered_count(this: Id, _: Sel) -> usize {
    entries(this).len()
}

extern "C" fn ordered_object_at(this: Id, _: Sel, index: usize) -> Id {
    let list = entries(this);
    match list.get(index) {
        Some(&item) => item,
        None => {
            out_of_range("objectAtIndex:", index, list.len());
            0
        }
    }
}

extern "C" fn ordered_first(this: Id, _: Sel) -> Id {
    entries(this).first().copied().unwrap_or(0)
}

extern "C" fn ordered_last(this: Id, _: Sel) -> Id {
    entries(this).last().copied().unwrap_or(0)
}

extern "C" fn ordered_index_of(this: Id, _: Sel, item: Id) -> usize {
    // Mostly it is the very same object, and no other one is equal to it.
    let place = entries(this).iter().position(|&existing| existing == item);
    let by_asking = || {
        let list = entries(this).clone();
        list.into_iter().position(|existing| keys_equal(existing, item))
    };
    place.or_else(by_asking).unwrap_or(NOT_FOUND)
}

extern "C" fn ordered_contains(this: Id, selector: Sel, item: Id) -> bool {
    ordered_index_of(this, selector, item) != NOT_FOUND
}

extern "C" fn ordered_array(this: Id, _: Sel) -> Id {
    array_from(entries(this))
}

extern "C" fn ordered_set(this: Id, _: Sel) -> Id {
    extras::set_autoreleased(entries(this))
}

extern "C" fn ordered_enumerator(this: Id, _: Sel) -> Id {
    enumerator_for(this, 0, ordered_next_forward, ordered_mutations_address, false)
}

extern "C" fn ordered_reverse_enumerator(this: Id, _: Sel) -> Id {
    enumerator_for(
        this,
        entries(this).len(),
        ordered_next_reverse,
        ordered_mutations_address,
        false,
    )
}

extern "C" fn ordered_enumerate_block(this: Id, selector: Sel, block: usize) {
    ordered_enumerate_options(this, selector, 0, block);
}

extern "C" fn ordered_enumerate_options(this: Id, _: Sel, options: usize, block: usize) {
    if block == 0 {
        return;
    }
    let list = entries(this).clone();
    let positions: Vec<usize> = if options & ENUMERATION_REVERSE != 0 {
        (0..list.len()).rev().collect()
    } else {
        (0..list.len()).collect()
    };
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, usize, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for index in positions {
        invoke(block, list[index], index, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn ordered_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 {
        return false;
    }
    let ordered_class = runtime::class_named("NSOrderedSet");
    let same_kind = {
        let runtime_state = runtime::lock();
        runtime_state.is_subclass(runtime_state.class_of(other), ordered_class)
    };
    if !same_kind {
        return false;
    }
    let (first, second) = (entries(this).clone(), other_items(other));
    first.len() == second.len()
        && first
            .iter()
            .zip(second.iter())
            .all(|(&left, &right)| keys_equal(left, right))
}

extern "C" fn ordered_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let immutable = runtime::class_named("NSOrderedSet");
    if runtime::lock().class_of(this) == immutable {
        return counted::retain(this);
    }
    let copy = runtime::alloc_instance(immutable);
    let list = entries(this).clone();
    keep_all(&list);
    *entries_mut(copy) = list;
    copy
}

extern "C" fn ordered_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let copy = runtime::alloc_instance(runtime::class_named("NSMutableOrderedSet"));
    let list = entries(this).clone();
    keep_all(&list);
    *entries_mut(copy) = list;
    copy
}

extern "C" fn ordered_fast_enum(
    this: Id,
    _: Sel,
    state: *mut [usize; FAST_ENUMERATION_WORDS],
    buffer: *mut Id,
    length: usize,
) -> usize {
    unsafe {
        let list = entries(this);
        let start = (*state)[0];
        // Also for an empty list: .NET reads the change counter before it looks at the count.
        (*state)[2] = ordered_mutations_address(this);
        if start >= list.len() {
            return 0;
        }
        let count = (list.len() - start).min(length);
        for index in 0..count {
            *buffer.add(index) = list[start + index];
        }
        (*state)[0] = start + count;
        (*state)[1] = buffer as usize;
        count
    }
}

extern "C" fn ordered_description(this: Id, _: Sel) -> Id {
    string::make(&printing::list_text(&entries(this).clone(), "{(", ")}", 0))
}

extern "C" fn ordered_add(this: Id, _: Sel, item: Id) {
    if item == 0 {
        return nil_entry("-[NSMutableOrderedSet addObject:]");
    }
    push_unique(this, item);
}

extern "C" fn ordered_add_array(this: Id, _: Sel, array: Id) {
    push_all(this, &array_items(array));
}

extern "C" fn ordered_insert(this: Id, _: Sel, item: Id, index: usize) {
    if item == 0 {
        return nil_entry("-[NSMutableOrderedSet insertObject:atIndex:]");
    }
    let snapshot = entries(this).clone();
    if index > snapshot.len() {
        return out_of_range("insertObject:atIndex:", index, snapshot.len());
    }
    if snapshot.iter().any(|&existing| keys_equal(existing, item)) {
        return;
    }
    counted::keep(item);
    // Comparing may have run a game's code, which may have taken some out.
    let list = entries_mut(this);
    list.insert(index.min(list.len()), item);
}

extern "C" fn ordered_remove(this: Id, _: Sel, item: Id) {
    let index = ordered_index_of(this, 0, item);
    if index < entries(this).len() {
        let removed = entries_mut(this).remove(index);
        let_go_all(&[removed]);
    }
}

extern "C" fn ordered_remove_at(this: Id, _: Sel, index: usize) {
    let list = entries_mut(this);
    if index >= list.len() {
        return out_of_range("removeObjectAtIndex:", index, list.len());
    }
    let removed = list.remove(index);
    let_go_all(&[removed]);
}

extern "C" fn ordered_remove_all(this: Id, _: Sel) {
    let removed = std::mem::take(entries_mut(this));
    let_go_all(&removed);
}

extern "C" fn ordered_replace(this: Id, _: Sel, index: usize, item: Id) {
    if item == 0 {
        return nil_entry("-[NSMutableOrderedSet replaceObjectAtIndex:withObject:]");
    }
    let known = ordered_index_of(this, 0, item);
    let list = entries_mut(this);
    if index >= list.len() {
        return out_of_range("replaceObjectAtIndex:withObject:", index, list.len());
    }
    // One that is there already stays where it is.
    if known != NOT_FOUND && known != index {
        return;
    }
    counted::keep(item);
    let old = std::mem::replace(&mut list[index], item);
    let_go_all(&[old]);
}

extern "C" fn ordered_exchange(this: Id, _: Sel, first: usize, second: usize) {
    let list = entries_mut(this);
    if let Some(&past) = [first, second].iter().find(|&&index| index >= list.len()) {
        return out_of_range("exchangeObjectAtIndex:withObjectAtIndex:", past, list.len());
    }
    list.swap(first, second);
}

extern "C" fn ordered_set_at(this: Id, selector: Sel, item: Id, index: usize) {
    if index == entries(this).len() {
        ordered_add(this, selector, item);
    } else {
        ordered_replace(this, selector, index, item);
    }
}

extern "C" fn ordered_union_ordered(this: Id, _: Sel, other: Id) {
    push_all(this, &other_items(other));
}

extern "C" fn ordered_minus_ordered(this: Id, _: Sel, other: Id) {
    keep_by(this, other_items(other), false);
}

extern "C" fn ordered_intersect_ordered(this: Id, _: Sel, other: Id) {
    keep_by(this, other_items(other), true);
}

extern "C" fn ordered_remove_array(this: Id, _: Sel, array: Id) {
    keep_by(this, array_items(array), false);
}

extern "C" fn ordered_union_set(this: Id, selector: Sel, other: Id) {
    ordered_union_ordered(this, selector, other);
}

extern "C" fn ordered_minus_set(this: Id, selector: Sel, other: Id) {
    ordered_minus_ordered(this, selector, other);
}

extern "C" fn ordered_intersect_set(this: Id, selector: Sel, other: Id) {
    ordered_intersect_ordered(this, selector, other);
}

extern "C" fn ordered_sort_comparator(this: Id, _: Sel, block: usize) {
    if block == 0 {
        return;
    }
    let sorted = merge_sort(entries(this).clone(), &mut |first, second| {
        compare_with_block(first, second, block)
    });
    *entries_mut(this) = sorted;
}
