//! Foundation `NSSet` and `NSMutableSet` stand-ins with value-equality deduplication.
//!
//! Used by `super::register`, `crate::apple::shared::object`, `crate::fw::{controls, gestures,
//! predicate}`, and `crate::apple::services::store_kit` via `set_from`.
//!
//! Uses `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::{libc, mach}`, and `crate::apple::core_data::collections`.
//!
//! Main parts, in order: payload constants, public `set_from`, internal storage helpers and
//! `register`, variadic constructors, and Objective-C set query/mutation methods.

use std::borrow::Cow;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::OnceLock;

use crate::apple::core_data::collections::table::{find, find_with_mark, table_in, Table};
use crate::apple::core_data::collections::{self, make_with_initializer};
use crate::apple::core_data::{core_foundation, predicate, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const PAYLOAD_OFFSET: usize = 8;
/// The initializer every way of filling a set can go through.
const INITIALIZER: &str = "initWithObjects:count:";
const FAST_ENUMERATION_WORDS: usize = 8;

static SET_CLASSES: OnceLock<[Class; 4]> = OnceLock::new();

/// Creates a new `NSSet` containing the unique non-nil objects in `list`.
pub fn set_from(list: &[Id]) -> Id {
    let set = runtime::alloc_instance(runtime::class_named("NSSet"));
    for &item in list {
        add(set, item);
    }
    set
}

/// A set of `list` for a method's answer: whoever wants to keep it holds it.
pub fn set_autoreleased(list: &[Id]) -> Id {
    counted::autorelease(set_from(list))
}

/// Creates a reference-counted `NSSet` subclass instance that releases its members and storage on cleanup.
pub fn counted_set_from(list: &[Id]) -> Id {
    let set = runtime::alloc_instance(runtime::class_named("_GBCountedSet"));
    counted::track_and_free(set, end_counted_set);
    for &item in list {
        add(set, item);
    }
    set
}

pub(super) fn end_counted_set(object: Id) {
    // SAFETY: `PAYLOAD_OFFSET` holds either null or a `Box<Table<Id>>` allocated by `table_in`.
    let slot = unsafe { AtomicPtr::from_ptr((object + PAYLOAD_OFFSET) as *mut *mut Table<Id>) };
    let pointer = slot.swap(std::ptr::null_mut(), Ordering::AcqRel);
    if !pointer.is_null() {
        let table = unsafe { Box::from_raw(pointer) };
        for &entry in table.iter() {
            counted::let_go_from_collection(entry);
        }
    }
}

/// Registers `NSSet` and `NSMutableSet` classes and methods.
pub(super) fn register() {
    let set = define_class("NSSet", "NSObject", 16);
    let mutable = define_class("NSMutableSet", "NSSet", 16);
    sweeper::sweep_releasing_class(set, end_counted_set);
    sweeper::sweep_releasing_class(mutable, end_counted_set);
    let counted_backing = define_class("_GBCountedSet", "NSSet", 16);
    counted::count_class(counted_backing);
    class_methods(
        set,
        &[
            ("set", set_empty as usize),
            ("setWithObject:", set_with_object as usize),
            ("setWithArray:", set_with_array as usize),
            ("setWithSet:", set_with_set as usize),
            ("setWithObjects:", ios_set_with_objects as usize),
            ("setWithObjects:count:", set_with_objects_count as usize),
        ],
    );
    methods(
        set,
        &[
            ("init", set_init as usize),
            ("count", set_count as usize),
            ("containsObject:", set_contains as usize),
            ("member:", set_member as usize),
            ("anyObject", set_any as usize),
            ("allObjects", set_all as usize),
            ("getObjects:", set_get_all_objects as usize),
            ("getObjects:count:", set_get_objects as usize),
            ("objectEnumerator", set_enumerator as usize),
            ("copyWithZone:", set_copy as usize),
            ("mutableCopyWithZone:", set_mutable_copy as usize),
            ("countByEnumeratingWithState:objects:count:", set_enumerate as usize),
            ("initWithObjects:", ios_set_init_with_objects as usize),
            ("initWithObjects:count:", set_init_with_objects_count as usize),
            ("initWithArray:", set_init_with_array as usize),
            ("initWithSet:", set_init_with_set as usize),
            ("initWithSet:copyItems:", set_init_with_set_copy as usize),
            ("isEqualToSet:", set_is_equal as usize),
            ("isEqual:", set_is_equal as usize),
            ("hash", collections::count_as_hash as usize),
            ("intersectsSet:", set_intersects as usize),
            ("isSubsetOfSet:", set_is_subset as usize),
            ("setByAddingObject:", set_adding as usize),
            ("setByAddingObjectsFromSet:", set_adding_set as usize),
            ("setByAddingObjectsFromArray:", set_adding_array as usize),
            ("objectsPassingTest:", set_objects_passing as usize),
            ("objectsWithOptions:passingTest:", set_objects_passing_options as usize),
            ("enumerateObjectsUsingBlock:", set_enumerate_block as usize),
            (
                "enumerateObjectsWithOptions:usingBlock:",
                set_enumerate_block_options as usize,
            ),
            ("makeObjectsPerformSelector:", set_make_perform as usize),
            ("makeObjectsPerformSelector:withObject:", set_make_perform_with as usize),
            ("description", set_description as usize),
            ("descriptionWithLocale:", set_description_locale as usize),
        ],
    );
    class_methods(mutable, &[("setWithCapacity:", set_with_capacity as usize)]);
    methods(
        mutable,
        &[
            ("initWithCapacity:", set_init_capacity as usize),
            ("addObject:", set_add as usize),
            ("removeObject:", set_remove as usize),
            ("removeAllObjects", set_remove_all as usize),
            ("addObjectsFromArray:", set_add_from_array as usize),
            ("unionSet:", set_union as usize),
            ("minusSet:", set_minus as usize),
            ("intersectSet:", set_intersect as usize),
            ("setSet:", set_set_set as usize),
            ("filterUsingPredicate:", set_filter_predicate as usize),
        ],
    );
    let counted_set = super::counted_sets::register();
    SET_CLASSES.set([set, mutable, counted_backing, counted_set]).ok();
}

// ----- NSSet / NSMutableSet: { isa, *mut Table<Id> } (equal items kept once) -----

pub(super) fn items(object: Id) -> &'static mut Table<Id> {
    // SAFETY: the word is ours, and the table lives as long as the set.
    unsafe { &mut *table_in(object + PAYLOAD_OFFSET) }
}

/// The same for reading, which several threads may do at once.
fn shown(object: Id) -> &'static Table<Id> {
    // SAFETY: as above.
    unsafe { &*table_in(object + PAYLOAD_OFFSET) }
}

fn is_our_set(set: Id) -> bool {
    if set == 0 {
        return false;
    }
    let class = unsafe { *(set as *const Class) };
    if SET_CLASSES.get().is_some_and(|ours| ours.contains(&class)) {
        return true;
    }
    static ENUMERATOR: OnceLock<Sel> = OnceLock::new();
    let selector = *ENUMERATOR.get_or_init(|| runtime::sel("objectEnumerator"));
    runtime::imp_for(set, selector) == Some(set_enumerator as usize)
}

/// A set's members for reading. A class with storage of its own (Swift hands its sets over as
/// such) is asked for them through `-objectEnumerator`, one of the methods it must have.
fn members(set: Id) -> Cow<'static, Table<Id>> {
    if set == 0 {
        return Cow::Owned(Table::default());
    }
    if is_our_set(set) {
        return Cow::Borrowed(shown(set));
    }
    let enumerator = runtime::send(set, "objectEnumerator", &[]);
    let next = || Some(runtime::send(enumerator, "nextObject", &[])).filter(|&item| item != 0);
    Cow::Owned(Table::of(std::iter::from_fn(next).collect()))
}

/// Whether a set has an item equal to this one.
fn has(members: &Table<Id>, item: Id) -> bool {
    item != 0 && find(members, item).is_some()
}

pub(super) fn add(set: Id, item: Id) {
    if item == 0 {
        return;
    }
    loop {
        let (place, mark) = find_with_mark(shown(set), item);
        if place.is_some() {
            return;
        }
        // Kept, as Apple's set retains (shared/counted.rs; never let go).
        if Table::push_with_mark(items(set), item, mark) {
            counted::keep(item);
            return;
        }
    }
}

/// Inserts `item` if absent and returns `None`; if already present returns `Some(existing)`.
pub(super) fn insert_or_existing(set: Id, item: Id) -> Option<Id> {
    if item == 0 {
        return None;
    }
    loop {
        let (place, mark) = find_with_mark(shown(set), item);
        if let Some(existing) = place.and_then(|place| shown(set).get(place).copied()) {
            return Some(existing);
        }
        if Table::push_with_mark(items(set), item, mark) {
            counted::keep(item);
            return None;
        }
    }
}

pub(super) fn remove(set: Id, item: Id) {
    let place = Some(item)
        .filter(|&item| item != 0)
        .and_then(|item| find(shown(set), item));
    if let Some(place) = place {
        let removed = items(set).remove(place);
        counted::let_go_from_collection(removed);
    }
}

/// Removes matching members and releases the 32-bit game objects and blocks among them.
fn remove_where(set: Id, gone: impl Fn(Id) -> bool) {
    // A game's code may run in `gone`, so the set is only touched once all is decided.
    let (removed, kept): (Vec<Id>, Vec<Id>) = items(set).to_vec().into_iter().partition(|&entry| gone(entry));
    if removed.is_empty() {
        return;
    }
    let kept = Table::of(kept);
    *items(set) = kept;
    removed.iter().for_each(|&entry| counted::let_go_from_collection(entry));
}

/// Creates a new `NSSet` containing the same retained members as `this`.
fn new_copy(this: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSSet"));
    *items(object) = members(this).into_owned();
    items(object).iter().for_each(|&entry| counted::keep(entry));
    object
}

fn nil_terminated(first: Id, varargs: *const u64) -> Vec<Id> {
    let mut list = Vec::new();
    if first == 0 {
        return list;
    }
    list.push(first);
    let mut index = 0;
    loop {
        let item = unsafe { *varargs.add(index) } as Id;
        if item == 0 {
            break;
        }
        list.push(item);
        index += 1;
    }
    list
}

crate::apple_system::libc::variadic!(ios_set_with_objects, 3, ios_set_with_objects_impl);
crate::apple_system::libc::variadic!(ios_set_init_with_objects, 3, ios_set_init_with_objects_impl);

#[no_mangle]
extern "C" fn ios_set_with_objects_impl(class: Class, _: Sel, first: Id, varargs: *const u64) -> Id {
    let list = nil_terminated(first, varargs);
    if let Some(made) = make_with_initializer(class, &[(INITIALIZER, &[list.as_ptr() as usize, list.len()])]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    for item in list {
        add(object, item);
    }
    counted::autorelease(object)
}

#[no_mangle]
extern "C" fn ios_set_init_with_objects_impl(this: Id, _: Sel, first: Id, varargs: *const u64) -> Id {
    for item in nil_terminated(first, varargs) {
        add(this, item);
    }
    this
}

extern "C" fn set_empty(class: Class, _: Sel) -> Id {
    if let Some(made) = make_with_initializer(class, &[("init", &[]), (INITIALIZER, &[0, 0])]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    items(object);
    counted::autorelease(object)
}

extern "C" fn set_with_capacity(class: Class, selector: Sel, capacity: usize) -> Id {
    make_with_initializer(class, &[("initWithCapacity:", &[capacity])]).unwrap_or_else(|| set_empty(class, selector))
}

extern "C" fn set_init(this: Id, _: Sel) -> Id {
    items(this);
    this
}

extern "C" fn set_init_capacity(this: Id, _: Sel, _capacity: usize) -> Id {
    items(this);
    this
}

extern "C" fn set_with_object(class: Class, _: Sel, item: Id) -> Id {
    if let Some(made) = make_with_initializer(class, &[(INITIALIZER, &[&item as *const Id as usize, 1])]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    add(object, item);
    counted::autorelease(object)
}

extern "C" fn set_with_array(class: Class, _: Sel, array: Id) -> Id {
    let list = collections::array_items(array);
    let given = [list.as_ptr() as usize, list.len()];
    if let Some(made) = make_with_initializer(class, &[("initWithArray:", &[array]), (INITIALIZER, &given)]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    for item in list {
        add(object, item);
    }
    counted::autorelease(object)
}

extern "C" fn set_with_set(class: Class, selector: Sel, other: Id) -> Id {
    if let Some(made) = make_with_initializer(class, &[("initWithSet:", &[other])]) {
        return made;
    }
    let all = if other == 0 {
        collections::array_from(&[])
    } else {
        runtime::send(other, "allObjects", &[])
    };
    set_with_array(class, selector, all)
}

extern "C" fn set_count(this: Id, _: Sel) -> usize {
    shown(this).len()
}

extern "C" fn set_contains(this: Id, _: Sel, item: Id) -> bool {
    has(&members(this), item)
}

pub(super) extern "C" fn set_member(this: Id, _: Sel, item: Id) -> Id {
    let members = members(this);
    let place = Some(item)
        .filter(|&item| item != 0)
        .and_then(|item| find(&*members, item));
    place.and_then(|place| members.get(place).copied()).unwrap_or(0)
}

extern "C" fn set_any(this: Id, _: Sel) -> Id {
    members(this).part_in_order(0, 1).first().copied().unwrap_or(0)
}

extern "C" fn set_all(this: Id, _: Sel) -> Id {
    collections::array_from(&members(this).in_order())
}

extern "C" fn set_add(this: Id, _: Sel, item: Id) {
    add(this, item);
}

extern "C" fn set_remove(this: Id, _: Sel, item: Id) {
    remove(this, item);
}

pub(super) extern "C" fn set_remove_all(this: Id, _: Sel) {
    remove_where(this, |_| true);
}

fn set_next_item(set: Id, cursor: &mut usize) -> Option<Id> {
    let item = shown(set).at_in_order(*cursor)?;
    *cursor += 1;
    Some(item)
}

fn set_mutations_address(set: Id) -> usize {
    if is_our_set(set) {
        shown(set).mutations_address()
    } else {
        0
    }
}

extern "C" fn set_enumerator(this: Id, _: Sel) -> Id {
    collections::enumerator_for(
        this,
        0,
        set_next_item,
        set_mutations_address,
        core_foundation::is_raw_set(this),
    )
}

/// An immutable set's copy is the set itself, as Apple's is.
extern "C" fn set_copy(this: Id, _: Sel, _zone: usize) -> Id {
    if SET_CLASSES
        .get()
        .is_some_and(|ours| unsafe { *(this as *const Class) } == ours[0])
    {
        return counted::retain(this);
    }
    new_copy(this)
}

extern "C" fn set_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSMutableSet"));
    *items(object) = members(this).into_owned();
    items(object).iter().for_each(|&entry| counted::keep(entry));
    object
}

extern "C" fn set_enumerate(
    this: Id,
    _: Sel,
    state: *mut [usize; FAST_ENUMERATION_WORDS],
    buffer: *mut Id,
    length: usize,
) -> usize {
    let start = unsafe { (*state)[0] };
    let part = members(this).part_in_order(start, length);
    collections::hand_out_tracked(&part, state, buffer, set_mutations_address(this))
}

/// Copies every item into the caller's room; Swift reads bridged sets this way.
extern "C" fn set_get_all_objects(this: Id, selector: Sel, out: *mut Id) {
    set_get_objects(this, selector, out, usize::MAX);
}

extern "C" fn set_get_objects(this: Id, _: Sel, out: *mut Id, room: usize) {
    if out.is_null() {
        return;
    }
    for (index, item) in collections::array_items(runtime::send(this, "allObjects", &[]))
        .into_iter()
        .take(room)
        .enumerate()
    {
        unsafe { *out.add(index) = item };
    }
}

extern "C" fn set_init_with_array(this: Id, _: Sel, array: Id) -> Id {
    for item in collections::array_items(array) {
        add(this, item);
    }
    this
}

extern "C" fn set_with_objects_count(class: Class, _: Sel, list: *const Id, count: usize) -> Id {
    if let Some(made) = make_with_initializer(class, &[(INITIALIZER, &[list as usize, count])]) {
        return made;
    }
    let object = runtime::alloc_instance(class);
    for index in 0..count {
        add(object, unsafe { *list.add(index) });
    }
    counted::autorelease(object)
}

extern "C" fn set_add_from_array(this: Id, _: Sel, array: Id) {
    for item in collections::array_items(array) {
        add(this, item);
    }
}

extern "C" fn set_union(this: Id, _: Sel, other: Id) {
    for item in members(other).to_vec() {
        add(this, item);
    }
}

extern "C" fn set_minus(this: Id, _: Sel, other: Id) {
    // A copy: `other` may be this very set.
    let others = members(other).into_owned();
    remove_where(this, |entry| has(&others, entry));
}

extern "C" fn set_intersects(this: Id, _: Sel, other: Id) -> bool {
    let others = members(other);
    // A copy, as the game's code may change this set meanwhile.
    members(this).to_vec().into_iter().any(|entry| has(&others, entry))
}

extern "C" fn set_is_subset(this: Id, _: Sel, other: Id) -> bool {
    let others = members(other);
    members(this).to_vec().into_iter().all(|entry| has(&others, entry))
}

extern "C" fn set_adding(this: Id, _: Sel, item: Id) -> Id {
    let object = new_copy(this);
    add(object, item);
    object
}

extern "C" fn set_adding_set(this: Id, _: Sel, other: Id) -> Id {
    let object = new_copy(this);
    let more = if other == 0 {
        Vec::new()
    } else {
        collections::array_items(runtime::send(other, "allObjects", &[]))
    };
    more.into_iter().for_each(|item| add(object, item));
    object
}

extern "C" fn set_adding_array(this: Id, _: Sel, array: Id) -> Id {
    let object = new_copy(this);
    collections::array_items(array)
        .into_iter()
        .for_each(|item| add(object, item));
    object
}

extern "C" fn set_intersect(this: Id, _: Sel, other: Id) {
    let kept = members(other).into_owned();
    remove_where(this, |entry| !has(&kept, entry));
}

/// The members a test block (object, &stop) -> BOOL picks, as a new set.
extern "C" fn set_objects_passing(this: Id, _: Sel, block: usize) -> Id {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, *mut u8) -> u8 = unsafe { std::mem::transmute((*header).invoke) };
    let result = set_empty(runtime::class_named("NSSet"), 0);
    let mut stop = 0u8;
    for item in members(this).in_order() {
        if invoke(block, item, &mut stop) != 0 {
            add(result, item);
        }
        if stop != 0 {
            break;
        }
    }
    result
}

extern "C" fn set_enumerate_block(this: Id, _: Sel, block: usize) {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for item in members(this).in_order() {
        invoke(block, item, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

extern "C" fn set_enumerate_block_options(this: Id, selector: Sel, _options: usize, block: usize) {
    if block != 0 {
        set_enumerate_block(this, selector, block);
    }
}

extern "C" fn set_objects_passing_options(this: Id, selector: Sel, _options: usize, block: usize) -> Id {
    if block == 0 {
        return set_empty(runtime::class_named("NSSet"), 0);
    }
    set_objects_passing(this, selector, block)
}

extern "C" fn set_init_with_objects_count(this: Id, _: Sel, list: *const Id, count: usize) -> Id {
    if !list.is_null() {
        for index in 0..count {
            add(this, unsafe { *list.add(index) });
        }
    }
    this
}

extern "C" fn set_init_with_set(this: Id, selector: Sel, other: Id) -> Id {
    set_init_with_set_copy(this, selector, other, 0)
}

extern "C" fn set_init_with_set_copy(this: Id, _: Sel, other: Id, copy_items: u8) -> Id {
    if other != 0 {
        for item in collections::array_items(runtime::send(other, "allObjects", &[])) {
            if copy_items == 0 || item == 0 {
                add(this, item);
                continue;
            }
            let copy = runtime::send(item, "copyWithZone:", &[0]);
            add(this, copy);
            counted::release_new_copy(item, copy);
        }
    }
    this
}

extern "C" fn set_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 {
        return false;
    }
    let other_class = unsafe { *(other as *const Class) };
    let same_kind = SET_CLASSES.get().is_some_and(|ours| ours.contains(&other_class)) || {
        let set_class = runtime::class_named("NSSet");
        let runtime_state = runtime::lock();
        runtime_state.is_subclass(other_class, set_class)
    };
    if !same_kind {
        return false;
    }
    let left = members(this);
    let right = members(other);
    left.len() == right.len() && left.to_vec().into_iter().all(|entry| has(&right, entry))
}

extern "C" fn set_make_perform(this: Id, _: Sel, selector: Sel) {
    let name = runtime::lock().sel_name(selector);
    for item in members(this).in_order() {
        runtime::send(item, &name, &[]);
    }
}

extern "C" fn set_make_perform_with(this: Id, _: Sel, selector: Sel, argument: Id) {
    let name = runtime::lock().sel_name(selector);
    for item in members(this).in_order() {
        runtime::send(item, &name, &[argument]);
    }
}

extern "C" fn set_description(this: Id, _: Sel) -> Id {
    let members = members(this).in_order();
    string::make(&collections::printing::list_text(&members, "{(", ")}", 0))
}

extern "C" fn set_description_locale(this: Id, selector: Sel, _locale: Id) -> Id {
    set_description(this, selector)
}

extern "C" fn set_set_set(this: Id, selector: Sel, other: Id) {
    let incoming = if other == 0 {
        Vec::new()
    } else {
        collections::array_items(runtime::send(other, "allObjects", &[]))
    };
    set_remove_all(this, selector);
    for item in incoming {
        runtime::send(this, "addObject:", &[item]);
    }
}

extern "C" fn set_filter_predicate(this: Id, _: Sel, predicate_id: Id) {
    remove_where(this, |entry| !predicate::matches(predicate_id, entry));
}
